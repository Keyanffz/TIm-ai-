use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand};

use crate::error::{Status, Stop};
use std::sync::Arc;

use crate::flow::{self, Run};
use crate::{audit, config, events, gitutil, migrations, runner, say, vaultcheck};

#[derive(Parser, Debug)]
#[command(name = "tim-ai", about = "Orkestrasi tim agen yang dipimpin PM.")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// rencana, kode, verifikasi, review, perbaikan
    Run(StartArgs),
    /// hanya rencana
    Plan(StartArgs),
    /// review perubahan yang belum di-commit
    Review(ReviewArgs),
    /// lanjutkan run yang berhenti
    Resume(ResumeArgs),
    /// daftar run atau detail satu run
    Status(StatusArgs),
    /// audit repo ini: cek universal dan cek stack dari catatan vault; --ai menambah pemeriksaan keamanan oleh AI
    Audit(AuditArgs),
    /// dashboard lokal (127.0.0.1)
    Ui(UiArgs),
    /// cek struktur vault Second Brain
    Vault(VaultArgs),
    /// cek statis migrasi Laravel yang berubah
    #[command(name = "db-check")]
    DbCheck(RepoArgs),
    /// cek login, env, dan file instruksi
    Doctor(RepoArgs),
    /// hapus riwayat run yang sudah selesai (tanpa --yes hanya menampilkan daftarnya)
    Clean(CleanArgs),
    /// pemakaian token, kegagalan, dan durasi per agen dari riwayat run
    Stats(StatsArgs),
}

/// Opsi bersama `run`, `plan`, dan `review`.
#[derive(Args, Debug)]
pub struct Start {
    /// lanjut otomatis setelah rencana siap
    #[arg(long, conflicts_with = "approve_plan")]
    pub auto: bool,
    /// tunggu persetujuan pemilik repo
    #[arg(long)]
    pub approve_plan: bool,
    /// perintah verifikasi (menggantikan config)
    #[arg(long)]
    pub verify: Vec<String>,
    #[arg(long, value_name = "PERAN=AGEN")]
    pub agent: Vec<String>,
    /// model untuk agen utama peran itu, mis. implementer=opus
    #[arg(long, value_name = "PERAN=MODEL")]
    pub model: Vec<String>,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
}

impl Start {
    #[must_use]
    pub fn auto(&self) -> Option<bool> {
        if self.auto {
            Some(true)
        } else if self.approve_plan {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Args, Debug)]
pub struct StartArgs {
    pub feature: String,
    #[command(flatten)]
    pub start: Start,
}

#[derive(Args, Debug)]
pub struct ReviewArgs {
    pub feature: Option<String>,
    #[command(flatten)]
    pub start: Start,
}

#[derive(Args, Debug)]
pub struct ResumeArgs {
    pub id: String,
    #[arg(long, value_name = "PERAN=AGEN")]
    pub agent: Vec<String>,
    #[arg(long, value_name = "PERAN=MODEL")]
    pub model: Vec<String>,
    /// jawaban atau arahan untuk implementer saat run menunggu keputusan
    #[arg(long)]
    pub note: Option<String>,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
}

#[derive(Args, Debug)]
pub struct StatusArgs {
    pub id: Option<String>,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
}

#[derive(Args, Debug)]
pub struct AuditArgs {
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// jalankan juga pemeriksaan keamanan oleh AI atas perubahan yang belum di-commit (membuat run; model hemat sesuai config)
    #[arg(long)]
    pub ai: bool,
    /// dengan --ai: muat skill security-audit penuh dan pakai Opus high (token besar, jalankan sendiri)
    #[arg(long)]
    pub lengkap: bool,
}

#[derive(Args, Debug)]
pub struct UiArgs {
    #[arg(long, default_value_t = 8765)]
    pub port: u16,
}

#[derive(Args, Debug)]
pub struct VaultArgs {
    #[arg(long)]
    pub path: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct CleanArgs {
    /// id run tertentu; tanpa id dipilih run selesai di luar yang terbaru
    pub ids: Vec<String>,
    /// jumlah run selesai terbaru yang tetap disimpan
    #[arg(long, default_value_t = 5)]
    pub keep: usize,
    /// benar-benar hapus (tanpa ini hanya daftar)
    #[arg(long)]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct StatsArgs {
    /// jumlah run terbaru yang ditampilkan satu per satu
    #[arg(long, default_value_t = 10)]
    pub last: usize,
}

#[derive(Args, Debug)]
pub struct RepoArgs {
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
}

/// Titik masuk CLI; mengembalikan kode keluar.
///
/// # Errors
/// `Stop` untuk penghentian yang sudah diketahui, galat lain untuk kegagalan tak terduga.
pub async fn main() -> anyhow::Result<u8> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Doctor(a) => cmd_doctor(&a.repo).await,
        Cmd::Clean(a) => cmd_clean(&a),
        Cmd::Stats(a) => {
            say(&stats(&events::registered(), a.last));
            Ok(0)
        }
        Cmd::Vault(a) => cmd_vault(a.path),
        Cmd::DbCheck(a) => cmd_db_check(&a.repo),
        Cmd::Status(a) => Ok(cmd_status(a.id.as_deref(), &a.repo)),
        Cmd::Audit(a) if !a.ai => cmd_audit(&a.repo).await,
        Cmd::Audit(a) => cmd_audit_ai(&a.repo, a.lengkap).await,
        Cmd::Run(a) => cmd_start(Some(a.feature), &a.start, "run").await,
        Cmd::Plan(a) => cmd_start(Some(a.feature), &a.start, "plan").await,
        Cmd::Review(a) => cmd_start(a.feature, &a.start, "review").await,
        Cmd::Resume(a) => cmd_resume(&a).await,
        Cmd::Ui(a) => crate::ui::serve(a.port).await,
    }
}

