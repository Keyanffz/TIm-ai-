//! Alur run yang dipimpin PM: rencana, persetujuan, kerja tim, QA, verifikasi, review, audit, laporan.

mod finish;
mod plan;
mod run;
mod work;

/// Fungsi tahap kerja yang juga dipakai modul tim.
pub mod work_api {
    pub use super::plan::planning_vars;
    pub use super::work::{add_note, contract_note, implement_vars, revision_note, revision_note_round};
}

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Map, Value, json};

pub use run::{CallOpts, Run, Validate, push};

use crate::config::{self, Config};
use crate::error::{Status, Stop};
use crate::{audit, events, gitutil, paths, skills, vault};

pub const STAGES: [(&str, &[&str]); 4] = [
    (
        "run",
        &[
            "product",
            "architecture",
            "design",
            "plan",
            "critique",
            "approve",
            "implement",
            "qa",
            "verify",
            "review",
            "audit",
            "summary",
        ],
    ),
    (
        "plan",
        &["product", "architecture", "design", "plan", "critique", "summary"],
    ),
    ("review", &["verify", "review", "summary"]),
    ("audit", &["verify", "audit", "summary"]),
];
pub const PARTIAL_NOTE: &str = "\n\nAda pekerjaan setengah jadi dari percobaan sebelumnya yang terhenti sebelum selesai (waktu habis atau agen gagal). Cek `git status` dan `git diff` dulu, lanjutkan dari situ. Jangan mulai ulang dan jangan hapus yang sudah ada.\n";
pub const CONTRACT_RULES: &str = "Isi contract dengan endpoint yang berubah. Tulis method dan path publik, lalu request dan response sebagai daftar field berisi name, type, required. Gunakan nama berjalur seperti items[].id untuk field bersarang. Daftar kosong berarti tidak ada field. Siapkan satu binding per komponen yang melayani atau memakai endpoint. Isi component sesuai arahan PM, source dan manifest sebagai path relatif repo, serta path_literal sesuai deklarasi route atau client. Perubahan segmen seperti prefix route harus terlihat pada path publik. Manifest JSON harus bisa dihasilkan dari, atau dicek dengan tes yang menjalankan, kode tiap komponen.";
pub const VERDICTS: [&str; 3] = ["approve", "revise", "blocked"];
const SEVERITIES: [&str; 3] = ["minor", "major", "blocker"];

static NON_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("regex tetap"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("regex tetap"));

fn stop(status: Status, msg: impl Into<String>) -> anyhow::Error {
    Stop::new(status, msg).into()
}

