//! Audit deterministik: cek universal + cek per stack dari catatan Second Brain, tanpa LLM.
//!
//! Catatan stack di `<vault>/_Umum/Stack/*.md` boleh memuat satu blok ```` ```tim-ai ```` berisi
//! `detect:`, `unless:` (glob di akar repo), `verify:`, `audit:`, dan `database:`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::runner::{self, Duration, Env};

static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```tim-ai\n(.*?)```").expect("regex tetap"));
static TESTISH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(^|/)(tests?|__tests__|spec)/|\.(test|spec)\.[a-z]+$|_test\.(go|py)$|(^|/)test_[^/]+\.py$|Test\.php$",
    )
    .expect("regex tetap")
});
static DIFF_FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^diff --git a/(.+?) b/(.+)$").expect("regex tetap"));
static ENV_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|/)\.env(\.[^/]*)?$").expect("regex tetap"));
static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z0-9])([A-Z])").expect("regex tetap"));
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("regex tetap"));

/// Pola secret: (nama, regex).
pub static SECRETS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (
            "kunci privat",
            r"-----BEGIN (?:RSA |EC |OPENSSH |DSA )?PRIVATE KEY-----",
        ),
        ("AWS access key", r"\bAKIA[0-9A-Z]{16}\b"),
        ("token GitHub", r"\b(?:ghp|gho|ghs|github_pat)_[A-Za-z0-9_]{20,}"),
        ("kunci API (sk-)", r"\bsk-[A-Za-z0-9_-]{20,}"),
        ("token Slack", r"\bxox[abprs]-[A-Za-z0-9-]{10,}"),
        (
            "password di kode",
            r#"(?i)\b(?:password|passwd|secret|api_?key|token)\b\s*[:=]\s*['"][^'"\s]{8,}['"]"#,
        ),
    ]
    .into_iter()
    .map(|(n, r)| (n, Regex::new(r).expect("regex tetap")))
    .collect()
});

static SENSITIVE_CODE: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (
            "query SQL mentah",
            r"DB::raw|whereRaw|selectRaw|orderByRaw|->query\(|\.execute\(|\.raw\(|cursor\(",
        ),
        ("HTML mentah", r"innerHTML|dangerouslySetInnerHTML|v-html|\{!!"),
        (
            "eksekusi perintah/kode",
            r"\beval\(|\bexec\(|shell_exec|\bsystem\(|subprocess|os\.system|child_process",
        ),
        (
            "upload atau penyimpanan berkas",
            r"move_uploaded_file|->store\(|->storeAs\(|multer|FormData|createWriteStream",
        ),
        (
            "redirect atau URL dari input",
            r#"redirect\(|res\.redirect|header\(['"]Location"#,
        ),
        (
            "input pengguna langsung",
            r"\$_(GET|POST|REQUEST)|request\(\)->|req\.(query|body|params)",
        ),
        (
            "kata sandi, token, cookie",
            r"Hash::|bcrypt|password_hash|\bjwt\b|setcookie|cookie\(|Set-Cookie",
        ),
    ]
    .into_iter()
    .map(|(n, r)| (n, Regex::new(r).expect("regex tetap")))
    .collect()
});