fn refused(msg: impl Into<String>) -> anyhow::Error {
    Stop::new(Status::Refused, msg).into()
}

/// Terapkan `--agent PERAN=AGEN` dan `--model PERAN=MODEL` ke run.
fn apply_overrides(run: &mut Run, agents: &[String], models: &[String]) -> anyhow::Result<()> {
    for pair in agents {
        let (role, agent) = pair.split_once('=').unwrap_or((pair, ""));
        if agent.is_empty() || run.s()["roles"].get(role).is_none() {
            return Err(refused(format!(
                "format --agent salah: {pair} (contoh: implementer=codex)"
            )));
        }
        let fallback: Vec<String> = flow::strs(&run.s()["roles"][role]["chain"])
            .into_iter()
            .filter(|a| a != agent)
            .collect();
        if let Some(r) = run.cfg.roles.get_mut(role) {
            r.agent = agent.to_string();
            r.fallback.clone_from(&fallback);
        }
        config::validate(&run.cfg).map_err(refused)?;
        let base = config::split(agent).0.to_string();
        let mut s = run.s();
        s["roles"][role]["chain"] =
            serde_json::json!(std::iter::once(agent.to_string()).chain(fallback).collect::<Vec<_>>());
        let dead: Vec<String> = flow::strs(&s["dead"])
            .into_iter()
            .filter(|d| config::split(d).0 != base)
            .collect();
        s["dead"] = serde_json::json!(dead);
    }
    for pair in models {
        let (role, model) = pair.split_once('=').unwrap_or((pair, ""));
        if model.is_empty() || run.s()["roles"].get(role).is_none() {
            return Err(refused(format!(
                "format --model salah: {pair} (contoh: implementer=opus)"
            )));
        }
        let first = flow::strs(&run.s()["roles"][role]["chain"])
            .first()
            .cloned()
            .unwrap_or_default();
        let (agent, explicit) = config::split(&first);
        let agent = agent.to_string();
        if explicit.is_some() {
            let slot = format!("{agent}:{model}");
            run.s()["roles"][role]["chain"][0] = serde_json::json!(slot);
            if let Some(r) = run.cfg.roles.get_mut(role) {
                r.agent = slot;
            }
        } else {
            run.set_model(role, &agent, model);
        }
    }
    run.save()
}

async fn cmd_start(feature: Option<String>, start: &Start, mode: &str) -> anyhow::Result<u8> {
    let cfg = config::load(&config::path())?;
    let repo = git_root(&start.repo)?;
    let feature = feature.filter(|f| !f.is_empty()).unwrap_or_else(|| {
        if mode == "review" {
            "tinjau perubahan yang belum di-commit".into()
        } else {
            String::new()
        }
    });
    if feature.is_empty() {
        return Err(refused("Deskripsi fitur kosong."));
    }
    let verify = (!start.verify.is_empty()).then_some(start.verify.as_slice());
    let mut run = flow::new_run(cfg, &repo, &feature, mode, start.auto(), verify)?;
    apply_overrides(&mut run, &start.agent, &start.model)?;
    say(&format!(
        "Run {} ({mode}) di {}\nDashboard: tim-ai ui",
        run.id(),
        repo.display()
    ));
    Ok(flow::execute(Arc::new(run)).await)
}

