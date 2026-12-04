use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, anyhow};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Deserializer};

use crate::paths;

pub const AGENTS: [&str; 4] = ["claude", "codex", "agy", "manual"];
pub const IMPLEMENTER_AGENTS: [&str; 3] = ["claude", "codex", "agy"];
pub const COMPONENTS: [&str; 3] = ["backend", "mobile", "web"];
pub const KINDS: [&str; 13] = [
    "product",
    "architect",
    "designer",
    "qa",
    "tech_lead",
    "reviewer",
    "critic",
    "auditor",
    "fixer",
    "security",
    "backend",
    "mobile",
    "web",
];
pub const WRITER_KINDS: [&str; 6] = ["implementer", "qa", "fixer", "backend", "mobile", "web"];
/// Peran inti: penulis umum saat komponen dari PM bukan backend, mobile, atau web.
pub const IMPLEMENTER: &str = "implementer";
const MODES: [&str; 3] = ["auto", "always", "never"];

static ROLE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{1,30}$").expect("regex tetap"));
static ARG_VALUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._:/\[\]-]{1,80}$").expect("regex tetap"));
static OUTSIDE_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"/(?:home|mnt|opt|srv|media|tmp)/[^\n`"'),;:<>]*"#).expect("regex tetap"));

#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    #[serde(default = "default_vault", deserialize_with = "expanded")]
    pub vault: PathBuf,
    #[serde(default = "two")]
    pub max_rounds: i64,
    #[serde(default = "one")]
    pub plan_rounds: i64,
    #[serde(default = "three")]
    pub max_questions: i64,
    #[serde(default = "six_hundred")]
    pub audit_timeout: i64,
    #[serde(default = "auto")]
    pub audit_llm: String,
    #[serde(default = "auto")]
    pub security_ai: String,
    #[serde(default = "six_hundred")]
    pub verify_timeout: i64,
    #[serde(default)]
    pub skills: IndexMap<String, String>,
    #[serde(default)]
    pub agents: IndexMap<String, Vec<String>>,
    #[serde(default)]
    pub env: EnvRules,
    #[serde(default)]
    pub projects: IndexMap<String, Project>,
    #[serde(default)]
    pub repos: IndexMap<String, IndexMap<String, String>>,
    #[serde(default)]
    pub writer_only: Vec<String>,
    #[serde(default)]
    pub roles: IndexMap<String, Role>,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct EnvRules {
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default)]
    pub remove_prefixes: Vec<String>,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Project {
    #[serde(default)]
    pub verify: Vec<String>,
    #[serde(default)]
    pub audit: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub read_dirs: Vec<String>,
    pub security_ai: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Role {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub fallback: Vec<String>,
    #[serde(default)]
    pub models: IndexMap<String, String>,
    #[serde(default)]
    pub efforts: IndexMap<String, String>,
    #[serde(default = "nine_hundred")]
    pub timeout: i64,
    pub kind: Option<String>,
    #[serde(default)]
    pub focus: String,
    #[serde(default)]
    pub label: String,
}

fn default_vault() -> PathBuf {
    paths::expand_tilde("~/Documents/Second Brain")
}
fn expanded<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
    String::deserialize(d).map(|s| paths::expand_tilde(&s))
}
fn one() -> i64 {
    1
}
fn two() -> i64 {
    2
}
fn three() -> i64 {
    3
}
fn six_hundred() -> i64 {
    600
}
fn nine_hundred() -> i64 {
    900
}
fn auto() -> String {
    "auto".into()
}

/// Lokasi config: `TIM_AI_CONFIG`, atau `config.toml` di akar repo tim-ai.
#[must_use]
pub fn path() -> PathBuf {
    std::env::var_os("TIM_AI_CONFIG").map_or_else(|| paths::home().join("config.toml"), PathBuf::from)
}

/// Baca dan validasi config.
///
/// # Errors
/// Berkas tidak terbaca, TOML salah, atau aturan `validate` dilanggar.
pub fn load(path: &Path) -> anyhow::Result<Config> {
    let text = fs::read_to_string(path).with_context(|| format!("membaca {}", path.display()))?;
    let cfg: Config = toml::from_str(&text).with_context(|| format!("config {} tidak valid", path.display()))?;
    validate(&cfg).map_err(|e| anyhow!(e))?;
    Ok(cfg)
}

