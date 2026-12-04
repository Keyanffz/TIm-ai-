//! Dashboard lokal (127.0.0.1): daftar run, Ruang Tim, papan PM, serta pengaturan peran dan model.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};

use crate::config::{self, Config};
use crate::flow::{self, Run, s_of, strs};
use crate::{agents, events, gitutil, paths, skills};

const ARTIFACTS: [&str; 21] = [
    "product.json",
    "arsitektur.json",
    "desain.json",
    "plan.json",
    "contract.json",
    "contract-check.json",
    "database.log",
    "critique.json",
    "implement.json",
    "qa.json",
    "verify.log",
    "design-review.json",
    "review.json",
    "audit.json",
    "audit-fix.json",
    "decisions.md",
    "team.json",
    "pm-report.md",
    "diff.patch",
    "context.md",
    "summary.md",
];
const SUBDIRS: [&str; 3] = ["prompts", "agents", "manual"];
const CAP: usize = 60_000;

#[derive(Clone)]
pub struct AppState {
    config: PathBuf,
    registry: PathBuf,
    models: Arc<Mutex<Map<String, Value>>>,
}

impl AppState {
    #[must_use]
    pub fn new(config: PathBuf, registry: PathBuf) -> Self {
        Self {
            config,
            registry,
            models: Arc::new(Mutex::new(Map::new())),
        }
    }

    fn cfg(&self) -> anyhow::Result<Config> {
        config::load(&self.config)
    }

    fn registered(&self) -> Vec<events::Registered> {
        events::registered_in(&self.registry)
    }

    fn find(&self, id: &str) -> Option<events::Registered> {
        self.registered().into_iter().find(|r| r.id == id)
    }
}

/// Bagian halaman di `src/ui/web/`, berurutan. CSS dan JS masing-masing dirangkai jadi satu blok.
/// JS harus satu skrip dengan urutan ini: fungsi saling dipanggil lintas berkas dan `main.js` jalan terakhir.
const INDEX: &str = include_str!("web/index.html");
const CSS: [(&str, &str); 4] = [
    ("css/base.css", include_str!("web/css/base.css")),
    ("css/run.css", include_str!("web/css/run.css")),
    ("css/team.css", include_str!("web/css/team.css")),
    ("css/form.css", include_str!("web/css/form.css")),
];
const JS: [(&str, &str); 7] = [
    ("js/core.js", include_str!("web/js/core.js")),
    ("js/runs.js", include_str!("web/js/runs.js")),
    ("js/office.js", include_str!("web/js/office.js")),
    ("js/run-detail.js", include_str!("web/js/run-detail.js")),
    ("js/roles.js", include_str!("web/js/roles.js")),
    ("js/skills.js", include_str!("web/js/skills.js")),
    ("js/main.js", include_str!("web/js/main.js")),
];

