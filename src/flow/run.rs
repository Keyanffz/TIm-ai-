//! `Run`: keadaan satu run, langkah kerja, dan `call_role` beserta semua pagarnya.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::{PARTIAL_NOTE, STAGES, render, s_of, strs};
use crate::agents::{self, AgentError, Call};
use crate::config::{self, Config, Role};
use crate::error::{Status, Stop};
use crate::{audit, events, gitutil, runner, schema, skills};

/// Pemeriksa tambahan atas JSON agen; kosong berarti lolos.
pub type Validate = Arc<dyn Fn(&Value) -> Vec<String> + Send + Sync>;

/// Opsi panggilan satu peran.
#[derive(Clone, Default)]
pub struct CallOpts {
    pub prompt_kind: Option<String>,
    pub schema_name: Option<String>,
    pub validate: Option<Validate>,
    /// Konsultasi selalu baca-saja, meski penerimanya biasa menulis.
    pub consultation: bool,
    pub title: Option<String>,
    /// Kalau semua agen gagal, kembalikan `None` alih-alih berhenti.
    pub optional: bool,
    /// Repo yang sedang ditulis bersamaan di gelombang ini.
    pub parallel: Vec<PathBuf>,
    pub sandbox: Vec<String>,
    pub batch_id: Option<i64>,
    pub chosen_skills: Option<Vec<Value>>,
}

pub struct Run {
    pub cfg: Config,
    state: Mutex<Value>,
    pub repo: PathBuf,
    pub dir: PathBuf,
    pub repos: IndexMap<String, PathBuf>,
    pub pm_extras: bool,
    pub skill_catalog: Map<String, Value>,
}

fn stop(status: Status, msg: impl Into<String>) -> anyhow::Error {
    Stop::new(status, msg).into()
}