const DEPS: [&str; 10] = [
    "package.json",
    "package-lock.json",
    "composer.json",
    "composer.lock",
    "requirements.txt",
    "pyproject.toml",
    "go.mod",
    "go.sum",
    "Gemfile",
    "Gemfile.lock",
];
const SOURCE_EXT: [&str; 9] = ["py", "php", "ts", "tsx", "js", "jsx", "go", "rb", "java"];
const SENSITIVE_TOKENS: [&str; 52] = [
    "auth",
    "login",
    "logout",
    "signin",
    "signup",
    "register",
    "session",
    "sessions",
    "password",
    "token",
    "tokens",
    "jwt",
    "oauth",
    "middleware",
    "policy",
    "policies",
    "guard",
    "guards",
    "permission",
    "permissions",
    "role",
    "roles",
    "acl",
    "route",
    "routes",
    "controller",
    "controllers",
    "api",
    "upload",
    "uploads",
    "storage",
    "form",
    "forms",
    "migration",
    "migrations",
    "database",
    "schema",
    "model",
    "models",
    "query",
    "sql",
    "config",
    "docker",
    "dockerfile",
    "nginx",
    "deploy",
    "cors",
    "cookie",
    "cookies",
    "webhook",
    "admin",
    "env",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block {
    pub detect: Vec<String>,
    pub unless: Vec<String>,
    pub verify: Vec<String>,
    pub audit: Vec<String>,
    pub database: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Stack {
    pub name: String,
    /// Isi catatan tanpa bagian mesin.
    pub text: String,
    pub block: Block,
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Verify,
    Audit,
    Database,
}

impl Block {
    fn get(&self, kind: Kind) -> &[String] {
        match kind {
            Kind::Verify => &self.verify,
            Kind::Audit => &self.audit,
            Kind::Database => &self.database,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// pass, fail, warn, lama, atau skip.
    pub status: String,
    pub evidence: String,
}

impl Check {
    fn new(id: &str, title: &str, kind: &str, status: &str, evidence: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            status: status.into(),
            evidence: evidence.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CmdResult {
    pub code: i32,
    pub out: String,
    pub seconds: f64,
}

/// Isi catatan tanpa bagian `## Audit otomatis` dan blok tim-ai, supaya agen tidak mengira cek audit itu tugasnya.
#[must_use]
pub fn prose(text: &str) -> String {
    let mut kept = Vec::new();
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("## ") {
            skipping = line.starts_with("## Audit otomatis");
        }
        if !skipping {
            kept.push(line);
        }
    }
    format!("{}\n", BLOCK.replace_all(&kept.concat(), "").trim())
}

#[must_use]
pub fn parse_block(text: &str) -> Option<Block> {
    let body = BLOCK.captures(text)?.get(1)?.as_str();
    let mut b = Block::default();
    for line in body.lines() {
        let (k, v) = line.split_once(':').unwrap_or((line, ""));
        let k = k.trim();
        let v = if matches!(k, "detect" | "unless") {
            v.split('#').next().unwrap_or_default().trim()
        } else {
            v.trim()
        };
        if v.is_empty() {
            continue;
        }
        let slot = match k {
            "detect" => &mut b.detect,
            "unless" => &mut b.unless,
            "verify" => &mut b.verify,
            "audit" => &mut b.audit,
            "database" => &mut b.database,
            _ => continue,
        };
        slot.push(v.to_string());
    }
    Some(b)
}

fn has(repo: &Path, patterns: &[String]) -> bool {
    let root = glob::Pattern::escape(&repo.to_string_lossy());
    patterns
        .iter()
        .any(|p| glob::glob(&format!("{root}/{p}")).is_ok_and(|mut it| it.next().is_some()))
}

/// Catatan stack yang berlaku untuk repo ini (punya blok tim-ai, `detect` cocok, `unless` tidak).
#[must_use]
pub fn stacks(vault: &Path, repo: &Path) -> Vec<Stack> {
    let Ok(entries) = fs::read_dir(vault.join("_Umum/Stack")) else {
        return Vec::new();
    };
    let mut notes: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    notes.sort();
    notes
        .into_iter()
        .filter_map(|note| {
            let text = fs::read_to_string(&note).ok()?;
            let block = parse_block(&text)?;
            (!block.detect.is_empty() && has(repo, &block.detect) && !has(repo, &block.unless)).then(|| Stack {
                name: note
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                text: prose(&text),
                block,
            })
        })
        .collect()
}

#[must_use]
pub fn stack_commands(vault: &Path, repo: &Path, kind: Kind) -> Vec<String> {
    stacks(vault, repo)
        .iter()
        .flat_map(|s| s.block.get(kind).to_vec())
        .collect()
}

fn scripts(repo: &Path, file: &str) -> serde_json::Map<String, Value> {
    fs::read_to_string(repo.join(file))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["scripts"].as_object().cloned())
        .unwrap_or_default()
}

/// Alasan perintah tidak bisa dijalankan di repo ini (alat atau script tidak ada), atau `None`.
#[must_use]
pub fn missing(cmd: &str, repo: &Path) -> Option<String> {
    let Some(parts) = shlex::split(cmd) else {
        return Some("perintah tidak terbaca".into());
    };
    let exe = parts.first()?.as_str();
    if exe.contains('/') {
        return if repo.join(exe).exists() {
            None
        } else {
            Some(format!("{exe} tidak ada di repo"))
        };
    }
    if runner::which(exe).is_none() {
        return Some(format!("{exe} tidak terpasang"));
    }
    let sub = parts.get(1).map(String::as_str);
    let script = parts.get(2);
    match (exe, sub, script) {
        ("npm", Some("run"), Some(s)) if !scripts(repo, "package.json").contains_key(s) => {
            Some(format!("script npm '{s}' tidak ada"))
        }
        ("composer", Some("run-script" | "run"), Some(s)) if !scripts(repo, "composer.json").contains_key(s) => {
            Some(format!("script composer '{s}' tidak ada"))
        }
        _ => None,
    }
}

fn tail_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

/// Perintah audit atau verifikasi dari config dan catatan stack. Ditulis Key sebagai baris shell, jadi dijalankan lewat `sh -c`.
pub async fn run_cmd(cmd: &str, repo: &Path, env: &Env, timeout_secs: i64) -> CmdResult {
    let argv = ["sh".to_string(), "-c".to_string(), cmd.to_string()];
    let secs = u64::try_from(timeout_secs).unwrap_or(0);
    let o = runner::run(&argv, repo, env, Duration::from_secs(secs), None).await;
    let (code, out) = if o.timed_out {
        (124, "timeout".to_string())
    } else {
        (o.code, format!("{}{}", o.out, o.err))
    };
    CmdResult {
        code,
        out: tail_chars(&out, 20_000),
        seconds: o.seconds,
    }
}

/// Hasil tiap perintah audit sebelum ada perubahan, untuk membedakan masalah lama dari yang baru.
pub async fn baseline(cmds: &[String], repo: &Path, env: &Env, timeout_secs: i64) -> HashMap<String, CmdResult> {
    let mut out = HashMap::new();
    for c in cmds {
        if missing(c, repo).is_none() {
            out.insert(c.clone(), run_cmd(c, repo, env, timeout_secs).await);
        }
    }
    out
}

fn line_set(out: &str) -> BTreeSet<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn tail(out: &str, n: usize) -> String {
    let lines: Vec<&str> = out.trim().lines().filter(|l| !l.trim().is_empty()).collect();
    let mut s = lines.iter().take(n).copied().collect::<Vec<_>>().join("\n");
    if lines.len() > n {
        s.push_str("\n... (+");
        s.push_str(&(lines.len() - n).to_string());
        s.push_str(" baris)");
    }
    s
}

pub async fn command_check(
    cmd: &str,
    repo: &Path,
    env: &Env,
    timeout_secs: i64,
    base: Option<&HashMap<String, CmdResult>>,
) -> Check {
    let mk = |status: &str, ev: String| Check::new(cmd, cmd, "stack", status, ev);
    if let Some(why) = missing(cmd, repo) {
        return mk("skip", why);
    }
    let res = run_cmd(cmd, repo, env, timeout_secs).await;
    if res.code == 0 {
        return mk("pass", format!("exit 0, {} dtk", res.seconds));
    }
    if res.code == 127 || res.out.contains("No module named") {
        let first = tail(&res.out, 1);
        let first = if first.is_empty() {
            "perintah tidak ditemukan".to_string()
        } else {
            first
        };
        return mk("skip", format!("alat tidak terpasang: {first}"));
    }
    if let Some(before) = base.and_then(|b| b.get(cmd)).filter(|b| b.code != 0) {
        let new: Vec<String> = line_set(&res.out).difference(&line_set(&before.out)).cloned().collect();
        if new.is_empty() {
            return mk(
                "lama",
                format!("exit {}, sama seperti sebelum perubahan (masalah lama)", res.code),
            );
        }
        return mk(
            "fail",
            format!(
                "exit {}, {} baris keluaran baru:\n{}",
                res.code,
                new.len(),
                tail(&new.join("\n"), 12)
            ),
        );
    }
    mk("fail", format!("exit {}:\n{}", res.code, tail(&res.out, 12)))
}

#[must_use]
pub fn changed_files(diff: &str) -> Vec<String> {
    let set: BTreeSet<String> = DIFF_FILE
        .captures_iter(diff)
        .map(|c| c[2].to_string())
        .filter(|f| !f.is_empty())
        .collect();
    set.into_iter().collect()
}

#[must_use]
pub fn is_test(file: &str) -> bool {
    TESTISH.is_match(file)
}

/// Berkas diff yang tidak ada di `affected_files` rencana (tes dikecualikan). Kosong kalau rencana tidak punya daftar itu.
#[must_use]
pub fn outside_plan(plan: Option<&Value>, diff: &str) -> Vec<String> {
    let Some(planned) = plan.and_then(|p| p.get("affected_files")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let planned: Vec<&str> = planned.iter().filter_map(Value::as_str).collect();
    changed_files(diff)
        .into_iter()
        .filter(|f| !f.starts_with(".tim-ai/") && !planned.contains(&f.as_str()) && !is_test(f))
        .collect()
}

fn added_lines(diff: &str) -> Vec<&str> {
    diff.lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .map(|l| &l[1..])
        .collect()
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn universal(diff: &str, plan: Option<&Value>, verify_failed: usize, verify_cmds: &[String]) -> Vec<Check> {
    let files: Vec<String> = changed_files(diff)
        .into_iter()
        .filter(|f| !f.starts_with(".tim-ai/"))
        .collect();
    let mut out = Vec::new();
    let mut add =
        |id: &str, title: &str, status: &str, ev: String| out.push(Check::new(id, title, "universal", status, ev));
    if verify_cmds.is_empty() {
        add(
            "verify",
            "Verifikasi proyek lulus",
            "skip",
            "tidak ada perintah verifikasi yang dikonfigurasi".into(),
        );
    } else if verify_failed > 0 {
        add(
            "verify",
            "Verifikasi proyek lulus",
            "fail",
            format!("{verify_failed} dari {} perintah gagal", verify_cmds.len()),
        );
    } else {
        add(
            "verify",
            "Verifikasi proyek lulus",
            "pass",
            format!("{} perintah lulus", verify_cmds.len()),
        );
    }
    if plan.and_then(|p| p.get("affected_files")).is_some_and(|v| !v.is_null()) {
        let extra = outside_plan(plan, diff);
        if extra.is_empty() {
            add(
                "scope",
                "Perubahan sesuai cakupan rencana",
                "pass",
                format!("{} berkas, semua ada di rencana atau berupa tes", files.len()),
            );
        } else {
            add(
                "scope",
                "Perubahan sesuai cakupan rencana",
                "warn",
                format!(
                    "di luar rencana: {}",
                    extra.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
    let ext = |f: &str| {
        Path::new(f)
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let src = files
        .iter()
        .filter(|f| !is_test(f) && SOURCE_EXT.contains(&ext(f).as_str()))
        .count();
    let tests = files.iter().filter(|f| is_test(f)).count();
    if src > 0 {
        if tests > 0 {
            add(
                "tests",
                "Perubahan kode disertai tes",
                "pass",
                format!("{tests} berkas tes diubah"),
            );
        } else {
            add(
                "tests",
                "Perubahan kode disertai tes",
                "warn",
                "kode berubah tapi tidak ada berkas tes yang ikut berubah".into(),
            );
        }
    }
    let mut bad: Vec<String> = added_lines(diff)
        .iter()
        .flat_map(|line| {
            SECRETS
                .iter()
                .filter(|(_, rx)| rx.is_match(line))
                .map(move |(name, _)| format!("{name}: {}", line.trim().chars().take(60).collect::<String>()))
        })
        .collect();
    bad.extend(
        files
            .iter()
            .filter(|f| ENV_FILE.is_match(f) && !f.ends_with(".example") && !f.ends_with(".sample"))
            .map(|f| format!("berkas rahasia ikut berubah: {f}")),
    );
    if bad.is_empty() {
        add(
            "secrets",
            "Tidak ada secret di perubahan",
            "pass",
            "tidak ada pola secret di baris yang ditambah".into(),
        );
    } else {
        add(
            "secrets",
            "Tidak ada secret di perubahan",
            "fail",
            bad.iter().take(6).cloned().collect::<Vec<_>>().join("\n"),
        );
    }
    let deps: Vec<&String> = files
        .iter()
        .filter(|f| {
            Path::new(f.as_str())
                .file_name()
                .is_some_and(|n| DEPS.contains(&n.to_string_lossy().as_ref()))
        })
        .collect();
    if deps.is_empty() {
        add(
            "deps",
            "Dependency tidak berubah tanpa disengaja",
            "pass",
            "tidak ada manifest atau lockfile yang berubah".into(),
        );
    } else {
        add(
            "deps",
            "Dependency tidak berubah tanpa disengaja",
            "warn",
            format!(
                "berubah: {}",
                deps.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
    }
    let n = diff.lines().count();
    add(
        "size",
        "Ukuran perubahan wajar",
        if n > 600 { "warn" } else { "pass" },
        format!("{n} baris diff"),
    );
    out
}

/// Alasan perubahan ini menyentuh area keamanan (kosong = tidak sensitif). Heuristik nama berkas dan pola kode.
#[must_use]
pub fn sensitive(diff: &str) -> Vec<String> {
    let mut reasons = Vec::new();
    for f in changed_files(diff) {
        if f.starts_with(".tim-ai/") || is_test(&f) {
            continue;
        }
        let split = CAMEL.replace_all(&f, "$1 $2").to_lowercase();
        let tokens: BTreeSet<&str> = NON_WORD.split(&split).collect();
        let hit: Vec<&str> = tokens.into_iter().filter(|t| SENSITIVE_TOKENS.contains(t)).collect();
        let env = f.starts_with(".env") || f.contains("/.env");
        if !hit.is_empty() || env {
            let why = if hit.is_empty() {
                "env".to_string()
            } else {
                hit.join(", ")
            };
            reasons.push(format!("berkas {f} ({why})"));
        }
    }
    let added = added_lines(diff).join("\n");
    reasons.extend(
        SENSITIVE_CODE
            .iter()
            .filter(|(_, rx)| rx.is_match(&added))
            .map(|(n, _)| format!("kode: {n}")),
    );
    reasons
}

#[must_use]
pub fn counts(checks: &[Check]) -> [(&'static str, usize); 5] {
    ["pass", "fail", "warn", "lama", "skip"].map(|k| (k, checks.iter().filter(|c| c.status == k).count()))
}

fn count(checks: &[Check], status: &str) -> usize {
    checks.iter().filter(|c| c.status == status).count()
}

#[must_use]
pub fn failed(checks: &[Check]) -> usize {
    count(checks, "fail")
}

#[must_use]
pub fn to_findings(checks: &[Check]) -> Vec<Value> {
    checks
        .iter()
        .filter(|c| c.status == "fail")
        .map(|c| {
            let reason: String = format!("Cek gagal: {}. {}", c.title, c.evidence)
                .chars()
                .take(900)
                .collect();
            serde_json::json!({"severity": "major", "file": "(audit)", "line": 0, "reason": reason,
                               "suggestion": "Perbaiki penyebabnya, lalu cek ini harus lulus."})
        })
        .collect()
}

#[must_use]
pub fn mark(status: &str) -> &'static str {
    match status {
        "pass" => "lulus",
        "fail" => "GAGAL",
        "warn" => "perlu dilihat",
        "lama" => "masalah lama",
        _ => "dilewati",
    }
}

#[must_use]
pub fn to_md(title: &str, checks: &[Check], criteria: &[Value], summary: &str) -> String {
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!(
            "Lulus {}, gagal {}, perlu dilihat {}, masalah lama {}, dilewati {}.",
            count(checks, "pass"),
            count(checks, "fail"),
            count(checks, "warn"),
            count(checks, "lama"),
            count(checks, "skip")
        ),
        String::new(),
    ];
    if !summary.is_empty() {
        lines.extend([summary.to_string(), String::new()]);
    }
    lines.extend(["| Cek | Status | Bukti |".to_string(), "|---|---|---|".to_string()]);
    for x in checks {
        let ev: String = x
            .evidence
            .replace('|', "/")
            .replace('\n', " ; ")
            .chars()
            .take(240)
            .collect();
        lines.push(format!("| {} | {} | {ev} |", x.title, mark(&x.status)));
    }
    if !criteria.is_empty() {
        lines.extend([
            String::new(),
            "| Kriteria selesai dari rencana | Status | Bukti |".into(),
            "|---|---|---|".into(),
        ]);
        for k in criteria {
            let s = |f: &str| k[f].as_str().unwrap_or_default().to_string();
            let ev: String = s("evidence").replace('|', "/").chars().take(240).collect();
            lines.push(format!("| {} | {} | {ev} |", s("criterion"), s("status")));
        }
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{demo_vault, git_repo, stack_note};
    use std::fs;

    #[test]
    fn parse_block_reads_keys_and_ignores_comments() {
        let b = parse_block("x\n```tim-ai\ndetect: a.json  # komentar\nverify: npm test\naudit: npm audit --omit=dev\nbebas: abaikan\n```\n").unwrap();
        assert_eq!(b.detect, ["a.json"]);
        assert_eq!((b.unless.len(), b.database.len()), (0, 0));
        assert_eq!(b.verify, ["npm test"]);
        assert_eq!(b.audit, ["npm audit --omit=dev"]);
        assert!(parse_block("tanpa blok").is_none());
    }

    #[test]
    fn stacks_follow_detect_and_unless() {
        let (tmp, repo) = git_repo();
        let vault = demo_vault(tmp.path(), &repo);
        stack_note(&vault, "Cocok", "detect: a.txt\naudit: true\n");
        stack_note(&vault, "Beda", "detect: tidak-ada.json\naudit: true\n");
        stack_note(&vault, "Dikecualikan", "detect: a.*\nunless: a.txt\naudit: true\n");
        let names: Vec<String> = stacks(&vault, &repo).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Cocok"]);
        assert_eq!(stack_commands(&vault, &repo, Kind::Audit), ["true"]);
    }

    #[test]
    fn prose_drops_machine_section() {
        let text = "# Uji\n\n## Cek sebelum selesai\n- test\n\n## Audit otomatis (dibaca tim-ai)\nCatatan.\n\n```tim-ai\naudit: pyflakes x\n```\n\n## Jebakan\n- awas\n";
        let out = prose(text);
        assert!(!out.contains("pyflakes") && !out.contains("Audit otomatis"));
        assert!(out.contains("## Jebakan") && out.contains("- test"));
    }

    #[test]
    fn missing_tool_script_and_path() {
        let (_t, repo) = git_repo();
        fs::write(repo.join("package.json"), r#"{"scripts": {"ada": "x"}}"#).unwrap();
        if crate::runner::which("npm").is_some() {
            assert_eq!(missing("npm run ada", &repo), None);
            assert!(missing("npm run tidak-ada", &repo).unwrap().contains("tidak ada"));
        }
        assert!(
            missing("alat-yang-tidak-ada --x", &repo)
                .unwrap()
                .contains("tidak terpasang")
        );
        assert!(
            missing("vendor/bin/pint --test", &repo)
                .unwrap()
                .contains("tidak ada di repo")
        );
    }

    fn by_id(checks: Vec<Check>) -> std::collections::HashMap<String, String> {
        checks.into_iter().map(|c| (c.id, c.status)).collect()
    }

    #[test]
    fn universal_flags_secrets_scope_and_deps() {
        let diff = "diff --git a/new.py b/new.py\n+++ b/new.py\n+token = 'abcdefgh12345678'\ndiff --git a/.env b/.env\n+X=1\ndiff --git a/package.json b/package.json\n+x\n";
        let plan = serde_json::json!({"affected_files": ["lain.py"]});
        let by = by_id(universal(diff, Some(&plan), 0, &["true".into()]));
        assert_eq!(by["secrets"], "fail");
        assert_eq!(by["scope"], "warn");
        assert_eq!(by["deps"], "warn");
        assert_eq!(by["tests"], "warn");
        assert_eq!(by["verify"], "pass");
        let clean = by_id(universal("diff --git a/a.txt b/a.txt\n+halo\n", None, 1, &["x".into()]));
        assert_eq!(clean["secrets"], "pass");
        assert_eq!(clean["verify"], "fail");
    }

    #[test]
    fn outside_plan_skips_tests_and_run_dir() {
        let diff: String = ["new.py", "lain.py", "tests/test_new.py", ".tim-ai/x.json"]
            .iter()
            .map(|f| format!("diff --git a/{f} b/{f}\n"))
            .collect::<Vec<_>>()
            .concat();
        assert_eq!(
            outside_plan(Some(&serde_json::json!({"affected_files": ["new.py"]})), &diff),
            ["lain.py"]
        );
        assert_eq!(outside_plan(Some(&serde_json::json!({})), &diff).len(), 0);
        assert_eq!(outside_plan(None, &diff).len(), 0);
    }

    #[tokio::test]
    async fn command_check_baseline_separates_old_from_new() {
        let (_t, repo) = git_repo();
        let env = vec![("PATH".to_string(), std::env::var("PATH").unwrap())];
        let base = baseline(&["false".into()], &repo, &env, 20).await;
        assert_eq!(
            command_check("false", &repo, &env, 20, Some(&base)).await.status,
            "lama"
        );
        assert_eq!(command_check("false", &repo, &env, 20, None).await.status, "fail");
        assert_eq!(command_check("true", &repo, &env, 20, Some(&base)).await.status, "pass");
        assert_eq!(
            command_check("alat-tidak-ada", &repo, &env, 20, None).await.status,
            "skip"
        );
        assert_eq!(
            command_check("python3 -m modul_yang_tidak_ada", &repo, &env, 20, None)
                .await
                .status,
            "skip"
        );
    }

    #[test]
    fn to_md_has_table_and_criteria() {
        let c = Check {
            id: "a".into(),
            title: "Cek A".into(),
            kind: "universal".into(),
            status: "fail".into(),
            evidence: "x|y".into(),
        };
        let md = to_md(
            "Laporan",
            &[c],
            &[serde_json::json!({"criterion": "K", "status": "met", "evidence": "bukti"})],
            "ringkas",
        );
        assert!(md.contains("| Cek A | GAGAL | x/y |"), "{md}");
        assert!(md.contains("| K | met | bukti |"));
    }

    #[test]
    fn sensitive_heuristics() {
        let d = "diff --git a/app/Http/Controllers/AuthController.php b/app/Http/Controllers/AuthController.php\n+DB::raw($x);\n";
        let r = sensitive(d);
        assert!(
            r.iter().any(|x| x.contains("AuthController")) && r.iter().any(|x| x.contains("SQL mentah")),
            "{r:?}"
        );
        assert_eq!(
            sensitive("diff --git a/kalkulator.py b/kalkulator.py\n+def f(): return 1\n").len(),
            0
        );
        assert_eq!(
            sensitive("diff --git a/tests/test_auth.py b/tests/test_auth.py\n+x\n").len(),
            0
        );
    }
}
