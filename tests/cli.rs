#![allow(clippy::unwrap_used, clippy::missing_panics_doc, clippy::must_use_candidate)]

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