/// Satu entri rantai: `agy` (model bawaan peran) atau `agy:claude-opus-5-5-medium` (model khusus entri itu).
#[must_use]
pub fn split(slot: &str) -> (&str, Option<&str>) {
    match slot.split_once(':') {
        Some((agent, model)) if !model.is_empty() => (agent, Some(model)),
        Some((agent, _)) => (agent, None),
        None => (slot, None),
    }
}

fn check_range(name: &str, value: i64, top: i64) -> Result<(), String> {
    if (0..=top).contains(&value) {
        Ok(())
    } else {
        Err(format!("{name} harus angka 0-{top}"))
    }
}

/// Aturan config; pesan galat sama dengan versi Python.
///
/// # Errors
/// Pesan pertama yang dilanggar.
pub fn validate(cfg: &Config) -> Result<(), String> {
    for (anchor, components) in &cfg.repos {
        if !Path::new(anchor).is_absolute()
            || components.is_empty()
            || components.keys().any(|c| !COMPONENTS.contains(&c.as_str()))
        {
            return Err("repos harus berisi root absolut dengan komponen backend, mobile, atau web".into());
        }
        if components.values().any(|p| !Path::new(p).is_absolute()) {
            return Err(format!("repos.{anchor}: path komponen harus absolut"));
        }
    }
    if !MODES.contains(&cfg.security_ai.as_str()) {
        return Err("security_ai harus auto, always, atau never".into());
    }
    for (repo, p) in &cfg.projects {
        if !MODES.contains(&p.security_ai.as_deref().unwrap_or("auto")) {
            return Err(format!("projects.{repo}.security_ai harus auto, always, atau never"));
        }
    }
    if !MODES.contains(&cfg.audit_llm.as_str()) {
        return Err("audit_llm harus auto, always, atau never".into());
    }
    if !(10..=3600).contains(&cfg.audit_timeout) {
        return Err("audit_timeout harus angka 10-3600 detik".into());
    }
    check_range("max_rounds", cfg.max_rounds, 5)?;
    check_range("plan_rounds", cfg.plan_rounds, 3)?;
    check_range("max_questions", cfg.max_questions, 5)?;
    if !cfg.roles.contains_key(IMPLEMENTER) {
        return Err(format!("peran inti '{IMPLEMENTER}' tidak ada di config"));
    }
    for (name, r) in &cfg.roles {
        validate_role(cfg, name, r)?;
    }
    Ok(())
}

fn validate_role(cfg: &Config, name: &str, r: &Role) -> Result<(), String> {
    if name == "planner" || r.kind.as_deref() == Some("resolver") {
        return Err(format!(
            "peran {name} milik alur lama yang sudah dihapus; hapus blok [roles.{name}] dari config.toml"
        ));
    }
    if name != IMPLEMENTER {
        if !ROLE_NAME.is_match(name) {
            return Err(format!(
                "nama peran '{name}' tidak valid (huruf kecil, angka, garis bawah; 2-31 karakter)"
            ));
        }
        if !KINDS.contains(&cfg.kind(name)) {
            return Err(format!(
                "peran {name}: jenis harus salah satu dari {}",
                KINDS.join(", ")
            ));
        }
    }
    let chain = cfg.chain(name);
    let unique: std::collections::HashSet<&String> = chain.iter().collect();
    if unique.len() != chain.len() {
        return Err(format!(
            "peran {name}: entri yang sama muncul dua kali (agen yang sama boleh asal modelnya beda, tulis agen:model)"
        ));
    }
    let writer = !cfg.read_only(name);
    for slot in &chain {
        let (agent, model) = split(slot);
        if !AGENTS.contains(&agent) {
            return Err(format!("peran {name}: agen tidak dikenal '{agent}'"));
        }
        if let Some(m) = model
            && (agent == "manual" || !ARG_VALUE.is_match(m))
        {
            return Err(format!("peran {name}: model '{m}' pada '{slot}' tidak valid"));
        }
        if writer && !IMPLEMENTER_AGENTS.contains(&agent) {
            return Err(format!(
                "peran {name} tidak mendukung agen '{agent}' (pilihan: {})",
                IMPLEMENTER_AGENTS.join(", ")
            ));
        }
        if !writer && cfg.writer_only.iter().any(|w| w == agent) {
            return Err(format!(
                "peran {name}: agen '{agent}' hanya boleh menulis kode (writer_only), tidak untuk merencanakan, mengkritik, atau mereview"
            ));
        }
    }
    if let Some(v) = r
        .models
        .values()
        .chain(r.efforts.values())
        .find(|v| !ARG_VALUE.is_match(v))
    {
        return Err(format!("peran {name}: nilai model/effort '{v}' tidak valid"));
    }
    if !(5..=7200).contains(&r.timeout) {
        return Err(format!("peran {name}: timeout harus angka 5-7200 detik"));
    }
    Ok(())
}