async fn cmd_resume(a: &ResumeArgs) -> anyhow::Result<u8> {
    let cfg = config::load(&config::path())?;
    let cwd = std::path::absolute(&a.repo).unwrap_or_else(|_| a.repo.clone());
    let mut run = flow::load_run(cfg, &a.id, &cwd)?;
    flow::ensure_pm_run(&run)?;
    run.s()["dead"] = serde_json::json!([]);
    apply_overrides(&mut run, &a.agent, &a.model)?;
    if let Some(note) = &a.note {
        flow::work_api::add_note(&run, note);
        run.save()?;
    }
    if run.stage() == "approve" {
        run.update(|s| s["approved"] = serde_json::json!(true))?;
    }
    if run.stage() == "done" {
        say(&format!(
            "Run sudah selesai (status {}).",
            flow::s_of(&run.s(), "status")
        ));
        return Ok(0);
    }
    Ok(flow::execute(Arc::new(run)).await)
}

async fn cmd_audit_ai(repo: &Path, full: bool) -> anyhow::Result<u8> {
    let mut cfg = config::load(&config::path())?;
    let repo = git_root(repo)?;
    cfg.security_ai = "always".into();
    if full {
        let names: Vec<String> = cfg
            .roles
            .keys()
            .filter(|n| cfg.kind(n) == "security")
            .cloned()
            .collect();
        for n in names {
            if let Some(r) = cfg.roles.get_mut(&n) {
                r.models.insert("claude".into(), "opus".into());
                r.efforts.insert("claude".into(), "high".into());
            }
        }
    }
    let run = flow::new_run(
        cfg,
        &repo,
        "audit keamanan perubahan yang belum di-commit",
        "audit",
        None,
        None,
    )?;
    run.update(|s| s["full_security"] = serde_json::json!(full))?;
    say(&format!(
        "Run {} (audit) di {}\nDashboard: tim-ai ui",
        run.id(),
        repo.display()
    ));
    Ok(flow::execute(Arc::new(run)).await)
}

fn git_root(repo: &Path) -> anyhow::Result<PathBuf> {
    let abs = std::path::absolute(repo).unwrap_or_else(|_| repo.to_path_buf());
    gitutil::toplevel(&abs).ok_or_else(|| Stop::new(Status::Refused, "Bukan repo git.").into())
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .map(|e| {
                let p = e.path();
                if p.is_dir() {
                    dir_size(&p)
                } else {
                    e.metadata().map_or(0, |m| m.len())
                }
            })
            .sum()
    })
}

#[allow(clippy::cast_precision_loss)]
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn cmd_clean(a: &CleanArgs) -> anyhow::Result<u8> {
    let rows = events::registered();
    let finished =
        |r: &events::Registered| events::read_json(&r.run_dir.join("state.json")).is_some_and(|s| s["stage"] == "done");
    let targets: Vec<events::Registered> = if a.ids.is_empty() {
        rows.into_iter().filter(|r| finished(r)).skip(a.keep).collect()
    } else {
        let mut picked = Vec::new();
        for id in &a.ids {
            let r = rows
                .iter()
                .find(|r| &r.id == id)
                .ok_or_else(|| refused(format!("run '{id}' tidak ditemukan")))?;
            if !finished(r) {
                return Err(refused(format!(
                    "Run {id} belum selesai; batalkan dulu kalau memang ingin dihapus."
                )));
            }
            picked.push(r.clone());
        }
        picked
    };
    if targets.is_empty() {
        say("Tidak ada run yang perlu dihapus.");
        return Ok(0);
    }
    let total: u64 = targets.iter().map(|r| dir_size(&r.run_dir)).sum();
    for r in &targets {
        let s = events::read_json(&r.run_dir.join("state.json")).unwrap_or_default();
        let feature: String = flow::norm(&flow::s_of(&s, "feature")).chars().take(50).collect();
        say(&format!("- {}  {}  {feature}", r.id, megabytes(dir_size(&r.run_dir))));
    }
    if !a.yes {
        say(&format!(
            "Akan dihapus {} run ({}). Jalankan lagi dengan --yes untuk menghapus.",
            targets.len(),
            megabytes(total)
        ));
        return Ok(0);
    }
    let mut removed = 0;
    for r in &targets {
        match flow::remove_run(&r.run_dir) {
            Ok(()) => removed += 1,
            Err(e) if !a.ids.is_empty() => return Err(e),
            Err(e) => say(&format!("Dilewati {}: {e}", r.id)),
        }
    }
    events::compact_in(&events::registry_path())?;
    say(&format!("Dihapus {removed} run ({}).", megabytes(total)));
    Ok(0)
}