impl Run {
    /// Run dari `state.json`; peran dan rantai agen mengikuti yang dibekukan di state.
    #[must_use]
    pub fn new(mut cfg: Config, state: Value) -> Self {
        let repo = PathBuf::from(s_of(&state, "repo"));
        let dir = repo.join(".tim-ai").join("runs").join(s_of(&state, "id"));
        let repos = state["repos"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(c, p)| (c.clone(), PathBuf::from(p.as_str().unwrap_or_default())))
                    .collect()
            })
            .unwrap_or_default();
        let pm_extras = state["pm_skills_and_journal"] == true;
        let skill_catalog = if pm_extras {
            events::read_json(&dir.join("skill-catalog.json"))
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        } else {
            Map::new()
        };
        if let Some(roles) = state["roles"].as_object() {
            for (name, info) in roles {
                let chain = strs(&info["chain"]);
                let role = cfg.roles.entry(name.clone()).or_insert_with(|| Role {
                    agent: String::new(),
                    fallback: Vec::new(),
                    models: IndexMap::new(),
                    efforts: IndexMap::new(),
                    timeout: 900,
                    kind: Some(info["kind"].as_str().unwrap_or("reviewer").to_string()),
                    focus: String::new(),
                    label: String::new(),
                });
                let settings = &info["settings"];
                if let Some(m) = settings["models"].as_object() {
                    role.models = m
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                        .collect();
                }
                if let Some(m) = settings["efforts"].as_object() {
                    role.efforts = m
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                        .collect();
                }
                if let Some(t) = settings["timeout"].as_i64() {
                    role.timeout = t;
                }
                role.agent = chain.first().cloned().unwrap_or_default();
                role.fallback = chain.iter().skip(1).cloned().collect();
                if let Some(k) = info["kind"].as_str() {
                    role.kind = Some(k.to_string());
                }
            }
        }
        if let Some(models) = state["models"].as_object() {
            for (name, per_agent) in models {
                if let (Some(role), Some(m)) = (cfg.roles.get_mut(name), per_agent.as_object()) {
                    role.models.extend(
                        m.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())),
                    );
                }
            }
        }
        Self {
            cfg,
            state: Mutex::new(state),
            repo,
            dir,
            repos,
            pm_extras,
            skill_catalog,
        }
    }

    /// Kunci state. Jangan dipegang melewati `.await`.
    pub fn s(&self) -> MutexGuard<'_, Value> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Value {
        self.s()[key].clone()
    }

    #[must_use]
    pub fn id(&self) -> String {
        s_of(&self.s(), "id")
    }

    #[must_use]
    pub fn round(&self) -> i64 {
        self.s()["round"].as_i64().unwrap_or(0)
    }

    #[must_use]
    pub fn stage(&self) -> String {
        s_of(&self.s(), "stage")
    }

    pub fn set_model(&mut self, role: &str, agent: &str, model: &str) {
        if let Some(r) = self.cfg.roles.get_mut(role) {
            r.models.insert(agent.into(), model.into());
        }
        let mut s = self.s();
        s["models"][role][agent] = json!(model);
    }

    /// # Errors
    /// `state.json` tidak bisa ditulis.
    pub fn save(&self) -> anyhow::Result<()> {
        let s = self.s();
        events::write_json(&self.dir.join("state.json"), &*s)
    }

    /// Ubah state lalu simpan.
    ///
    /// # Errors
    /// `state.json` tidak bisa ditulis.
    pub fn update(&self, f: impl FnOnce(&mut Value)) -> anyhow::Result<()> {
        let mut s = self.s();
        f(&mut s);
        events::write_json(&self.dir.join("state.json"), &*s)
    }

    /// # Errors
    /// `events.jsonl` tidak bisa ditulis.
    pub fn ev(&self, kind: &str, data: Value) -> anyhow::Result<()> {
        let Value::Object(map) = data else {
            return events::emit(&self.dir, kind, Map::new());
        };
        events::emit(&self.dir, kind, map)
    }

    #[must_use]
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    #[must_use]
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::iter::once(self.repo.clone())
            .chain(self.repos.values().cloned())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    #[must_use]
    pub fn repo_artifact(&self, filename: &str, component: &str) -> PathBuf {
        if component.is_empty() {
            return self.path(filename);
        }
        match filename.rsplit_once('.') {
            Some((stem, ext)) => self.path(&format!("{stem}-{component}.{ext}")),
            None => self.path(&format!("{filename}-{component}")),
        }
    }

    #[must_use]
    pub fn repo_list(&self) -> String {
        if self.repos.is_empty() {
            return self.repo.display().to_string();
        }
        self.repos
            .iter()
            .map(|(c, p)| format!("- {c}: {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Repo yang dikerjakan run ini: `""` untuk run satu repo, atau komponen aktif dari rencana PM.
    #[must_use]
    pub fn work_repos(&self) -> IndexMap<String, PathBuf> {
        if self.repos.is_empty() {
            return IndexMap::from([(String::new(), self.repo.clone())]);
        }
        let Some(product) = events::read_json(&self.path("product.json")) else {
            return self.repos.clone();
        };
        let mut active = strs(&product["components"]);
        active.extend(strs(&self.get("implemented_repos")));
        self.repos
            .iter()
            .filter(|(c, _)| active.contains(c))
            .map(|(c, p)| (c.clone(), p.clone()))
            .collect()
    }

    /// Peran penulis aktif: nama peran ke (komponen, repo).
    ///
    /// # Errors
    /// Komponen di grup repo tidak punya peran penulis.
    pub fn writers(&self) -> anyhow::Result<IndexMap<String, (String, PathBuf)>> {
        let product = events::read_json(&self.path("product.json")).unwrap_or_default();
        let components = strs(&product["components"]);
        if self.repos.is_empty() {
            if components.iter().all(|c| config::COMPONENTS.contains(&c.as_str())) {
                let roles: IndexMap<String, (String, PathBuf)> = components
                    .iter()
                    .filter_map(|c| {
                        self.roles_of(c)
                            .first()
                            .map(|r| (r.clone(), (c.clone(), self.repo.clone())))
                    })
                    .collect();
                let distinct: std::collections::HashSet<&String> = components.iter().collect();
                if !roles.is_empty() && roles.len() == distinct.len() {
                    return Ok(roles);
                }
            }
            return Ok(IndexMap::from([(
                config::IMPLEMENTER.to_string(),
                (String::new(), self.repo.clone()),
            )]));
        }
        let mut writers = IndexMap::new();
        for component in components {
            let Some(role) = self.roles_of(&component).first().cloned() else {
                return Err(stop(
                    Status::WaitingDecision,
                    format!(
                        "Komponen {component} perlu peran penulis di config. Tambahkan perannya lalu mulai run baru."
                    ),
                ));
            };
            let repo = self.repos.get(&component).cloned().unwrap_or_else(|| self.repo.clone());
            writers.insert(role, (component, repo));
        }
        Ok(writers)
    }

    /// Satu langkah kerja bernomor; dashboard menyusun urutan kerja dari event ini.
    ///
    /// # Errors
    /// State atau event tidak bisa ditulis.
    pub fn begin(&self, title: &str, extra: &Value) -> anyhow::Result<i64> {
        let step = {
            let mut s = self.s();
            let n = s["steps"].as_i64().unwrap_or(0) + 1;
            s["steps"] = json!(n);
            let mut step = json!({"n": n, "title": title, "stage": s["stage"]});
            if let (Some(obj), Some(more)) = (step.as_object_mut(), extra.as_object()) {
                obj.extend(more.clone());
            }
            s["now"] = step.clone();
            events::write_json(&self.dir.join("state.json"), &*s)?;
            step
        };
        self.ev("step", step.clone())?;
        Ok(step["n"].as_i64().unwrap_or(0))
    }

    /// Judul langkah untuk peran dan ronde ini, dan apakah langkah ini kembali dari langkah yang lebih akhir.
    #[must_use]
    pub fn title_of(&self, role: &str, rnd: &str) -> (String, bool) {
        let kind = self.cfg.kind(role).to_string();
        let info = self.s()["roles"][role].clone();
        let who = info["label"]
            .as_str()
            .filter(|l| !l.is_empty())
            .unwrap_or(role)
            .to_string();
        let round = self.round();
        let not_first = rnd != "0";
        match kind.as_str() {
            "designer" if rnd.ends_with("design") => (format!("Review desain ronde {}: {who}", round + 1), false),
            "product" => (format!("Prioritas dan kriteria selesai: {who}"), not_first),
            "architect" => (format!("Rancangan arsitektur: {who}"), not_first),
            "designer" => (format!("Rancangan alur layar: {who}"), not_first),
            "critic" => (
                format!("Kritik rencana ronde {}: {who}", rnd.parse::<i64>().unwrap_or(0) + 1),
                false,
            ),
            k if k == "implementer" || config::COMPONENTS.contains(&k) => {
                let title = if rnd == "0" {
                    "Implementasi awal".to_string()
                } else {
                    format!("Implementasi perbaikan dari review ronde {rnd}")
                };
                let suffix = if role == config::IMPLEMENTER {
                    String::new()
                } else {
                    format!(": {who}")
                };
                (title + &suffix, not_first)
            }
            "qa" => (format!("QA ronde {}: {who}", round + 1), round > 0),
            "reviewer" | "tech_lead" => (
                format!("Review ronde {}: {who}", rnd.parse::<i64>().unwrap_or(0) + 1),
                false,
            ),
            "auditor" => (format!("Audit akhir: {who}"), false),
            "security" => (format!("Pemeriksaan keamanan: {who}"), false),
            _ => (format!("Perbaikan temuan audit: {who}"), true),
        }
    }

    /// Folder di luar repo yang boleh dibaca agen.
    #[must_use]
    pub fn read_dirs(&self, repo: &Path, read_only: bool) -> Vec<String> {
        let mut parts = vec![s_of(&self.s(), "feature")];
        for n in ["plan.json", "decisions.md"] {
            if let Ok(t) = std::fs::read_to_string(self.path(n)) {
                parts.push(t);
            }
        }
        let mut dirs = self.cfg.read_dirs(repo, &parts.join("\n"));
        if !self.repos.is_empty() {
            let others: Vec<PathBuf> = self.roots().into_iter().filter(|p| p != repo).collect();
            if read_only {
                dirs.extend(others.iter().map(|p| p.display().to_string()));
            } else {
                dirs.retain(|d| {
                    let d = Path::new(d).canonicalize().unwrap_or_else(|_| PathBuf::from(d));
                    !others.iter().any(|p| d.starts_with(p))
                });
            }
            if repo != self.repo {
                dirs.push(self.dir.display().to_string());
            }
        }
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| seen.insert(d.clone()));
        dirs
    }

    /// # Errors
    /// State atau event tidak bisa ditulis.
    pub fn set_stage(&self, stage: &str) -> anyhow::Result<()> {
        self.update(|s| s["stage"] = json!(stage))?;
        self.ev("stage", json!({"stage": stage, "round": self.round()}))
    }

    /// # Errors
    /// State atau event tidak bisa ditulis.
    pub fn next_stage(&self) -> anyhow::Result<()> {
        let (mode, stage) = {
            let s = self.s();
            (s_of(&s, "mode"), s_of(&s, "stage"))
        };
        let order = STAGES.iter().find(|(m, _)| *m == mode).map_or(&[][..], |(_, o)| *o);
        let next = order
            .iter()
            .position(|x| *x == stage)
            .and_then(|i| order.get(i + 1))
            .copied()
            .unwrap_or("done");
        self.set_stage(next)
    }

    #[must_use]
    pub fn output_file(&self, role: &str, rnd: &str, agent: &str) -> String {
        if agent == "manual" {
            format!("manual/{role}-r{rnd}.json")
        } else {
            format!("agents/{role}-r{rnd}.out.json")
        }
    }

    /// Peran tambahan dengan jenis `kind`, urut sesuai config run.
    #[must_use]
    pub fn roles_of(&self, kind: &str) -> Vec<String> {
        let s = self.s();
        s["roles"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(r, info)| {
                        *r != config::IMPLEMENTER && info["kind"].as_str().unwrap_or("reviewer") == kind
                    })
                    .map(|(r, _)| r.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[must_use]
    pub fn verify_cmds(&self, repo: Option<&Path>) -> Vec<String> {
        let s = self.s();
        let key = repo.unwrap_or(&self.repo).display().to_string();
        let per_repo = &s["verify_repos"][&key];
        strs(if per_repo.is_array() { per_repo } else { &s["verify"] })
    }

    #[must_use]
    pub fn audit_cmds(&self, repo: &Path) -> Vec<String> {
        let mut cmds = audit::stack_commands(&self.cfg.vault, repo, audit::Kind::Audit);
        for c in self.cfg.audit_commands(repo) {
            if !cmds.contains(&c) {
                cmds.push(c);
            }
        }
        cmds
    }

    /// Prefix Bubblewrap untuk penulis paralel: repo rekan, metadata Git, folder run, dan vault baca-saja.
    ///
    /// # Errors
    /// git gagal membaca metadata repo.
    pub fn writer_sandbox(&self, prefix: &[String], repo: &Path) -> anyhow::Result<Vec<String>> {
        let roots = self.roots();
        let mut protected: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
        protected.insert(repo.join(".tim-ai"));
        protected.extend(roots.iter().filter(|r| r.as_path() != repo).cloned());
        for root in &roots {
            protected.extend(gitutil::metadata_dirs(root)?);
        }
        if let Ok(v) = self.cfg.vault.canonicalize()
            && v.is_dir()
        {
            protected.insert(v);
        }
        let mut out = prefix.to_vec();
        for p in protected {
            let p = p.display().to_string();
            out.extend(["--ro-bind".into(), p.clone(), p]);
        }
        Ok(out)
    }

    /// Panggil beberapa peran baca-saja bersamaan; hasil urut sesuai `calls`.
    ///
    /// # Errors
    /// Penghentian pertama dari salah satu panggilan, setelah semua selesai.
    pub async fn call_many(
        self: &Arc<Self>,
        calls: Vec<(String, String, Map<String, Value>)>,
    ) -> anyhow::Result<Vec<(String, Value, String)>> {
        let mut handles = Vec::new();
        for (role, rnd, vars) in calls {
            let run = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                let r = run.call(&role, &rnd, vars, CallOpts::default()).await;
                (role, r)
            }));
        }
        let mut results = Vec::new();
        let mut first_err: Option<anyhow::Error> = None;
        for h in handles {
            match h.await? {
                (role, Ok((data, agent))) => results.push((role, data, agent)),
                (_, Err(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        first_err.map_or(Ok(results), Err)
    }

    /// `call_role` yang tidak boleh kosong.
    ///
    /// # Errors
    /// Lihat [`Run::call_role`].
    pub async fn call(
        &self,
        role: &str,
        rnd: &str,
        vars: Map<String, Value>,
        opts: CallOpts,
    ) -> anyhow::Result<(Value, String)> {
        let opts = CallOpts {
            optional: false,
            ..opts
        };
        self.call_role(role, rnd, vars, opts)
            .await?
            .ok_or_else(|| anyhow::anyhow!("{role} tidak memberi jawaban"))
    }

    fn planning_file(&self, name: &str, rnd: &str) -> PathBuf {
        if rnd == "0" {
            self.path(&format!("{name}.json"))
        } else {
            self.path(&format!("{name}-r{rnd}.json"))
        }
    }

    fn chosen_skills(&self, role: &str, rnd: &str, kind: &str) -> Vec<Value> {
        let plan_round = if matches!(kind, "architect" | "designer") && rnd.parse::<i64>().is_ok() {
            rnd.to_string()
        } else {
            self.round().to_string()
        };
        let product = events::read_json(&self.planning_file("product", &plan_round))
            .or_else(|| events::read_json(&self.path("product.json")))
            .unwrap_or_default();
        product["role_skills"]
            .as_array()
            .and_then(|xs| xs.iter().find(|e| e["role"] == role))
            .and_then(|e| e["skills"].as_array().cloned())
            .unwrap_or_default()
    }

    /// Tambahkan panduan skill pilihan PM ke prompt; mengembalikan skill yang benar-benar dimuat.
    fn load_skills(&self, prompt: &mut String, chosen: &[Value], n: i64, role: &str) -> anyhow::Result<Vec<Value>> {
        let mut loaded = Vec::new();
        // Agy mengirim seluruh prompt sebagai satu argumen proses, jadi total dibatasi sekitar 100 KB.
        let per = i64::try_from(chosen.len().max(1)).unwrap_or(1);
        let allowance = ((100_000 - i64::try_from(prompt.len()).unwrap_or(i64::MAX)) / per - 800).max(0);
        for pick in chosen {
            let id = s_of(pick, "id");
            let item = self.skill_catalog.get(&id).cloned().unwrap_or_default();
            let limit = usize::try_from(allowance).unwrap_or(0).min(skills::BODY_LIMIT);
            let body = if item["available"] == true && allowance > 0 {
                skills::read(Path::new(&s_of(&item, "path")), limit)
            } else {
                String::new()
            };
            if body.trim().is_empty() {
                self.ev("skill_unavailable", json!({"n": n, "role": role, "skill": id}))?;
                continue;
            }
            if loaded.is_empty() {
                prompt.push_str("\n## Skill yang ditugaskan PM\nPakai panduan berikut untuk tugas ini sejauh sesuai dengan brief, izin alat, dan aturan wajib di atas.\n");
            }
            prompt.push_str(&format!(
                "\n### {id}\nAlasan PM: {}\nSumber: {}\n\n{body}\n",
                s_of(pick, "reason"),
                s_of(&item, "path")
            ));
            let mut entry = pick.clone();
            entry["truncated"] = json!(body.ends_with("[bagian akhir dipotong]"));
            loaded.push(entry);
        }
        Ok(loaded)
    }

    fn pause_manual(
        &self,
        role: &str,
        pfile: &Path,
        manual: &Path,
        problems: &[String],
        schema_name: &str,
    ) -> anyhow::Error {
        if let Some(dir) = manual.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.s()["waiting_for"] = json!(manual.display().to_string());
        let _ = self.ev(
            "pause",
            json!({"reason": "manual", "role": role, "prompt": pfile.display().to_string(), "output": manual.display().to_string(), "problems": problems}),
        );
        let mut msg = format!(
            "Menunggu {role} manual.\n  Prompt : {}\n  Tulis  : {}\n  Schema : {}\n  Lalu   : tim-ai resume {}",
            pfile.display(),
            manual.display(),
            schema::path_of(schema_name).display(),
            self.id()
        );
        if !problems.is_empty() {
            msg += &format!("\n  File belum valid:\n    {}", problems.join("\n    "));
        }
        stop(Status::WaitingManual, msg)
    }

    #[allow(clippy::too_many_arguments)]
    /// Pagar setelah tiap percobaan: HEAD tetap, repo yang dijaga tidak berubah, artefak run tidak disentuh.
    fn guard(
        &self,
        role: &str,
        agent: &str,
        repo: &Path,
        revision_before: Option<&str>,
        protected: &[(PathBuf, String)],
        run_before: &str,
        read_only: bool,
    ) -> anyhow::Result<()> {
        if let Some(before) = revision_before
            && gitutil::revision(repo)? != before
        {
            return Err(stop(
                Status::Aborted,
                format!(
                    "{role} ({agent}) mengubah HEAD atau branch di {}; run dihentikan.",
                    repo.display()
                ),
            ));
        }
        for (root, digest) in protected {
            if &gitutil::fingerprint(root)? != digest {
                let why = if read_only {
                    "peran baca-saja mengubah isi repo"
                } else {
                    "mengubah repo di luar tanggung jawab peran"
                };
                return Err(stop(
                    Status::Aborted,
                    format!(
                        "{role} ({agent}) {why}: {}; run dihentikan. Periksa dengan git status.",
                        root.display()
                    ),
                ));
            }
        }
        if gitutil::run_hash(&self.dir)? != run_before {
            return Err(stop(
                Status::Aborted,
                format!(
                    "{role} ({agent}) mengubah berkas di folder run ({}); run dihentikan. Bandingkan dengan prompts/ dan agents/ di folder itu.",
                    self.dir.display()
                ),
            ));
        }
        Ok(())
    }

    fn is_partial(&self, role: &str, repo: &Path) -> bool {
        let s = self.s();
        let repo = repo.display().to_string();
        s["partials"][role] == repo.as_str()
            || (s["partial"] == role && s["partial_repo"].as_str().unwrap_or(repo.as_str()) == repo)
    }

    /// Panggil satu peran lewat rantai agennya dengan semua pagar.
    ///
    /// # Errors
    /// `Stop` untuk pelanggaran pagar, menunggu manual, menunggu keputusan, atau JSON tidak valid dua kali.
    #[allow(clippy::too_many_lines)]
    pub async fn call_role(
        &self,
        role: &str,
        rnd: &str,
        vars: Map<String, Value>,
        o: CallOpts,
    ) -> anyhow::Result<Option<(Value, String)>> {
        let repo = vars
            .get("repo")
            .and_then(Value::as_str)
            .map_or_else(|| self.repo.clone(), PathBuf::from);
        let name = format!("{role}-r{rnd}");
        let (title, back) = o.title.clone().map_or_else(|| self.title_of(role, rnd), |t| (t, false));
        let mut extra = json!({"role": role, "round": self.round(), "back": back});
        if let Some(b) = o.batch_id {
            extra["parallel"] = json!(b);
        }
        let n = self.begin(&title, &extra)?;
        let kind = o.prompt_kind.clone().unwrap_or_else(|| self.cfg.kind(role).to_string());
        let mut v = vars;
        v.entry("skill_options").or_insert_with(|| json!(""));
        let mut prompt = render(role, &kind, &v)?;
        let mut loaded = Vec::new();
        if self.pm_extras && o.schema_name.as_deref() != Some("pm_product") {
            let chosen = o
                .chosen_skills
                .clone()
                .unwrap_or_else(|| self.chosen_skills(role, rnd, &kind));
            loaded = self.load_skills(&mut prompt, &chosen, n, role)?;
        }
        let pfile = self.path(&format!("prompts/{name}.md"));
        std::fs::create_dir_all(self.path("prompts"))?;
        std::fs::write(&pfile, &prompt)?;
        if !loaded.is_empty() {
            self.ev(
                "skills_loaded",
                json!({"n": n, "role": role, "skills": loaded, "file": format!("prompts/{name}.md")}),
            )?;
        }
        let out_file = self.path(&format!("agents/{name}.out.json"));
        std::fs::create_dir_all(self.path("agents"))?;
        let manual = self.path(&format!("manual/{name}.json"));
        let schema_name = o
            .schema_name
            .clone()
            .unwrap_or_else(|| agents::schema_of(&self.cfg, role).to_string());
        if manual.exists() {
            let data = events::read_json(&manual);
            let mut problems = match &data {
                Some(d) => schema::validate(&schema_name, d)?,
                None => vec!["bukan JSON valid".into()],
            };
            if let (Some(check), Some(d), true) = (&o.validate, &data, problems.is_empty()) {
                problems = check(d);
            }
            if !problems.is_empty() {
                return Err(self.pause_manual(role, &pfile, &manual, &problems, &schema_name));
            }
            let data = data.unwrap_or_default();
            let summary: String = data["summary"].as_str().unwrap_or_default().chars().take(300).collect();
            self.ev("result", json!({"n": n, "role": role, "agent": "manual", "file": format!("manual/{name}.json"), "summary": summary}))?;
            return Ok(Some((data, "manual".into())));
        }
        let read_only = o.consultation || self.cfg.read_only(role);
        let mut protected = Vec::new();
        for root in self.roots() {
            if read_only || (root != repo && (o.sandbox.is_empty() || !o.parallel.contains(&root))) {
                let fp = gitutil::fingerprint(&root)?;
                protected.push((root, fp));
            }
        }
        let run_before = gitutil::run_hash(&self.dir)?;
        let start_fp = if read_only {
            None
        } else {
            Some(gitutil::fingerprint(&repo)?)
        };
        let revision_before = if read_only {
            None
        } else {
            Some(gitutil::revision(&repo)?)
        };
        let mut partial = self.is_partial(role, &repo);
        let mut last_error = String::new();
        let (chain, dead) = {
            let s = self.s();
            (strs(&s["roles"][role]["chain"]), strs(&s["dead"]))
        };
        let live: Vec<String> = chain
            .iter()
            .filter(|x| !dead.contains(x) && !dead.contains(&format!("{}:*", config::split(x).0)))
            .cloned()
            .collect();
        if live.is_empty() {
            last_error = format!(
                "semua entri rantai ditandai habis atau tidak bisa dipakai di run ini ({}); tunggu limit pulih, lalu resume",
                chain.join(", ")
            );
        }
        let dirs = self.read_dirs(&repo, read_only);
        for slot in &live {
            let (agent, explicit) = config::split(slot);
            let model = self.cfg.model_of(role, slot);
            if agent == "manual" {
                return Err(self.pause_manual(role, &pfile, &manual, &[], &schema_name));
            }
            self.ev(
                "handoff",
                json!({"frm": "orchestrator", "to": role, "agent": agent, "file": format!("prompts/{name}.md")}),
            )?;
            let mut start = json!({"n": n, "role": role, "agent": agent, "model": model});
            if agent == "agy" && !dirs.is_empty() {
                start["dirs"] = json!(dirs);
            }
            self.ev("agent_start", start)?;
            self.update(|s| s["current"] = json!({"role": role, "agent": agent, "model": model, "n": n}))?;
            last_error.clear();
            let sent = if partial {
                format!("{prompt}{PARTIAL_NOTE}")
            } else {
                prompt.clone()
            };
            if partial {
                std::fs::write(&pfile, &sent)?;
                self.ev("info", json!({"message": format!("{role} ({agent}) melanjutkan pekerjaan setengah jadi dari percobaan sebelumnya")}))?;
            }
            let mut result: Option<(Value, runner::Output, Value)> = None;
            for attempt in 0..2 {
                let text = if attempt == 0 {
                    sent.clone()
                } else {
                    format!(
                        "{sent}\n\nJawaban sebelumnya tidak valid: {last_error}\nJawab ulang hanya dengan JSON yang benar sesuai schema.\n"
                    )
                };
                let mut commands = self.verify_cmds(Some(&repo));
                commands.extend(self.cfg.allow_commands(&repo));
                if self.cfg.kind(role) == "fixer" {
                    commands.extend(self.audit_cmds(&repo));
                }
                let call = Call {
                    agent,
                    role,
                    repo: &repo,
                    prompt: &text,
                    out_file: &out_file,
                    verify: &commands,
                    model: explicit.map(str::to_string),
                    dirs: &dirs,
                    schema_name: Some(&schema_name),
                    read_only: Some(read_only),
                };
                let outcome = agents::invoke(&self.cfg, &call, &runner::clean_env(&self.cfg), &o.sandbox).await;
                let mut stop_retry = false;
                match outcome {
                    Ok((data, res, usage)) => {
                        let problems = o.validate.as_ref().map(|check| check(&data)).unwrap_or_default();
                        if problems.is_empty() {
                            result = Some((data, res, usage));
                            stop_retry = true;
                        } else {
                            last_error = problems.join("; ");
                            self.ev("retry", json!({"n": n, "role": role, "agent": agent, "model": model, "reason": cut(&last_error, 300)}))?;
                        }
                    }
                    Err(AgentError::Failure { kind, detail }) => {
                        last_error = format!("{kind}: {detail}");
                        self.ev("agent_fail", json!({"n": n, "role": role, "agent": agent, "model": model, "why": kind, "detail": cut(&detail, 300)}))?;
                        if matches!(kind.as_str(), "auth" | "limit" | "missing") {
                            let mark = if kind == "limit" {
                                slot.clone()
                            } else {
                                format!("{agent}:*")
                            };
                            self.update(|s| push(&mut s["dead"], json!(mark)))?;
                        }
                        stop_retry = true;
                    }
                    Err(AgentError::Denied(msg)) if attempt == 1 => {
                        last_error = format!("denied: {msg}");
                        self.ev("agent_fail", json!({"n": n, "role": role, "agent": agent, "model": model, "why": "denied", "detail": cut(&msg, 300)}))?;
                    }
                    Err(AgentError::Denied(msg) | AgentError::Invalid(msg)) => {
                        last_error = msg;
                        self.ev("retry", json!({"n": n, "role": role, "agent": agent, "model": model, "reason": cut(&last_error, 300)}))?;
                    }
                }
                self.guard(
                    role,
                    agent,
                    &repo,
                    revision_before.as_deref(),
                    &protected,
                    &run_before,
                    read_only,
                )?;
                if stop_retry {
                    break;
                }
            }
            if result.is_none()
                && !read_only
                && !partial
                && start_fp
                    .as_ref()
                    .is_some_and(|fp| gitutil::fingerprint(&repo).is_ok_and(|now| &now != fp))
            {
                partial = true;
                let repo_s = repo.display().to_string();
                let parallel = !o.parallel.is_empty();
                self.update(|s| {
                    if parallel {
                        s["partials"][role] = json!(repo_s);
                    } else {
                        s["partial"] = json!(role);
                        s["partial_repo"] = json!(repo_s);
                    }
                })?;
            }
            let Some((data, res, usage)) = result else {
                let prefix = last_error.split(':').next().unwrap_or_default();
                if !last_error.is_empty()
                    && !matches!(prefix, "auth" | "limit" | "timeout" | "missing" | "error" | "denied")
                {
                    return Err(stop(
                        Status::Error,
                        format!("{role} ({agent}) dua kali memberi JSON tidak valid: {last_error}"),
                    ));
                }
                continue;
            };
            self.update(|s| {
                push(
                    &mut s["used"],
                    json!({"role": role, "agent": agent, "model": model, "round": rnd_value(rnd)}),
                );
                if !read_only {
                    if s["partial"] == role
                        && let Some(m) = s.as_object_mut()
                    {
                        m.remove("partial");
                        m.remove("partial_repo");
                    }
                    if let Some(p) = s["partials"].as_object_mut() {
                        p.remove(role);
                        if p.is_empty()
                            && let Some(m) = s.as_object_mut()
                        {
                            m.remove("partials");
                        }
                    }
                }
                let total = &mut s["usage"][agent];
                if total.is_null() {
                    *total = json!({"calls": 0, "in": 0, "out": 0, "cost_usd": 0});
                }
                total["calls"] = json!(total["calls"].as_i64().unwrap_or(0) + 1);
                for k in ["in", "out", "cost_usd"] {
                    let sum = total[k].as_f64().unwrap_or(0.0) + usage[k].as_f64().unwrap_or(0.0);
                    total[k] = number((sum * 10_000.0).round() / 10_000.0);
                }
            })?;
            let summary: String = data["summary"].as_str().unwrap_or_default().chars().take(300).collect();
            self.ev(
                "result",
                json!({"n": n, "role": role, "agent": agent, "model": model, "file": format!("agents/{name}.out.json"),
                       "seconds": res.seconds, "usage": usage, "verdict": data.get("verdict"), "summary": summary}),
            )?;
            events::write_json(&out_file, &data)?;
            if !o.parallel.is_empty() {
                self.update(|s| s["parallel_results"][&name] = json!(agent))?;
            }
            return Ok(Some((data, agent.to_string())));
        }
        if o.optional {
            self.ev(
                "info",
                json!({"message": format!("{role} tidak bisa memberi jawaban ({last_error}).")}),
            )?;
            return Ok(None);
        }
        let id = self.id();
        if read_only {
            Err(stop(
                Status::WaitingDecision,
                format!(
                    "semua agen {role} gagal ({last_error}). Atur ulang agen lewat: tim-ai resume {id} --agent {role}=<agen>"
                ),
            ))
        } else {
            Err(stop(
                Status::WaitingDecision,
                format!(
                    "{role} gagal ({last_error}). Putuskan: tim-ai resume {id} --agent {role}=codex (atau agen lain; atau tunggu limit pulih lalu resume)"
                ),
            ))
        }
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Tambahkan ke array JSON; nilai null dijadikan array dulu.
pub fn push(target: &mut Value, item: Value) {
    if !target.is_array() {
        *target = json!([]);
    }
    if let Some(a) = target.as_array_mut() {
        a.push(item);
    }
}

/// Angka bulat tetap bulat di JSON (12, bukan 12.0).
fn number(x: f64) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    if x.fract() == 0.0 && x.abs() < 9e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// Ronde angka disimpan sebagai angka, tag lain (mis. `assign0`) sebagai teks.
fn rnd_value(rnd: &str) -> Value {
    rnd.parse::<i64>().map_or_else(|_| json!(rnd), |n| json!(n))
}