/// Rakit halaman dari bagian-bagiannya. `read` memberi isi tiap berkas (dari binary atau dari disk).
fn assemble(read: impl Fn(&str, &'static str) -> String) -> String {
    let join = |parts: &[(&str, &'static str)]| parts.iter().map(|(name, built)| read(name, built)).collect::<String>();
    read("index.html", INDEX)
        .replacen("{{css}}", &join(&CSS), 1)
        .replacen("{{js}}", &join(&JS), 1)
}

fn page() -> String {
    // Saat pengembangan, baca dari disk supaya perubahan di src/ui/web terlihat tanpa build ulang.
    let dir = paths::home().join("src/ui/web");
    assemble(|name, built| {
        if cfg!(debug_assertions) {
            std::fs::read_to_string(dir.join(name)).unwrap_or_else(|_| built.to_string())
        } else {
            built.to_string()
        }
    })
}

fn reply(code: StatusCode, body: String, ctype: &'static str) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, ctype), (header::CACHE_CONTROL, "no-store")],
        body,
    )
        .into_response()
}

fn json_reply(code: StatusCode, v: &Value) -> Response {
    reply(code, v.to_string(), "application/json")
}

fn error(code: StatusCode, msg: impl std::fmt::Display) -> Response {
    json_reply(code, &json!({"error": msg.to_string()}))
}

fn host(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn local(headers: &HeaderMap) -> bool {
    matches!(host(headers).split(':').next(), Some("127.0.0.1" | "localhost"))
}

fn same_origin(headers: &HeaderMap) -> bool {
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
    local(headers) && origin.is_none_or(|o| o.split_once("://").map(|(_, rest)| rest) == Some(host(headers).as_str()))
}

/// Hanya 127.0.0.1/localhost; request yang menulis wajib dari halaman sendiri dan berupa JSON.
async fn guard(req: Request, next: Next) -> Response {
    let h = req.headers();
    let allowed = match *req.method() {
        Method::GET | Method::HEAD => local(h),
        Method::POST => {
            let ctype = h
                .get(header::CONTENT_TYPE)
                .and_then(|c| c.to_str().ok())
                .unwrap_or_default();
            same_origin(h) && ctype.split(';').next() == Some("application/json")
        }
        _ => same_origin(h),
    };
    if !allowed {
        return if req.method() == Method::GET {
            reply(StatusCode::FORBIDDEN, "forbidden".into(), "text/plain")
        } else {
            error(StatusCode::FORBIDDEN, "ditolak")
        };
    }
    next.run(req).await
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { reply(StatusCode::OK, page(), "text/html; charset=utf-8") }),
        )
        .route("/api/roles", get(get_roles))
        .route("/api/roles/{name}", post(save_role).delete(delete_role))
        .route("/api/models", get(get_models))
        .route("/api/skills", get(get_skills))
        .route("/api/skills/{id}", get(get_skill))
        .route("/api/runs", get(get_runs).post(start_run))
        .route("/api/repos", get(get_repos))
        .route("/api/settings", post(save_settings))
        .route("/api/run/{id}", get(get_run))
        .route("/api/run/{id}/file", get(get_file))
        .route("/api/run/{id}/{action}", post(run_action))
        .fallback(|| async { reply(StatusCode::NOT_FOUND, "tidak ditemukan".into(), "text/plain") })
        .layer(DefaultBodyLimit::max(65_536))
        .layer(middleware::from_fn(guard))
        .with_state(state)
}

fn roles_payload(cfg: &Config, path: &Path) -> Value {
    let roles: Vec<Value> = cfg
        .role_names()
        .into_iter()
        .map(|name| {
            let r = &cfg.roles[name];
            json!({"name": name, "core": name == config::IMPLEMENTER, "kind": cfg.kind(name), "label": r.label, "focus": r.focus,
                   "chain": cfg.rows(name), "timeout": r.timeout})
        })
        .collect();
    let pm = roles.iter().any(|r| r["kind"] == "product");
    json!({"roles": roles, "max_rounds": cfg.max_rounds, "plan_rounds": cfg.plan_rounds, "max_questions": cfg.max_questions,
           "pm_coordination": pm, "agents": config::AGENTS, "writer_only": cfg.writer_only, "writer_kinds": config::WRITER_KINDS,
           "implementer_agents": config::IMPLEMENTER_AGENTS, "path": path.display().to_string()})
}

async fn get_roles(State(st): State<AppState>) -> Response {
    match st.cfg() {
        Ok(cfg) => json_reply(StatusCode::OK, &roles_payload(&cfg, &st.config)),
        Err(e) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("config.toml tidak bisa dibaca: {e:#}"),
        ),
    }
}

async fn get_models(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let cached = st.models.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if !q.contains_key("refresh") && !cached.is_empty() {
        return json_reply(StatusCode::OK, &Value::Object(cached));
    }
    let cfg = match st.cfg() {
        Ok(c) => c,
        Err(e) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("daftar model gagal diambil: {e:#}"),
            );
        }
    };
    let (claude, codex, agy) = tokio::join!(
        agents::catalog_of(&cfg, "claude"),
        agents::catalog_of(&cfg, "codex"),
        agents::catalog_of(&cfg, "agy")
    );
    let mut found = Map::new();
    found.insert("claude".into(), claude);
    found.insert("codex".into(), codex);
    found.insert("agy".into(), agy);
    st.models
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone_from(&found);
    json_reply(StatusCode::OK, &Value::Object(found))
}