impl Config {
    /// Jenis peran. Panic kalau peran tidak ada di config (pemanggil memakai nama dari config).
    #[must_use]
    pub fn kind(&self, role: &str) -> &str {
        if role == IMPLEMENTER {
            return IMPLEMENTER;
        }
        self.roles[role].kind.as_deref().unwrap_or("reviewer")
    }

    #[must_use]
    pub fn read_only(&self, role: &str) -> bool {
        !WRITER_KINDS.contains(&self.kind(role))
    }

    /// `implementer` dulu, lalu peran lain sesuai urutan di berkas.
    #[must_use]
    pub fn role_names(&self) -> Vec<&str> {
        let mut names = vec![IMPLEMENTER];
        names.extend(self.roles.keys().map(String::as_str).filter(|r| *r != IMPLEMENTER));
        names
    }

    #[must_use]
    pub fn chain(&self, role: &str) -> Vec<String> {
        let r = &self.roles[role];
        std::iter::once(r.agent.clone())
            .chain(r.fallback.iter().cloned())
            .collect()
    }

    #[must_use]
    pub fn model_of(&self, role: &str, slot: &str) -> Option<String> {
        let (agent, model) = split(slot);
        model
            .map(str::to_string)
            .or_else(|| self.roles[role].models.get(agent).cloned())
    }

    #[must_use]
    pub fn command(&self, agent: &str) -> Vec<String> {
        self.agents
            .get(agent)
            .cloned()
            .unwrap_or_else(|| vec![agent.to_string()])
    }

    fn project(&self, repo: &Path) -> Option<&Project> {
        self.projects.get(repo.to_string_lossy().as_ref())
    }

    #[must_use]
    pub fn verify_commands(&self, repo: &Path) -> Vec<String> {
        self.project(repo).map(|p| p.verify.clone()).unwrap_or_default()
    }

    #[must_use]
    pub fn audit_commands(&self, repo: &Path) -> Vec<String> {
        self.project(repo).map(|p| p.audit.clone()).unwrap_or_default()
    }

    /// Perintah tambahan yang boleh dijalankan penulis kode tanpa ikut dijalankan orkestrator.
    #[must_use]
    pub fn allow_commands(&self, repo: &Path) -> Vec<String> {
        self.project(repo).map(|p| p.allow.clone()).unwrap_or_default()
    }

    #[must_use]
    pub fn security_mode(&self, repo: &Path) -> &str {
        self.project(repo)
            .and_then(|p| p.security_ai.as_deref())
            .unwrap_or(&self.security_ai)
    }

    #[must_use]
    pub fn skill_path(&self, name: &str) -> PathBuf {
        let raw = self
            .skills
            .get(name)
            .cloned()
            .unwrap_or_else(|| format!("~/.claude/skills/{name}/SKILL.md"));
        paths::expand_tilde(&raw)
    }

