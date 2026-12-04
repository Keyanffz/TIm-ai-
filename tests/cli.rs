#![allow(clippy::unwrap_used, clippy::missing_panics_doc, clippy::must_use_candidate)]
use std::io::Write as _;

use assert_cmd::Command;
use predicates::str::contains;

fn tim() -> Command {
    Command::cargo_bin("tim-ai").unwrap()
}

#[test]
fn help_lists_subcommands() {
    tim()
        .arg("--help")
        .assert()
        .success()
        .stdout(contains("resume"))
        .stdout(contains("db-check"));
}

#[test]
fn missing_subcommand_exits_2() {
    tim().assert().code(2);
}

/// Config uji dengan agen palsu; dipakai tes biner yang butuh config.
pub fn fake_config(dir: &std::path::Path) -> std::path::PathBuf {
    let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_agent.py");
    let text = format!(
        "vault = {:?}\n[roles.implementer]\nagent = \"claude\"\n[agents]\nclaude = [\"python3\", {f:?}, \"claude\"]\ncodex = [\"python3\", {f:?}, \"codex\"]\nagy = [\"python3\", {f:?}, \"agy\"]\n[env]\nremove = [\"RAHASIA_UJI\"]\n",
        dir.join("vault").to_str().unwrap(),
        f = fake.to_str().unwrap()
    );
    let p = dir.join("config.toml");
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn doctor_reports_env_and_agents() {
    let tmp = tempfile::TempDir::new().unwrap();
    tim()
        .arg("doctor")
        .arg("--repo")
        .arg(tmp.path())
        .env("TIM_AI_CONFIG", fake_config(tmp.path()))
        .env("RAHASIA_UJI", "x")
        .assert()
        .success()
        .stdout(contains("Variabel env yang akan dibuang dari proses anak: RAHASIA_UJI"))
        .stdout(contains("agy: login OK"))
        .stdout(contains("claude: status tidak terbaca"));
}

#[test]
fn vault_reports_counts() {
    let tmp = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(tmp.path().join("v")).unwrap();
    std::fs::write(tmp.path().join("v/Catatan.md"), "tanpa frontmatter [[hilang]]\n").unwrap();
    tim()
        .args(["vault", "--path"])
        .arg(tmp.path().join("v"))
        .assert()
        .code(1)
        .stdout(contains("GALAT      Catatan.md: link rusak [[hilang]]"))
        .stdout(contains("2 galat, 0 peringatan"));
}

#[test]
fn repo_commands_refuse_outside_git() {
    let tmp = tempfile::TempDir::new().unwrap();
    for cmd in ["db-check", "audit"] {
        tim()
            .args([cmd, "--repo"])
            .arg(tmp.path())
            .env("TIM_AI_CONFIG", fake_config(tmp.path()))
            .assert()
            .code(2)
            .stdout(contains("Bukan repo git."));
    }
}

#[test]
fn audit_runs_universal_checks_in_repo() {
    let tmp = tempfile::TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("a.py"), "password = \"supersecret123\"\n").unwrap();
    tim()
        .args(["audit", "--repo"])
        .arg(&repo)
        .env("TIM_AI_CONFIG", fake_config(tmp.path()))
        .assert()
        .code(1)
        .stdout(contains(
            "Audit repo (stack: tidak ada catatan stack yang cocok); 0 cek stack, tanpa LLM",
        ))
        .stdout(contains("| Tidak ada secret di perubahan | GAGAL |"));
}

#[test]
fn status_without_runs() {
    let tmp = tempfile::TempDir::new().unwrap();
    tim()
        .arg("status")
        .env("TIM_AI_CONFIG", fake_config(tmp.path()))
        .env("TIM_AI_STATE", tmp.path().join("state"))
        .assert()
        .success()
        .stdout(contains("Belum ada run."));
}