#[derive(Default)]
struct AgentStats {
    calls: u64,
    fails: std::collections::BTreeMap<String, u64>,
    tokens_in: f64,
    tokens_out: f64,
    cache_read: f64,
    cost: f64,
    seconds: f64,
}

fn kilo(n: f64) -> String {
    format!("{}k", (n / 1000.0).round())
}

/// Rekap dari `events.jsonl` dan `state.json` tiap run; `last` run terbaru ditampilkan satu per satu.
fn stats(rows: &[events::Registered], last: usize) -> String {
    use std::fmt::Write;
    if rows.is_empty() {
        return "Belum ada run.".into();
    }
    let mut agents: std::collections::BTreeMap<String, AgentStats> = std::collections::BTreeMap::new();
    for r in rows {
        let text = std::fs::read_to_string(r.run_dir.join("events.jsonl")).unwrap_or_default();
        for e in text
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        {
            let a = agents.entry(flow::s_of(&e, "agent")).or_default();
            let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
            match e["kind"].as_str() {
                Some("result") => {
                    a.calls += 1;
                    a.tokens_in += f(&e["usage"]["in"]);
                    a.tokens_out += f(&e["usage"]["out"]);
                    a.cache_read += f(&e["usage"]["cache_read"]);
                    a.cost += f(&e["usage"]["cost_usd"]);
                    a.seconds += f(&e["seconds"]);
                }
                Some("agent_fail") => *a.fails.entry(flow::s_of(&e, "why")).or_default() += 1,
                _ => {}
            }
        }
    }
    agents.retain(|_, a| a.calls > 0 || !a.fails.is_empty());
    let mut out = format!(
        "Statistik {} run\n\n{:<8} {:>9} {:>6} {:>11} {:>12} {:>10} {:>9} {:>9}\n",
        rows.len(),
        "Agen",
        "Panggilan",
        "Gagal",
        "Token masuk",
        "Token keluar",
        "Dari cache",
        "Biaya USD",
        "Rata-rata"
    );
    for (name, a) in &agents {
        let cache = if a.cache_read > 0.0 {
            format!("{}%", (a.cache_read * 100.0 / a.tokens_in).round())
        } else {
            "-".into()
        };
        #[allow(clippy::cast_precision_loss)]
        let avg = if a.calls > 0 {
            format!("{}s", (a.seconds / a.calls as f64).round())
        } else {
            "-".into()
        };
        let _ = writeln!(
            out,
            "{name:<8} {:>9} {:>6} {:>11} {:>12} {cache:>10} {:>9.2} {avg:>9}",
            a.calls,
            a.fails.values().sum::<u64>(),
            kilo(a.tokens_in),
            kilo(a.tokens_out),
            a.cost
        );
    }
    let fails: Vec<String> = agents
        .iter()
        .flat_map(|(name, a)| a.fails.iter().map(move |(why, n)| format!("{name} {why} {n}x")))
        .collect();
    if !fails.is_empty() {
        let _ = writeln!(out, "Kegagalan: {}", fails.join(", "));
    }
    let _ = writeln!(out, "\nRun terbaru");
    for r in rows.iter().take(last) {
        let s = events::read_json(&r.run_dir.join("state.json")).unwrap_or_default();
        let sum = |k: &str| {
            s["usage"]
                .as_object()
                .map_or(0.0, |m| m.values().map(|u| u[k].as_f64().unwrap_or(0.0)).sum())
        };
        let repo = Path::new(&r.repo)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let feature: String = flow::norm(&flow::s_of(&s, "feature")).chars().take(50).collect();
        let _ = writeln!(
            out,
            "- {}  {repo}  {}  {} masuk / {} keluar  {feature}",
            r.id,
            flow::s_of(&s, "status"),
            kilo(sum("in")),
            kilo(sum("out"))
        );
    }
    out.trim_end().to_string()
}