/// Teks dari field JSON (kosong kalau bukan string).
#[must_use]
pub fn s_of(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

/// Array string dari JSON (kosong kalau bukan array).
#[must_use]
pub fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn val_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

#[must_use]
pub fn slug(text: &str) -> String {
    let s: String = NON_SLUG
        .replace_all(&text.to_lowercase(), "-")
        .trim_matches('-')
        .chars()
        .take(30)
        .collect();
    if s.is_empty() { "run".into() } else { s }
}

/// Prompt peran: `prompts/<kind>.md` dengan `{{common}}` dan variabel `{{nama}}` diganti.
///
/// # Errors
/// Berkas prompt tidak ada.
pub fn render(role: &str, kind: &str, vars: &Map<String, Value>) -> anyhow::Result<String> {
    let dir = paths::home().join("prompts");
    let common = fs::read_to_string(dir.join("_common.md"))?;
    let mut text = fs::read_to_string(dir.join(format!("{kind}.md")))
        .map_err(|e| anyhow::anyhow!("prompt {kind}.md tidak terbaca: {e}"))?
        .replace("{{common}}", &common);
    let mut all = vars.clone();
    all.entry("role").or_insert_with(|| json!(role));
    for (k, v) in &all {
        text = text.replace(&format!("{{{{{k}}}}}"), &val_text(v));
    }
    Ok(text)
}

#[must_use]
pub fn norm(text: &str) -> String {
    SPACES.replace_all(text, " ").trim().to_string()
}

fn heavier<'a>(a: &'a str, b: &'a str) -> &'a str {
    let rank = |v: &str| VERDICTS.iter().position(|x| *x == v).unwrap_or(0);
    if rank(b) > rank(a) { b } else { a }
}

/// Tambah temuan; yang sama berkas dan barisnya (line > 0) digabung: severity terberat, semua alasan tetap ada.
pub fn add_finding(acc: &mut Vec<Value>, f: &Value) {
    let rank = |v: &Value| SEVERITIES.iter().position(|x| v == x).unwrap_or(0);
    if f["line"].as_i64().unwrap_or(0) > 0 {
        for m in acc.iter_mut() {
            if m["file"] == f["file"] && m["line"] == f["line"] {
                if rank(&f["severity"]) > rank(&m["severity"]) {
                    m["severity"] = f["severity"].clone();
                }
                let reason = s_of(f, "reason");
                if !s_of(m, "reason").contains(&reason) {
                    m["reason"] = json!(format!("{} | {reason}", s_of(m, "reason")));
                }
                let sug = s_of(f, "suggestion");
                if !sug.is_empty() && !s_of(m, "suggestion").contains(&sug) {
                    m["suggestion"] = json!(
                        format!("{} | {sug}", s_of(m, "suggestion"))
                            .trim_matches([' ', '|'])
                            .to_string()
                    );
                }
                if s_of(m, "evidence").is_empty() {
                    m["evidence"] = json!(s_of(f, "evidence"));
                }
                return;
            }
        }
    }
    acc.push(f.clone());
}

/// Tandai temuan blocker atau major yang kutipannya tidak ada di berkas atau diff. Severity tidak diubah.
pub fn check_quotes(repo: &Path, findings: &mut [Value], diff: &str) -> usize {
    let root = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let hay = norm(diff);
    let mut marked = 0;
    for f in findings.iter_mut() {
        let reason = s_of(f, "reason");
        if f["severity"] == "minor"
            || reason.starts_with("[tanpa kutipan]")
            || reason.starts_with("[kutipan tidak ditemukan]")
        {
            continue;
        }
        let quote = norm(&s_of(f, "evidence"));
        let tag = if quote.is_empty() {
            "[tanpa kutipan] "
        } else {
            let text = root
                .join(s_of(f, "file"))
                .canonicalize()
                .ok()
                .filter(|p| {
                    p.strip_prefix(&root).is_ok_and(|rel| {
                        !rel.components().any(|c| {
                            let c = c.as_os_str().to_string_lossy();
                            c == ".git" || c == ".tim-ai" || c.starts_with(".env")
                        })
                    })
                })
                .and_then(|p| fs::read(p).ok())
                .map(|b| norm(&String::from_utf8_lossy(&b)))
                .unwrap_or_default();
            if text.contains(&quote) || hay.contains(&quote) {
                continue;
            }
            "[kutipan tidak ditemukan] "
        };
        f["reason"] = json!(format!("{tag}{reason}"));
        marked += 1;
    }
    marked
}

fn verify_for(cfg: &Config, root: &Path, repo: &Path, verify: Option<&[String]>, grouped: bool) -> Vec<String> {
    if let Some(v) = verify
        && root == repo
    {
        return v.to_vec();
    }
    let own = cfg.verify_commands(root);
    if !own.is_empty() {
        return own;
    }
    audit::stack_commands(&cfg.vault, root, audit::Kind::Verify)
        .into_iter()
        .filter(|c| grouped || audit::missing(c, root).is_none())
        .collect()
}

/// Buat run baru dan simpan state awalnya.
///
/// # Errors
/// `Stop(refused)` untuk repo yang tidak memenuhi syarat atau peran wajib yang tidak ada.
#[allow(clippy::too_many_lines)]
pub fn new_run(
    cfg: Config,
    repo: &Path,
    feature: &str,
    mode: &str,
    auto: Option<bool>,
    verify: Option<&[String]>,
) -> anyhow::Result<Run> {
    let repo = repo.canonicalize()?;
    let has_kind = |k: &str| {
        cfg.roles
            .iter()
            .any(|(n, _)| n != config::IMPLEMENTER && cfg.kind(n) == k)
    };
    if matches!(mode, "run" | "plan") && !has_kind("product") {
        return Err(stop(
            Status::Refused,
            "Run dan rencana butuh peran Product Manager (kind = \"product\") di config.",
        ));
    }
    if matches!(mode, "run" | "review") && !has_kind("tech_lead") {
        return Err(stop(
            Status::Refused,
            "Tahap review butuh peran Tech Lead (kind = \"tech_lead\") di config.",
        ));
    }
    let repos: Vec<(String, PathBuf)> = if mode == "audit" {
        Vec::new()
    } else {
        cfg.repos
            .get(repo.to_string_lossy().as_ref())
            .map(|m| {
                m.iter()
                    .map(|(c, p)| {
                        (
                            c.clone(),
                            Path::new(p).canonicalize().unwrap_or_else(|_| PathBuf::from(p)),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let distinct: std::collections::HashSet<&PathBuf> = repos.iter().map(|(_, p)| p).collect();
    if distinct.len() != repos.len() {
        return Err(stop(
            Status::Refused,
            "Setiap komponen harus memakai root git yang berbeda.",
        ));
    }
    let mut roots: Vec<PathBuf> = std::iter::once(repo.clone())
        .chain(repos.iter().map(|(_, p)| p.clone()))
        .collect();
    roots.sort();
    roots.dedup();
    for root in &roots {
        let nested = roots.iter().any(|p| p != root && root.starts_with(p));
        if gitutil::toplevel(root).as_deref() != Some(root.as_path()) || nested {
            return Err(stop(
                Status::Refused,
                format!("Repo komponen harus root git terpisah: {}", root.display()),
            ));
        }
        if mode == "run" && !gitutil::is_clean(root)? {
            return Err(stop(
                Status::Refused,
                format!(
                    "Working tree tidak bersih: {}. Commit atau stash dulu, lalu ulangi.",
                    root.display()
                ),
            ));
        }
    }
    for root in &roots {
        gitutil::ensure_excluded(root)?;
        fs::create_dir_all(root.join(".tim-ai"))?;
    }
    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let hex: String = uuid_hex();
    let run_id = format!("{stamp}-{}-{hex}", slug(feature));
    let (mut context, _) = vault::build_context(&cfg.vault, &repo, feature);
    let mut roles = Map::new();
    for name in cfg.role_names() {
        let r = &cfg.roles[name];
        let mut info = json!({"chain": cfg.chain(name), "settings": {"models": r.models, "efforts": r.efforts, "timeout": r.timeout}});
        if name != config::IMPLEMENTER {
            info["focus"] = json!(r.focus);
            info["kind"] = json!(cfg.kind(name));
            info["label"] = json!(r.label);
        }
        roles.insert(name.to_string(), info);
    }
    let grouped = !repos.is_empty();
    let pm = roles
        .iter()
        .find(|(_, i)| i["kind"] == "product")
        .map(|(n, _)| n.clone())
        .unwrap_or_default();
    let first = STAGES.iter().find(|(m, _)| *m == mode).map_or("summary", |(_, s)| s[0]);
    let mut state = json!({
        "id": run_id, "repo": repo.display().to_string(), "feature": feature, "mode": mode, "auto": auto, "stage": first,
        "round": 0, "status": "running", "error": null, "roles": roles, "used": [], "dead": [], "current": null,
        "outcome": if mode == "audit" { json!("done") } else { Value::Null },
        "verify": verify_for(&cfg, &repo, &repo, verify, grouped), "started": events::now(),
    });
    if mode == "run" {
        state["team_pm"] = json!(pm);
        state["auto"] = json!(auto != Some(false));
        state["pm_skills_and_journal"] = json!(true);
    }
    if grouped {
        state["repos"] = json!(
            repos
                .iter()
                .map(|(c, p)| (c.clone(), json!(p.display().to_string())))
                .collect::<Map<_, _>>()
        );
        state["verify_repos"] = json!(
            roots
                .iter()
                .map(|p| (
                    p.display().to_string(),
                    json!(verify_for(&cfg, p, &repo, verify, grouped))
                ))
                .collect::<Map<_, _>>()
        );
    }
    let mut run = Run::new(cfg, state);
    fs::create_dir_all(&run.dir)?;
    if run.pm_extras {
        let mut catalog_roots = vec![repo.clone()];
        catalog_roots.extend(repos.iter().map(|(_, p)| p.clone()));
        run.skill_catalog = skills::inventory(&run.cfg, &catalog_roots);
        events::write_json(&run.path("skill-catalog.json"), &run.skill_catalog)?;
    }
    for (component, root) in &repos {
        if *root != repo {
            let (extra, _) = vault::build_context(&run.cfg.vault, root, feature);
            context += &format!("\n## Repo {component}\n\n{extra}");
        }
    }
    fs::write(run.path("context.md"), context)?;
    events::register(&run.id(), &repo, &run.dir)?;
    run.save()?;
    let chains: Map<String, Value> = run.s()["roles"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v["chain"].clone())).collect())
        .unwrap_or_default();
    run.ev("start", json!({"feature": feature, "mode": mode, "roles": chains}))?;
    Ok(run)
}

fn uuid_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.write_u32(std::process::id());
    format!("{:08x}", h.finish() & 0xffff_ffff)
}

/// Muat run dari `<cwd>/.tim-ai/runs/<id>` atau dari daftar run terdaftar.
///
/// # Errors
/// Run tidak ditemukan.
pub fn load_run(cfg: Config, id: &str, cwd: &Path) -> anyhow::Result<Run> {
    let dir = events::find_run(id, cwd).ok_or_else(|| stop(Status::Refused, format!("run '{id}' tidak ditemukan")))?;
    let state = events::read_json(&dir.join("state.json"))
        .ok_or_else(|| stop(Status::Refused, format!("run '{id}' tidak ditemukan")))?;
    Ok(Run::new(cfg, state))
}

/// Run alur lama (tanpa PM) tidak bisa dilanjutkan di versi Rust.
///
/// # Errors
/// `Stop(refused)` untuk run alur lama.
pub fn ensure_pm_run(run: &Run) -> anyhow::Result<()> {
    let s = run.s();
    if s["mode"] == "run" && s["team_pm"].as_str().is_none_or(str::is_empty) {
        return Err(stop(Status::Refused, "Run ini dibuat alur lama; mulai run baru."));
    }
    Ok(())
}

/// Hapus folder run yang sudah selesai (termasuk yang dibatalkan).
///
/// # Errors
/// `Stop(refused)` kalau run belum selesai atau repo-nya sedang dipakai run lain.
pub fn remove_run(dir: &Path) -> anyhow::Result<()> {
    let state = events::read_json(&dir.join("state.json"))
        .ok_or_else(|| stop(Status::Refused, format!("run di {} tidak ditemukan", dir.display())))?;
    let id = s_of(&state, "id");
    if state["stage"] != "done" {
        return Err(stop(
            Status::Refused,
            format!("Run {id} belum selesai; batalkan dulu kalau memang ingin dihapus."),
        ));
    }
    let mut roots = vec![PathBuf::from(s_of(&state, "repo"))];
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
    if roots.iter().any(|r| busy(r)) {
        return Err(stop(
            Status::Refused,
            format!("Run {id} tidak bisa dihapus: repo-nya sedang dipakai run lain."),
        ));
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

/// Apakah ada run lain yang sedang menulis di repo ini.
#[must_use]
pub fn busy(repo: &Path) -> bool {
    let path = repo.join(".tim-ai").join("lock");
    if !path.exists() {
        return false;
    }
    File::options()
        .append(true)
        .open(&path)
        .is_ok_and(|f| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

/// # Errors
/// Run masih berjalan atau sudah selesai.
pub fn cancel(run: &Run, why: &str) -> anyhow::Result<()> {
    if run.roots().iter().any(|r| busy(r)) {
        return Err(stop(
            Status::Refused,
            "Run masih berjalan, tidak bisa dibatalkan sekarang.",
        ));
    }
    if run.stage() == "done" {
        return Err(stop(Status::Refused, "Run sudah selesai."));
    }
    run.update(|s| {
        s["status"] = json!("cancelled");
        s["error"] = json!(why);
        s["stage"] = json!("done");
    })?;
    run.ev("stop", json!({"status": "cancelled", "message": why}))
}

fn lock_repos(run: &Run) -> anyhow::Result<Vec<File>> {
    let mut held = Vec::new();
    for repo in run.roots() {
        let f = File::options()
            .create(true)
            .append(true)
            .open(repo.join(".tim-ai").join("lock"))?;
        if f.try_lock().is_err() {
            return Err(stop(
                Status::Refused,
                format!("Ada run lain yang sedang menulis di repo ini: {}", repo.display()),
            ));
        }
        held.push(f);
    }
    Ok(held)
}

/// Jalankan run sampai selesai atau berhenti; mengembalikan kode keluar.
pub async fn execute(run: Arc<Run>) -> u8 {
    let held = match lock_repos(&run) {
        Ok(h) => h,
        Err(e) => {
            say_stop(&e);
            return crate::error::exit_code(&e);
        }
    };
    let code = execute_locked(&run).await;
    drop(held);
    code
}

fn say_stop(e: &anyhow::Error) {
    match e.downcast_ref::<Stop>() {
        Some(s) => crate::say(&s.message),
        None => crate::say(&format!("galat: {e:#}")),
    }
}

async fn execute_locked(run: &Arc<Run>) -> u8 {
    let result = async {
        run.update(|s| {
            s["status"] = json!("running");
            s["error"] = Value::Null;
        })?;
        let started = run.get("execution_started") == true;
        if !started {
            let fresh = run.get("mode") == "run" && run.get("used").as_array().is_none_or(Vec::is_empty);
            if fresh && matches!(run.stage().as_str(), "product" | "plan") {
                for p in run.roots() {
                    if !gitutil::is_clean(&p)? {
                        return Err(stop(
                            Status::Refused,
                            format!("Working tree tidak bersih: {}", p.display()),
                        ));
                    }
                }
            }
            run.update(|s| s["execution_started"] = json!(true))?;
        }
        while run.stage() != "done" {
            dispatch(run).await?;
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    match result {
        Ok(()) => {
            let _ = run.save();
            let status = s_of(&run.s(), "status");
            let _ = run.ev("done", json!({"status": status}));
            status_code(&status)
        }
        Err(e) => {
            let (status, message) = match e.downcast_ref::<Stop>() {
                Some(s) => (s.status, s.message.clone()),
                None => (Status::Error, format!("{e:#}")),
            };
            let status_s = serde_json::to_value(status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            let _ = run.update(|s| {
                s["status"] = json!(status_s);
                s["error"] = json!(message);
            });
            let _ = run.ev("stop", json!({"status": status_s, "message": message}));
            crate::say(&message);
            status.exit_code()
        }
    }
}

fn status_code(status: &str) -> u8 {
    serde_json::from_value::<Status>(json!(status)).map_or(0, Status::exit_code)
}

async fn dispatch(run: &Arc<Run>) -> anyhow::Result<()> {
    match run.stage().as_str() {
        "product" => plan::stage_product(run).await,
        "architecture" => plan::stage_architecture(run).await,
        "design" => plan::stage_design(run).await,
        "plan" => plan::stage_plan(run).await,
        "critique" => plan::stage_critique(run).await,
        "approve" => plan::stage_approve(run),
        "implement" => work::stage_implement(run).await,
        "qa" => work::stage_qa(run).await,
        "verify" => work::stage_verify(run).await,
        "review" => work::stage_review(run).await,
        "audit" => finish::stage_audit(run).await,
        "summary" => finish::stage_summary(run).await,
        other => Err(anyhow::anyhow!("tahap tidak dikenal: {other}")),
    }
}