    /// Folder di luar repo yang boleh dibaca agen: dari config proyek dan dari teks tugas.
    #[must_use]
    pub fn read_dirs(&self, repo: &Path, text: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .project(repo)
            .map(|p| {
                p.read_dirs
                    .iter()
                    .map(|d| paths::expand_tilde(d).to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        for d in mentioned_dirs(text, repo) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }
}

/// Ubah `config.toml` lewat `toml_edit` (komentar dan urutan tetap), validasi hasilnya, lalu ganti berkasnya.
///
/// # Errors
/// Berkas tidak terbaca, perubahan ditolak, atau hasilnya tidak lolos `validate`.
pub fn edit(path: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), String>) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    change(&mut doc)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, doc.to_string()).map_err(|e| e.to_string())?;
    if let Err(e) = load(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{e:#}"));
    }
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn toml_value(v: &serde_json::Value) -> Option<toml_edit::Item> {
    use toml_edit::{Array, Item, Table, value};
    Some(match v {
        serde_json::Value::String(s) => value(s.as_str()),
        serde_json::Value::Bool(b) => value(*b),
        serde_json::Value::Number(n) => value(n.as_i64()?),
        serde_json::Value::Array(xs) => {
            let mut a = Array::new();
            for x in xs {
                a.push(x.as_str()?);
            }
            value(a)
        }
        serde_json::Value::Object(m) => {
            let mut t = Table::new();
            for (k, x) in m {
                t.insert(k, toml_value(x)?);
            }
            Item::Table(t)
        }
        serde_json::Value::Null => return None,
    })
}

/// Simpan (atau hapus, kalau `role` `None`) satu peran di `[roles.<name>]`.
///
/// # Errors
/// Peran inti dihapus, peran tidak ada, atau hasilnya tidak valid.
pub fn save_role(path: &Path, name: &str, role: Option<&serde_json::Value>) -> Result<(), String> {
    edit(path, |doc| {
        let roles = doc
            .entry("roles")
            .or_insert(toml_edit::table())
            .as_table_mut()
            .ok_or("roles bukan tabel")?;
        roles.set_implicit(true);
        match role {
            None => {
                if name == IMPLEMENTER {
                    return Err("peran inti tidak bisa dihapus".into());
                }
                roles
                    .remove(name)
                    .map(|_| ())
                    .ok_or_else(|| format!("peran '{name}' tidak ditemukan"))
            }
            Some(r) => {
                let item = toml_value(r).ok_or("isi peran tidak valid")?;
                roles.insert(name, item);
                Ok(())
            }
        }
    })
}

/// Ubah angka di tingkat atas config (mis. `max_rounds`).
///
/// # Errors
/// Hasilnya tidak lolos `validate`.
pub fn set_numbers(path: &Path, values: &[(&str, i64)]) -> Result<(), String> {
    edit(path, |doc| {
        for (k, v) in values {
            doc[k] = toml_edit::value(*v);
        }
        Ok(())
    })
}

impl Config {
    /// Rantai peran sebagai baris untuk dashboard: `[{agent, model, effort}]`.
    #[must_use]
    pub fn rows(&self, role: &str) -> Vec<serde_json::Value> {
        let r = &self.roles[role];
        self.chain(role)
            .iter()
            .map(|slot| {
                let agent = split(slot).0;
                serde_json::json!({"agent": agent, "model": self.model_of(role, slot).unwrap_or_default(), "effort": r.efforts.get(agent).cloned().unwrap_or_default()})
            })
            .collect()
    }
}

/// Folder di luar repo yang disebut di teks (path mutlak, boleh berspasi).
/// Agy hanya bisa membaca folder yang didaftarkan lewat `--add-dir`.
#[must_use]
pub fn mentioned_dirs(text: &str, repo: &Path) -> Vec<String> {
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let mut found: Vec<String> = Vec::new();
    for m in OUTSIDE_PATH.find_iter(text) {
        let words: Vec<&str> = m.as_str().trim_end_matches([' ', '.']).split(' ').collect();
        for n in (1..=words.len()).rev() {
            let joined = words[..n].join(" ");
            let trimmed = joined.trim_end_matches([' ', '.', '/']);
            let p = Path::new(if trimmed.is_empty() { "/" } else { trimmed });
            if !p.exists() {
                continue;
            }
            let dir = if p.is_dir() { p } else { p.parent().unwrap_or(p) };
            if let Ok(dir) = dir.canonicalize() {
                let s = dir.to_string_lossy().into_owned();
                if dir != repo
                    && !dir.starts_with(&repo)
                    && !repo.starts_with(&dir)
                    && !found.contains(&s)
                    && dir.components().count() > 3
                {
                    found.push(s);
                }
            }
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    const BASE: &str = r#"
max_rounds = 2
verify_timeout = 30
[roles.implementer]
agent = "claude"
fallback = []
timeout = 20
[roles.pm]
kind = "product"
agent = "codex"
[roles.tech_lead]
kind = "tech_lead"
agent = "codex"
fallback = ["claude", "manual"]
"#;

    fn load_with(extra: &str, implementer: &str) -> (TempDir, anyhow::Result<Config>) {
        let tmp = tempfile::Builder::new().prefix("cfg").tempdir().unwrap();
        let vault = tmp.path().join("Second Brain");
        let text = format!(
            "vault = {:?}\n{}\n{extra}\n",
            vault.to_str().unwrap(),
            BASE.replace(
                "agent = \"claude\"\nfallback = []",
                &format!("agent = \"{implementer}\"\nfallback = []")
            )
        );
        let p = tmp.path().join("config.toml");
        fs::write(&p, text).unwrap();
        let cfg = load(&p);
        (tmp, cfg)
    }

    fn err(extra: &str) -> String {
        format!("{:#}", load_with(extra, "claude").1.unwrap_err())
    }

    #[test]
    fn implementer_rejects_manual_accepts_agy() {
        assert!(load_with("", "agy").1.is_ok());
        let e = format!("{:#}", load_with("", "manual").1.unwrap_err());
        assert!(e.contains("tidak mendukung agen 'manual'"), "{e}");
    }

    #[test]
    fn kinds_and_writers() {
        let (_t, cfg) = load_with(
            "[roles.perbaikan]\nkind = \"fixer\"\nagent = \"claude\"\n[roles.lain]\nagent = \"codex\"\n",
            "claude",
        );
        let cfg = cfg.unwrap();
        assert!(!cfg.read_only("perbaikan"));
        assert!(!cfg.read_only("implementer"));
        assert!(cfg.read_only("lain"));
        assert_eq!(cfg.kind("lain"), "reviewer");
        assert_eq!(cfg.kind("implementer"), "implementer");
        assert!(err("[roles.bebas]\nkind = \"bebas\"\nagent = \"claude\"\n").contains("jenis harus salah satu dari"));
        assert!(err("[roles.perbaikan]\nkind = \"fixer\"\nagent = \"manual\"\n").contains("tidak mendukung agen"));
    }

    #[test]
    fn legacy_roles_named_in_error() {
        assert!(err("[roles.planner]\nagent = \"codex\"\n").contains("peran planner milik alur lama"));
        assert!(
            err("[roles.penengah]\nkind = \"resolver\"\nagent = \"claude\"\n")
                .contains("peran penengah milik alur lama")
        );
    }

    #[test]
    fn chain_split_model_of() {
        let (_t, cfg) = load_with(
            "[roles.web]\nkind = \"web\"\nagent = \"agy:claude-opus-5-5-medium\"\nfallback = [\"codex\"]\n[roles.web.models]\ncodex = \"gpt-6.2-sol\"\n",
            "claude",
        );
        let cfg = cfg.unwrap();
        assert_eq!(cfg.chain("web"), ["agy:claude-opus-5-5-medium", "codex"]);
        assert_eq!(split("agy:m"), ("agy", Some("m")));
        assert_eq!(split("agy"), ("agy", None));
        assert_eq!(
            cfg.model_of("web", "agy:claude-opus-5-5-medium").as_deref(),
            Some("claude-opus-5-5-medium")
        );
        assert_eq!(cfg.model_of("web", "codex").as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(cfg.model_of("web", "claude"), None);
    }

    #[test]
    fn duplicate_slot_and_ranges_rejected() {
        assert!(err("[roles.x1]\nagent = \"codex\"\nfallback = [\"codex\"]\n").contains("muncul dua kali"));
        assert!(err("[roles.x1]\nagent = \"codex\"\ntimeout = 4\n").contains("timeout harus angka 5-7200 detik"));
        assert!(err("[roles.X]\nagent = \"codex\"\n").contains("tidak valid"));
        assert!(err("[roles.x1]\nagent = \"codex:bad model!\"\n").contains("tidak valid"));
        assert!(err("[repos]\n\"relatif\" = { web = \"/a\" }\n").contains("repos harus berisi root absolut"));
    }

    #[test]
    fn top_level_ranges_rejected() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("config.toml");
        fs::write(&p, BASE.replace("max_rounds = 2", "max_rounds = 6")).unwrap();
        assert!(format!("{:#}", load(&p).unwrap_err()).contains("max_rounds harus angka 0-5"));
        fs::write(&p, format!("security_ai = \"kadang\"\n{BASE}")).unwrap();
        assert!(format!("{:#}", load(&p).unwrap_err()).contains("security_ai harus auto, always, atau never"));
    }

    #[test]
    fn role_order_and_vault_expansion() {
        let (_t, cfg) = load_with(
            "[roles.zeta]\nagent = \"codex\"\n[roles.alfa]\nagent = \"codex\"\n",
            "claude",
        );
        let cfg = cfg.unwrap();
        assert_eq!(cfg.role_names(), ["implementer", "pm", "tech_lead", "zeta", "alfa"]);
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("config.toml");
        fs::write(&p, format!("vault = \"~/Second Brain\"\n{BASE}")).unwrap();
        let home = std::env::var("HOME").unwrap();
        assert_eq!(load(&p).unwrap().vault, PathBuf::from(home).join("Second Brain"));
    }

    #[test]
    fn mentioned_dirs_handles_spaces() {
        let tmp = tempfile::Builder::new().tempdir_in(std::env::temp_dir()).unwrap();
        let other = tmp.path().join("Semester 5").join("lain");
        let repo = tmp.path().join("Semester 5").join("repo");
        fs::create_dir_all(&other).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(other.join("berkas.md"), "").unwrap();
        let text = format!("lihat {}/berkas.md.\n{}/src", other.display(), repo.display());
        let found = mentioned_dirs(&text, &repo);
        assert_eq!(found, [other.canonicalize().unwrap().display().to_string()]);
    }

    #[test]
    fn project_lookups() {
        let (_t, cfg) = load_with(
            "[projects.\"/repo/a b\"]\nverify = [\"npm test\"]\naudit = [\"npm audit\"]\nallow = [\"npm run lint\"]\nsecurity_ai = \"never\"\n[agents]\nclaude = [\"python3\", \"fake.py\", \"claude\"]\n",
            "claude",
        );
        let cfg = cfg.unwrap();
        let repo = Path::new("/repo/a b");
        assert_eq!(cfg.verify_commands(repo), ["npm test"]);
        assert_eq!(cfg.audit_commands(repo), ["npm audit"]);
        assert_eq!(cfg.allow_commands(repo), ["npm run lint"]);
        assert_eq!(cfg.security_mode(repo), "never");
        assert_eq!(cfg.security_mode(Path::new("/lain")), "auto");
        assert_eq!(cfg.command("claude"), ["python3", "fake.py", "claude"]);
        assert_eq!(cfg.command("codex"), ["codex"]);
    }

    #[test]
    fn save_role_keeps_comments_and_validates() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("config.toml");
        fs::write(&p, format!("# catatan Key\n{BASE}")).unwrap();
        let role = serde_json::json!({"agent": "claude", "fallback": ["codex"], "timeout": 300, "kind": "security", "focus": "auth", "models": {"claude": "opus"}});
        save_role(&p, "keamanan", Some(&role)).unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("# catatan Key"), "{text}");
        let cfg = load(&p).unwrap();
        assert_eq!(cfg.kind("keamanan"), "security");
        assert_eq!(cfg.roles["keamanan"].models["claude"], "opus");
        let bad = serde_json::json!({"agent": "manual", "fallback": [], "timeout": 300, "kind": "fixer"});
        assert!(save_role(&p, "perbaikan", Some(&bad)).is_err());
        assert!(!fs::read_to_string(&p).unwrap().contains("perbaikan"));
        assert!(save_role(&p, "implementer", None).unwrap_err().contains("peran inti"));
        save_role(&p, "keamanan", None).unwrap();
        assert!(!load(&p).unwrap().roles.contains_key("keamanan"));
        assert!(
            save_role(&p, "tidak_ada", None)
                .unwrap_err()
                .contains("tidak ditemukan")
        );
        set_numbers(&p, &[("max_rounds", 4)]).unwrap();
        assert_eq!(load(&p).unwrap().max_rounds, 4);
        assert!(set_numbers(&p, &[("max_rounds", 9)]).is_err());
    }

    #[test]
    fn rows_show_model_and_effort_per_slot() {
        let (_t, cfg) = load_with(
            "[roles.web]\nkind = \"web\"\nagent = \"agy:gem-x\"\nfallback = [\"codex\"]\n[roles.web.efforts]\ncodex = \"high\"\n",
            "claude",
        );
        let rows = cfg.unwrap().rows("web");
        assert_eq!(
            rows[0],
            serde_json::json!({"agent": "agy", "model": "gem-x", "effort": ""})
        );
        assert_eq!(
            rows[1],
            serde_json::json!({"agent": "codex", "model": "", "effort": "high"})
        );
    }

    #[test]
    fn repo_config_loads() {
        load(&crate::paths::home().join("config.toml")).unwrap();
    }
}