fn skill_catalog(st: &AppState) -> anyhow::Result<Map<String, Value>> {
    let cfg = st.cfg()?;
    let mut repos: Vec<PathBuf> = vec![paths::home()];
    repos.extend(cfg.projects.keys().map(PathBuf::from));
    repos.extend(cfg.repos.keys().map(PathBuf::from));
    repos.extend(cfg.repos.values().flat_map(|g| g.values().map(PathBuf::from)));
    repos.extend(st.registered().into_iter().map(|r| PathBuf::from(r.repo)));
    repos.sort();
    repos.dedup();
    Ok(skills::inventory(&cfg, &repos))
}

async fn get_skills(State(st): State<AppState>) -> Response {
    match skill_catalog(&st) {
        Ok(c) => json_reply(StatusCode::OK, &json!(c.values().collect::<Vec<_>>())),
        Err(e) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Katalog skill gagal dimuat. {e:#}"),
        ),
    }
}

async fn get_skill(State(st): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    let catalog = match skill_catalog(&st) {
        Ok(c) => c,
        Err(e) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Katalog skill gagal dimuat. {e:#}"),
            );
        }
    };
    let item = catalog.get(&id).cloned().unwrap_or_default();
    let body = if item["available"] == true {
        skills::read(Path::new(&s_of(&item, "path")), CAP)
    } else {
        String::new()
    };
    if body.trim().is_empty() {
        return error(StatusCode::NOT_FOUND, "Berkas skill tidak tersedia.");
    }
    reply(StatusCode::OK, body, "text/plain; charset=utf-8")
}

async fn get_runs(State(st): State<AppState>) -> Response {
    let rows: Vec<Value> = st
        .registered()
        .into_iter()
        .take(30)
        .map(|r| {
            let s = events::read_json(&r.run_dir.join("state.json")).unwrap_or_default();
            let text = |k: &str| s[k].as_str().map_or_else(|| "?".to_string(), str::to_string);
            json!({"id": r.id, "repo": r.repo, "feature": s_of(&s, "feature"), "status": text("status"), "stage": text("stage"),
                   "round": s["round"].as_i64().unwrap_or(0), "mode": s_of(&s, "mode")})
        })
        .collect();
    json_reply(StatusCode::OK, &json!(rows))
}

async fn get_repos(State(st): State<AppState>) -> Response {
    let Ok(cfg) = st.cfg() else {
        return json_reply(StatusCode::OK, &json!([]));
    };
    let mut paths: Vec<String> = cfg.projects.keys().cloned().collect();
    paths.extend(cfg.repos.keys().cloned());
    paths.extend(st.registered().into_iter().map(|r| r.repo));
    let mut seen = std::collections::HashSet::new();
    let out: Vec<Value> = paths
        .into_iter()
        .filter(|p| seen.insert(p.clone()) && Path::new(p).is_dir())
        .map(|p| {
            let name = Path::new(&p)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            json!({"path": p, "name": name, "verify": cfg.verify_commands(Path::new(&p))})
        })
        .collect();
    json_reply(StatusCode::OK, &json!(out))
}

fn text_of(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).chars().take(CAP).collect())
}