fn cmd_vault(path: Option<PathBuf>) -> anyhow::Result<u8> {
    let root = match path {
        Some(p) => p,
        None => config::load(&config::path())?.vault,
    };
    let (err, warn) = vaultcheck::check(&root);
    for e in &err {
        say(&format!("GALAT      {e}"));
    }
    for w in &warn {
        say(&format!("PERINGATAN {w}"));
    }
    say(&format!(
        "Vault {}: {} galat, {} peringatan",
        root.display(),
        err.len(),
        warn.len()
    ));
    Ok(u8::from(!err.is_empty()))
}

fn cmd_db_check(repo: &Path) -> anyhow::Result<u8> {
    let repo = git_root(repo)?;
    let (findings, count) = migrations::check(&repo)?;
    say(&format!(
        "Cek migrasi Laravel: {count} berkas berubah, {} temuan.",
        findings.len()
    ));
    for f in &findings {
        say(f);
    }
    Ok(u8::from(!findings.is_empty()))
}

fn cmd_status(id: Option<&str>, repo: &Path) -> u8 {
    let text = |v: &serde_json::Value, k: &str| v[k].as_str().map_or_else(|| "?".to_string(), str::to_string);
    if let Some(id) = id {
        let Some(state) = events::find_run(id, repo).and_then(|d| events::read_json(&d.join("state.json"))) else {
            say(&format!("run '{id}' tidak ditemukan"));
            return Status::Refused.exit_code();
        };
        say(&format!(
            "{}\n  fitur   : {}\n  status  : {} (tahap {}, ronde {})\n  repo    : {}",
            text(&state, "id"),
            text(&state, "feature"),
            text(&state, "status"),
            text(&state, "stage"),
            state["round"],
            text(&state, "repo")
        ));
        if let Some(e) = state["error"].as_str() {
            say(&format!("  catatan : {e}"));
        }
        return 0;
    }
    let rows = events::registered();
    if rows.is_empty() {
        say("Belum ada run.");
    }
    for r in rows.iter().take(10) {
        let s = events::read_json(&r.run_dir.join("state.json")).unwrap_or_default();
        let feature: String = s["feature"].as_str().unwrap_or_default().chars().take(50).collect();
        say(&format!(
            "{}  {:<17} {:<10} {feature}",
            r.id,
            text(&s, "status"),
            text(&s, "stage")
        ));
    }
    0
}

async fn cmd_audit(repo: &Path) -> anyhow::Result<u8> {
    let cfg = config::load(&config::path())?;
    let repo = git_root(repo)?;
    let mut cmds = audit::stack_commands(&cfg.vault, &repo, audit::Kind::Audit);
    for c in cfg.audit_commands(&repo) {
        if !cmds.contains(&c) {
            cmds.push(c);
        }
    }
    let names: Vec<String> = audit::stacks(&cfg.vault, &repo).into_iter().map(|s| s.name).collect();
    let names = if names.is_empty() {
        "tidak ada catatan stack yang cocok".to_string()
    } else {
        names.join(", ")
    };
    let repo_name = repo.file_name().unwrap_or_default().to_string_lossy();
    say(&format!(
        "Audit {repo_name} (stack: {names}); {} cek stack, tanpa LLM",
        cmds.len()
    ));
    let env = runner::clean_env(&cfg);
    let mut checks = audit::universal(&gitutil::diff_all(&repo)?, None, 0, &[]);
    for c in &cmds {
        checks.push(audit::command_check(c, &repo, &env, cfg.audit_timeout, None).await);
    }
    say(&audit::to_md(&format!("Audit {repo_name}"), &checks, &[], ""));
    for c in checks.iter().filter(|c| c.status == "fail" || c.status == "warn") {
        say(&format!("[{}] {}\n{}\n", audit::mark(&c.status), c.title, c.evidence));
    }
    Ok(u8::from(audit::failed(&checks) > 0))
}

async fn probe(argv: Vec<String>, secs: u64) -> runner::Output {
    let env: runner::Env = std::env::vars().collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    runner::run(&argv, &cwd, &env, runner::Duration::from_secs(secs), None).await
}

fn with(mut argv: Vec<String>, extra: &[&str]) -> Vec<String> {
    argv.extend(extra.iter().map(|s| (*s).to_string()));
    argv
}