fn fake_run(tmp: &std::path::Path, id: &str, stage: &str) -> std::path::PathBuf {
    let repo = tmp.join("repo");
    let dir = repo.join(".tim-ai/runs").join(id);
    std::fs::create_dir_all(dir.join("prompts")).unwrap();
    std::fs::write(dir.join("state.json"), format!("{{\"id\": \"{id}\", \"repo\": {:?}, \"stage\": \"{stage}\", \"status\": \"done\", \"feature\": \"f\", \"round\": 0}}", repo.to_str().unwrap())).unwrap();
    std::fs::write(dir.join("prompts/pm-r0.md"), "x".repeat(2000)).unwrap();
    let reg = tmp.join("state/runs.jsonl");
    std::fs::create_dir_all(reg.parent().unwrap()).unwrap();
    let line = format!(
        "{{\"id\": \"{id}\", \"repo\": {:?}, \"run_dir\": {:?}, \"ts\": \"t\"}}\n",
        repo.to_str().unwrap(),
        dir.to_str().unwrap()
    );
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&reg)
        .unwrap()
        .write_all(line.as_bytes())
        .unwrap();
    dir
}

#[test]
fn clean_lists_then_deletes_finished_runs_beyond_keep() {
    let tmp = tempfile::TempDir::new().unwrap();
    let old = fake_run(tmp.path(), "r1-lama", "done");
    let waiting = fake_run(tmp.path(), "r2-menunggu", "implement");
    let newer = fake_run(tmp.path(), "r3-baru", "done");
    let newest = fake_run(tmp.path(), "r4-terbaru", "done");
    let run = |args: &[&str]| tim().args(args).env("TIM_AI_STATE", tmp.path().join("state")).assert();
    run(&["clean", "--keep", "2"])
        .success()
        .stdout(contains("r1-lama"))
        .stdout(contains("--yes"));
    assert!(old.exists());
    run(&["clean", "--keep", "2", "--yes"])
        .success()
        .stdout(contains("Dihapus 1 run"));
    assert!(!old.exists() && waiting.exists() && newer.exists() && newest.exists());
    let reg = std::fs::read_to_string(tmp.path().join("state/runs.jsonl")).unwrap();
    assert!(!reg.contains("r1-lama") && reg.contains("r2-menunggu"));
    run(&["clean", "r2-menunggu", "--yes"])
        .code(2)
        .stdout(contains("belum selesai"));
    assert!(waiting.exists());
    run(&["clean", "r3-baru", "--yes"]).success();
    assert!(!newer.exists() && newest.exists());
}

#[test]
fn stats_sums_usage_and_failures_per_agent() {
    let tmp = tempfile::TempDir::new().unwrap();
    let a = fake_run(tmp.path(), "r1-a", "done");
    let b = fake_run(tmp.path(), "r2-b", "done");
    std::fs::write(
        a.join("events.jsonl"),
        concat!(
            r#"{"kind":"result","agent":"claude","seconds":10,"usage":{"in":10000,"out":1000,"cost_usd":0.5,"cache_read":8000}}"#, "\n",
            r#"{"kind":"agent_fail","agent":"codex","why":"limit"}"#, "\n",
            "rusak\n",
        ),
    )
    .unwrap();
    std::fs::write(
        b.join("events.jsonl"),
        r#"{"kind":"result","agent":"claude","seconds":30,"usage":{"in":10000,"out":1000,"cost_usd":0.25,"cache_read":0}}"#,
    )
    .unwrap();
    let out = tim()
        .args(["stats", "--last", "1"])
        .env("TIM_AI_STATE", tmp.path().join("state"))
        .assert()
        .success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("Statistik 2 run"), "{text}");
    let claude = text.lines().find(|l| l.starts_with("claude")).unwrap();
    let cols: Vec<&str> = claude.split_whitespace().collect();
    assert_eq!(cols, ["claude", "2", "0", "20k", "2k", "40%", "0.75", "20s"], "{text}");
    assert!(text.contains("codex limit 1x"), "{text}");
    assert!(text.contains("- r2-b") && !text.contains("- r1-a"), "{text}");
}