/// Sidik jari murah isi folder run: dashboard hanya minta data penuh kalau ini berubah.
fn revision(dir: &Path, config: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    let names = ["state.json", "events.jsonl"]
        .into_iter()
        .chain(ARTIFACTS)
        .chain(SUBDIRS);
    names
        .map(|n| dir.join(n))
        .chain(std::iter::once(config.to_path_buf()))
        .map(|p| {
            p.metadata().map_or_else(
                |_| "-".to_string(),
                |m| format!("{}{:09}:{}", m.mtime(), m.mtime_nsec(), m.size()),
            )
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn office_roles(st: &AppState, state: &Value) -> Vec<Value> {
    let roles = state["roles"].as_object().cloned().unwrap_or_default();
    let present: Vec<String> = roles
        .iter()
        .map(|(r, info)| info["kind"].as_str().unwrap_or(r).to_string())
        .collect();
    let missing: Vec<&str> = config::COMPONENTS
        .iter()
        .copied()
        .filter(|c| !present.iter().any(|p| p == c))
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }
    let Ok(cfg) = st.cfg() else { return Vec::new() };
    cfg.roles
        .iter()
        .filter(|(name, _)| !roles.contains_key(*name) && missing.contains(&cfg.kind(name)))
        .map(|(name, r)| json!({"name": name, "kind": cfg.kind(name), "label": r.label}))
        .collect()
}

async fn get_run(
    State(st): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(rec) = st.find(&id) else {
        return error(StatusCode::NOT_FOUND, "tidak ditemukan");
    };
    let d = rec.run_dir;
    let now = revision(&d, &st.config);
    let state = events::read_json(&d.join("state.json")).unwrap_or_default();
    let mut roots = vec![PathBuf::from(&rec.repo)];
    roots.extend(
        state["repos"]
            .as_object()
            .map(|m| {
                m.values()
                    .filter_map(|v| v.as_str().map(PathBuf::from))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
    );
    let busy = roots.iter().any(|p| flow::busy(p));
    if q.get("rev").is_some_and(|r| *r == now) {
        return json_reply(StatusCode::OK, &json!({"same": true, "rev": now, "busy": busy}));
    }
    let lines: Vec<String> = std::fs::read_to_string(d.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let evs: Vec<Value> = lines[lines.len().saturating_sub(600)..]
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut files = Map::new();
    for sub in SUBDIRS {
        let mut names: Vec<String> = std::fs::read_dir(d.join(sub))
            .map(|it| {
                it.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        files.insert(sub.into(), json!(names));
    }
    let mut root = Vec::new();
    for pattern in [
        "resolve-r*.json",
        "diff-*.patch",
        "verify-*.log",
        "audit-*.json",
        "qa-*.json",
        "implement-*.json",
    ] {
        let full = format!("{}/{pattern}", glob::Pattern::escape(&d.to_string_lossy()));
        let mut found: Vec<String> = glob::glob(&full)
            .map(|it| {
                it.filter_map(Result::ok)
                    .filter(|p| p.is_file())
                    .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        root.extend(found);
    }
    files.insert("root".into(), json!(root));
    let artifacts: Map<String, Value> = ARTIFACTS
        .iter()
        .map(|n| ((*n).to_string(), json!(text_of(&d.join(n)))))
        .collect();
    let office = office_roles(&st, &state);
    json_reply(
        StatusCode::OK,
        &json!({"state": state, "busy": busy, "events": evs, "artifacts": artifacts, "files": files, "dir": d.display().to_string(), "rev": now, "office_roles": office}),
    )
}

async fn get_file(
    State(st): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let found = st.find(&id).and_then(|rec| {
        let base = rec.run_dir.canonicalize().ok()?;
        let target = base.join(q.get("name")?).canonicalize().ok()?;
        (target != base && target.starts_with(&base) && target.is_file()).then_some(target)
    });
    match found.and_then(|p| text_of(&p)) {
        Some(t) => reply(StatusCode::OK, t, "text/plain; charset=utf-8"),
        None => reply(
            StatusCode::NOT_FOUND,
            "tidak ditemukan".into(),
            "text/plain; charset=utf-8",
        ),
    }
}

fn parse_body(body: &Bytes) -> Result<Map<String, Value>, Response> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(error(StatusCode::BAD_REQUEST, "body harus objek JSON")),
        Err(e) => Err(error(StatusCode::BAD_REQUEST, e)),
    }
}

async fn save_settings(State(st): State<AppState>, body: Bytes) -> Response {
    let body = match parse_body(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let mut values = Vec::new();
    for k in ["max_rounds", "plan_rounds", "max_questions"] {
        if body.contains_key(k) || k != "max_questions" {
            values.push((k, body.get(k).and_then(Value::as_i64).unwrap_or(-1)));
        }
    }
    if let Err(e) = config::set_numbers(&st.config, &values) {
        return error(StatusCode::BAD_REQUEST, e);
    }
    get_roles(State(st)).await
}

/// Peran dari form dashboard; model dan effort lama dipertahankan untuk agen yang tidak diubah.
fn role_from(name: &str, body: &Map<String, Value>, old: Option<&config::Role>) -> Result<Value, String> {
    let rows = body
        .get("chain")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
        .ok_or("urutan agen tidak boleh kosong")?;
    let mut models: Map<String, Value> = old
        .map(|o| o.models.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
        .unwrap_or_default();
    let mut efforts: Map<String, Value> = old
        .map(|o| o.efforts.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
        .unwrap_or_default();
    let mut slots: Vec<String> = Vec::new();
    for row in rows {
        let agent = row["agent"].as_str().ok_or("agen kosong")?.to_string();
        let field = |k: &str| {
            if agent == "manual" {
                String::new()
            } else {
                row[k].as_str().unwrap_or_default().trim().to_string()
            }
        };
        let (model, effort) = (field("model"), field("effort"));
        if slots.iter().any(|s| config::split(s).0 == agent) {
            slots.push(if model.is_empty() {
                agent
            } else {
                format!("{agent}:{model}")
            });
            continue;
        }
        slots.push(agent.clone());
        for (value, store) in [(model, &mut models), (effort, &mut efforts)] {
            if value.is_empty() {
                store.remove(&agent);
            } else {
                store.insert(agent.clone(), json!(value));
            }
        }
    }
    let timeout = body
        .get("timeout")
        .and_then(Value::as_i64)
        .filter(|t| *t != 0)
        .unwrap_or(900);
    let mut role = json!({"agent": slots[0], "fallback": slots[1..], "timeout": timeout});
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !label.is_empty() {
        role["label"] = json!(label);
    }
    if name != config::IMPLEMENTER {
        role["focus"] = json!(body.get("focus").and_then(Value::as_str).unwrap_or_default().trim());
        role["kind"] = json!(body.get("kind").and_then(Value::as_str).unwrap_or("reviewer"));
    }
    if !models.is_empty() {
        role["models"] = Value::Object(models);
    }
    if !efforts.is_empty() {
        role["efforts"] = Value::Object(efforts);
    }
    Ok(role)
}

/// Model dan effort harus ada di daftar CLI agen (kalau daftarnya sudah dimuat).
fn check_against_catalog(catalog: &Map<String, Value>, role: &Value, old: Option<&config::Role>) -> Result<(), String> {
    let old_slots: Vec<String> = old
        .map(|o| {
            std::iter::once(o.agent.clone())
                .chain(o.fallback.iter().cloned())
                .collect()
        })
        .unwrap_or_default();
    let slots: Vec<String> = std::iter::once(s_of(role, "agent"))
        .chain(strs(&role["fallback"]))
        .collect();
    for slot in slots {
        let (agent, explicit) = config::split(&slot);
        let known: HashMap<String, Value> = catalog
            .get(agent)
            .and_then(|c| c["models"].as_array())
            .map(|ms| ms.iter().map(|m| (s_of(m, "id"), m.clone())).collect())
            .unwrap_or_default();
        let model = explicit
            .map(str::to_string)
            .or_else(|| role["models"][agent].as_str().map(str::to_string));
        let Some(model) = model.filter(|_| !known.is_empty()) else {
            continue;
        };
        let old_model = old.and_then(|o| o.models.get(agent));
        if !known.contains_key(&model)
            && old_model != Some(&model)
            && !(explicit.is_some() && old_slots.contains(&slot))
        {
            return Err(format!("model '{model}' tidak ada di daftar {agent}"));
        }
        if let (Some(effort), Some(m)) = (role["efforts"][agent].as_str(), known.get(&model))
            && !strs(&m["efforts"]).iter().any(|e| e == effort)
        {
            return Err(format!("effort '{effort}' tidak didukung {agent} {model}"));
        }
    }
    Ok(())
}

async fn save_role(State(st): State<AppState>, UrlPath(name): UrlPath<String>, body: Bytes) -> Response {
    let body = match parse_body(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let cfg = match st.cfg() {
        Ok(c) => c,
        Err(e) => return error(StatusCode::BAD_REQUEST, format!("{e:#}")),
    };
    let old = cfg.roles.get(&name);
    if body.get("create") == Some(&json!(true)) && old.is_some() {
        return error(StatusCode::CONFLICT, format!("peran '{name}' sudah ada"));
    }
    let catalog = st.models.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let saved = role_from(&name, &body, old)
        .and_then(|role| check_against_catalog(&catalog, &role, old).map(|()| role))
        .and_then(|role| config::save_role(&st.config, &name, Some(&role)));
    match saved {
        Ok(()) => get_roles(State(st)).await,
        Err(e) => error(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_role(State(st): State<AppState>, UrlPath(name): UrlPath<String>) -> Response {
    match config::save_role(&st.config, &name, None) {
        Ok(()) => get_roles(State(st)).await,
        Err(e) if e.contains("tidak ditemukan") => error(StatusCode::NOT_FOUND, "peran tidak ditemukan"),
        Err(e) => error(StatusCode::BAD_REQUEST, e),
    }
}

/// Path binary untuk menjalankan run dari dashboard. Setelah `cargo build` mengganti binary,
/// Linux melaporkan `.../tim-ai (deleted)`; path tanpa akhiran itu menunjuk binary yang baru.
fn launcher_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s))
}

/// Jalankan `tim-ai <args>` di latar; keluarannya ke `ui-launch.log` di folder state.
fn spawn(st: &AppState, args: &[String]) -> anyhow::Result<(tokio::process::Child, PathBuf, u64)> {
    let log = st.registry.parent().unwrap_or(Path::new(".")).join("ui-launch.log");
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let start = log.metadata().map_or(0, |m| m.len());
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
    let err = out.try_clone()?;
    let child = tokio::process::Command::new(launcher_path(&std::env::current_exe()?))
        .args(args)
        .current_dir(paths::home())
        .env("TIM_AI_CONFIG", &st.config)
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()?;
    Ok((child, log, start))
}

fn output_since(log: &Path, start: u64) -> String {
    let text = std::fs::read(log).unwrap_or_default();
    let start = usize::try_from(start).unwrap_or(0).min(text.len());
    let s = String::from_utf8_lossy(&text[start..]).into_owned();
    let n = s.chars().count();
    s.chars()
        .skip(n.saturating_sub(1500))
        .collect::<String>()
        .trim()
        .to_string()
}

async fn start_run(State(st): State<AppState>, body: Bytes) -> Response {
    let body = match parse_body(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    match start_run_inner(&st, &body).await {
        Ok(id) => json_reply(StatusCode::OK, &json!({"id": id})),
        Err(e) => error(StatusCode::BAD_REQUEST, e),
    }
}

async fn start_run_inner(st: &AppState, body: &Map<String, Value>) -> Result<String, String> {
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or_default();
    if !matches!(mode, "run" | "plan" | "review") {
        return Err("mode harus run, plan, atau review".into());
    }
    let raw = body.get("repo").and_then(Value::as_str).unwrap_or_default();
    let repo = gitutil::toplevel(&paths::expand_tilde(raw)).ok_or("folder itu bukan repo git")?;
    let feature = body
        .get("feature")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if feature.is_empty() && mode != "review" {
        return Err("tulis dulu tugasnya".into());
    }
    let cfg = st.cfg().map_err(|e| format!("{e:#}"))?;
    let mut roots = vec![repo.clone()];
    roots.extend(
        cfg.repos
            .get(repo.to_string_lossy().as_ref())
            .map(|g| g.values().map(PathBuf::from).collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    if roots.iter().any(|p| flow::busy(p)) {
        return Err("masih ada run yang berjalan di repo ini".into());
    }
    if mode == "run" && !gitutil::is_clean(&repo).map_err(|e| e.to_string())? {
        return Err("repo masih punya perubahan yang belum di-commit. Commit atau stash dulu, lalu ulangi".into());
    }
    let mut args = vec![mode.to_string(), "--repo".into(), repo.display().to_string()];
    args.push(if body.get("auto") == Some(&json!(true)) {
        "--auto".into()
    } else {
        "--approve-plan".into()
    });
    for c in body
        .get("verify")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let c = c.as_str().unwrap_or_default().trim().to_string();
        if !c.is_empty() {
            args.extend(["--verify".into(), c]);
        }
    }
    if !feature.is_empty() {
        args.extend(["--".into(), feature]);
    }
    let known: Vec<String> = st.registered().into_iter().map(|r| r.id).collect();
    let (mut child, log, start) = spawn(st, &args).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Some(new) = st
            .registered()
            .into_iter()
            .find(|r| !known.contains(&r.id) && Path::new(&r.repo) == repo)
        {
            return Ok(new.id);
        }
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let out = output_since(&log, start);
    Err(if out.is_empty() {
        "run tidak mulai dalam 15 detik".into()
    } else {
        out
    })
}

async fn run_action(
    State(st): State<AppState>,
    UrlPath((id, action)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let body = match parse_body(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    if !matches!(action.as_str(), "approve" | "resume" | "cancel" | "delete") {
        return error(StatusCode::NOT_FOUND, "tidak ditemukan");
    }
    let Some(rec) = st.find(&id) else {
        return error(StatusCode::NOT_FOUND, "run tidak ditemukan");
    };
    let cfg = match st.cfg() {
        Ok(c) => c,
        Err(e) => return error(StatusCode::BAD_REQUEST, format!("{e:#}")),
    };
    let Some(state) = events::read_json(&rec.run_dir.join("state.json")) else {
        return error(StatusCode::NOT_FOUND, "run tidak ditemukan");
    };
    let run = Run::new(cfg, state);
    let checked = (|| -> anyhow::Result<()> {
        if action == "cancel" {
            return flow::cancel(&run, "Dibatalkan dari dashboard.");
        }
        if action == "delete" {
            flow::remove_run(&rec.run_dir)?;
            return events::compact_in(&st.registry);
        }
        flow::ensure_pm_run(&run)?;
        if run.roots().iter().any(|r| flow::busy(r)) {
            anyhow::bail!("run masih berjalan");
        }
        if run.stage() == "done" {
            anyhow::bail!("run sudah selesai");
        }
        if action == "approve" && run.stage() != "approve" {
            anyhow::bail!("run ini tidak sedang menunggu persetujuan");
        }
        let note: String = body
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .chars()
            .take(2000)
            .collect();
        let mut args = vec!["resume".to_string(), id.clone(), "--repo".into(), rec.repo.clone()];
        if !note.is_empty() {
            args.extend(["--note".into(), note]);
        }
        spawn(&st, &args).map(|_| ())
    })();
    match checked {
        Ok(()) => json_reply(StatusCode::OK, &json!({"ok": true})),
        Err(e) => error(
            StatusCode::BAD_REQUEST,
            e.downcast_ref::<crate::error::Stop>()
                .map_or_else(|| format!("{e:#}"), |s| s.message.clone()),
        ),
    }
}

/// `tim-ai ui`: layani dashboard di 127.0.0.1 sampai Ctrl+C.
///
/// # Errors
/// Port tidak bisa dipakai karena alasan selain sudah terpakai.
pub async fn serve(port: u16) -> anyhow::Result<u8> {
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            crate::say(&format!(
                "Port {port} sudah dipakai, kemungkinan dashboard tim-ai lain masih jalan.\nBuka http://127.0.0.1:{port}, atau matikan yang lama (Ctrl+C di terminalnya), atau pakai port lain: tim-ai ui --port {}",
                port.saturating_add(1)
            ));
            return Ok(1);
        }
        Err(e) => return Err(e.into()),
    };
    crate::say(&format!(
        "Dashboard tim-ai: http://127.0.0.1:{}  (Ctrl+C untuk berhenti)",
        listener.local_addr()?.port()
    ));
    let state = AppState::new(config::path(), events::registry_path());
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(0)
}

#[cfg(test)]
mod tests;