async fn cmd_doctor(repo: &Path) -> anyhow::Result<u8> {
    let cfg = config::load(&config::path())?;
    let mut leaked: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| cfg.env.remove.contains(k) || cfg.env.remove_prefixes.iter().any(|p| k.starts_with(p.as_str())))
        .collect();
    leaked.sort();
    let leaked = if leaked.is_empty() {
        "tidak ada".to_string()
    } else {
        leaked.join(", ")
    };
    say(&format!("Variabel env yang akan dibuang dari proses anak: {leaked}"));

    let r = probe(with(cfg.command("claude"), &["auth", "status"]), 25).await;
    match serde_json::from_str::<serde_json::Value>(&r.out) {
        Ok(info) if info["loggedIn"].as_bool() == Some(true) => {
            let field = |k: &str| info[k].as_str().unwrap_or("None").to_string();
            say(&format!(
                "claude: login {} ({})",
                field("authMethod"),
                field("subscriptionType")
            ));
        }
        Ok(_) => say("claude: BELUM login"),
        Err(_) => say("claude: status tidak terbaca"),
    }

    let r = probe(with(cfg.command("codex"), &["login", "status"]), 25).await;
    let text = if r.out.trim().is_empty() {
        r.err.trim()
    } else {
        r.out.trim()
    };
    say(&format!(
        "codex: {}",
        text.lines().next().unwrap_or("status tidak terbaca")
    ));

    let r = probe(with(cfg.command("agy"), &["models"]), 30).await;
    say(if r.code == 0 {
        "agy: login OK"
    } else {
        "agy: BELUM login. Jalankan `agy` sekali di terminal untuk masuk (sampai itu peran yang memakai agy jatuh ke cadangan)"
    });

    if let Some(root) = gitutil::toplevel(repo) {
        check_instructions(&root);
    }
    Ok(0)
}

/// AGENTS.md, CLAUDE.md, dan GEMINI.md sebaiknya satu sumber.
fn check_instructions(repo: &Path) {
    let files: Vec<(&str, String)> = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"]
        .into_iter()
        .filter(|n| repo.join(n).is_file() && !repo.join(n).is_symlink())
        .filter_map(|n| std::fs::read_to_string(repo.join(n)).ok().map(|t| (n, t)))
        .filter(|(_, t)| !t.trim().starts_with('@'))
        .collect();
    let names = files.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let distinct: std::collections::HashSet<&String> = files.iter().map(|(_, t)| t).collect();
    let where_ = repo.display();
    if distinct.len() > 1 {
        say(&format!(
            "Instruksi: {names} berbeda isi di {where_}. Jadikan AGENTS.md sumber tunggal dan CLAUDE.md cukup `@AGENTS.md`."
        ));
    } else if files.len() > 1 {
        say(&format!(
            "Instruksi: {names} identik tapi terpisah di {where_}. Cukup satu sumber."
        ));
    }
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::path::PathBuf;

    #[test]
    fn parse_start_flags() {
        let c = Cli::try_parse_from([
            "tim-ai",
            "run",
            "tambah fitur",
            "--auto",
            "--verify",
            "npm test",
            "--verify",
            "true",
            "--model",
            "web=opus",
        ])
        .unwrap();
        let Cmd::Run(a) = c.cmd else { panic!() };
        assert_eq!(a.feature, "tambah fitur");
        assert_eq!(a.start.auto(), Some(true));
        assert_eq!(a.start.verify, ["npm test", "true"]);
        assert_eq!(a.start.model, ["web=opus"]);
        assert_eq!(a.start.repo, PathBuf::from("."));
        assert!(Cli::try_parse_from(["tim-ai", "run", "x", "--auto", "--approve-plan"]).is_err());
        assert!(Cli::try_parse_from(["tim-ai", "run"]).is_err());
        let Cmd::Plan(p) = Cli::try_parse_from(["tim-ai", "plan", "x", "--approve-plan"])
            .unwrap()
            .cmd
        else {
            panic!()
        };
        assert_eq!(p.start.auto(), Some(false));
        let Cmd::Review(r) = Cli::try_parse_from(["tim-ai", "review"]).unwrap().cmd else {
            panic!()
        };
        assert_eq!(r.feature, None);
        assert_eq!(r.start.auto(), None);
        let Cmd::Ui(u) = Cli::try_parse_from(["tim-ai", "ui"]).unwrap().cmd else {
            panic!()
        };
        assert_eq!(u.port, 8765);
        assert!(matches!(
            Cli::try_parse_from(["tim-ai", "db-check"]).unwrap().cmd,
            Cmd::DbCheck(_)
        ));
        let Cmd::Resume(r) = Cli::try_parse_from(["tim-ai", "resume", "abc", "--note", "pakai A"])
            .unwrap()
            .cmd
        else {
            panic!()
        };
        assert_eq!((r.id.as_str(), r.note.as_deref()), ("abc", Some("pakai A")));
    }
}
