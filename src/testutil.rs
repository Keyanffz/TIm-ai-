#![allow(clippy::missing_panics_doc, clippy::must_use_candidate)]

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// Jalankan git dengan identitas uji.
pub fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?} gagal");
}

/// Repo uji di folder berspasi dengan `a.txt` = "a\n" yang sudah di-commit.
pub fn git_repo() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo dengan spasi");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "awal"]);
    (tmp, repo)
}

/// Config uji: agen menunjuk `tests/fake_agent.py`, vault di `dir/vault`. `extra` ditambahkan di akhir.
pub fn config_in(dir: &Path, extra: &str) -> crate::config::Config {
    let fake = crate::paths::home().join("tests/fake_agent.py");
    let fake = fake.to_str().unwrap();
    let vault = dir.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let text = format!(
        r#"vault = {vault:?}
max_rounds = 2
verify_timeout = 30
[roles.implementer]
agent = "claude"
fallback = []
timeout = 20
[roles.pm]
kind = "product"
agent = "codex"
fallback = ["claude", "manual"]
timeout = 20
[roles.tech_lead]
kind = "tech_lead"
agent = "codex"
fallback = ["agy", "claude", "manual"]
timeout = 20
{extra}
[agents]
claude = ["python3", "{fake}", "claude"]
codex = ["python3", "{fake}", "codex"]
agy = ["python3", "{fake}", "agy"]
[env]
remove = ["ANTHROPIC_API_KEY", "GEMINI_API_KEY"]
remove_prefixes = ["CLAUDE_CODE_"]
"#,
        vault = vault.to_str().unwrap()
    );
    let p = dir.join("config.toml");
    std::fs::write(&p, text).unwrap();
    crate::config::load(&p).unwrap()
}

/// Vault uji berisi proyek Demo yang `code_paths`-nya `repo`.
pub fn demo_vault(dir: &Path, repo: &Path) -> PathBuf {
    let vault = dir.join("vault");
    std::fs::create_dir_all(vault.join("Projects/Demo")).unwrap();
    std::fs::write(
        vault.join("Projects/Demo/Demo.md"),
        format!(
            "---\nname: Demo\ncode_paths:\n  - {}\n---\n\n## Tujuan\nUji.\n",
            repo.display()
        ),
    )
    .unwrap();
    vault
}

pub fn stack_note(vault: &Path, name: &str, block: &str) {
    let dir = vault.join("_Umum/Stack");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{name}.md")),
        format!("---\nproject: umum\ntype: stack\nupdated: 2026-12-01\n---\n# {name}\n\n```tim-ai\n{block}```\n"),
    )
    .unwrap();
}
