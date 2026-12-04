use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Berkas folder run yang ditulis orkestrator sendiri, jadi tidak ikut sidik jari.
/// Berkas `*.tmp` (penulisan atomik yang sedang berlangsung) juga dilewati.
const RUN_SKIP: [&str; 2] = ["state.json", "events.jsonl"];

/// `git -C <repo> <args>`; kode keluar di luar `ok` jadi galat.
///
/// # Errors
/// git tidak bisa dijalankan atau keluar dengan kode di luar `ok`.
pub fn git(repo: &Path, args: &[&str], ok: &[i32]) -> anyhow::Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("menjalankan git")?;
    if !out.status.code().is_some_and(|c| ok.contains(&c)) {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[must_use]
pub fn toplevel(path: &Path) -> Option<PathBuf> {
    git(path, &["rev-parse", "--show-toplevel"], &[0])
        .ok()
        .map(|s| PathBuf::from(s.trim()))
}

/// # Errors
/// git gagal.
pub fn is_clean(repo: &Path) -> anyhow::Result<bool> {
    Ok(git(repo, &["status", "--porcelain"], &[0])?.trim().is_empty())
}

/// Folder `.git` repo ini dan, untuk worktree, folder git bersamanya.
///
/// # Errors
/// git gagal.
pub fn metadata_dirs(repo: &Path) -> anyhow::Result<BTreeSet<PathBuf>> {
    let out = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"],
        &[0],
    )?;
    Ok(out
        .lines()
        .map(|l| fs::canonicalize(l).unwrap_or_else(|_| PathBuf::from(l)))
        .collect())
}

/// Tambah `.tim-ai/` ke `info/exclude` sekali saja.
///
/// # Errors
/// git gagal atau berkas exclude tidak bisa ditulis.
pub fn ensure_excluded(repo: &Path) -> anyhow::Result<()> {
    let path = PathBuf::from(
        git(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-path", "info/exclude"],
            &[0],
        )?
        .trim(),
    );
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = fs::read_to_string(&path).unwrap_or_default();
    if !text.lines().any(|l| l == ".tim-ai/") {
        let sep = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        fs::write(&path, format!("{text}{sep}.tim-ai/\n")).with_context(|| format!("menulis {}", path.display()))?;
    }
    Ok(())
}

/// `HEAD`, atau pohon kosong untuk repo tanpa commit.
#[must_use]
pub fn base(repo: &Path) -> &'static str {
    if git(repo, &["rev-parse", "--verify", "-q", "HEAD"], &[0]).is_ok() {
        "HEAD"
    } else {
        EMPTY_TREE
    }
}

/// # Errors
/// git gagal.
pub fn untracked(repo: &Path) -> anyhow::Result<Vec<String>> {
    let out = git(repo, &["ls-files", "-o", "--exclude-standard", "-z"], &[0])?;
    Ok(out.split('\0').filter(|f| !f.is_empty()).map(str::to_string).collect())
}

/// Diff semua perubahan, termasuk berkas baru yang belum di-track.
///
/// # Errors
/// git gagal.
pub fn diff_all(repo: &Path) -> anyhow::Result<String> {
    let mut out = git(repo, &["diff", base(repo), "--no-color"], &[0])?;
    for f in untracked(repo)? {
        out += &git(
            repo,
            &["diff", "--no-index", "--no-color", "--", "/dev/null", &f],
            &[0, 1],
        )?;
    }
    Ok(out)
}

fn hex(digest: &[u8]) -> String {
    digest.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Sidik jari artefak di akar folder run. `.tim-ai/` di-exclude git, jadi `fingerprint` tidak melihatnya.
///
/// # Errors
/// Folder atau berkas tidak terbaca.
pub fn run_hash(run_dir: &Path) -> anyhow::Result<String> {
    let mut files: Vec<PathBuf> = fs::read_dir(run_dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    files.sort();
    let mut h = Sha256::new();
    for f in files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if f.is_file()
            && !RUN_SKIP.contains(&name.as_str())
            && name.rsplit_once('.').is_none_or(|(_, ext)| ext != "tmp")
        {
            h.update(name.as_bytes());
            h.update(fs::read(&f)?);
        }
    }
    Ok(hex(&h.finalize()))
}

/// # Errors
/// git gagal.
pub fn revision(repo: &Path) -> anyhow::Result<String> {
    Ok(git(repo, &["rev-parse", "--verify", "HEAD"], &[0, 128])?
        + &git(repo, &["symbolic-ref", "-q", "HEAD"], &[0, 1])?)
}

/// Sidik jari keadaan repo: HEAD, status, diff, dan isi berkas untracked.
///
/// # Errors
/// git gagal atau berkas untracked tidak terbaca.
pub fn fingerprint(repo: &Path) -> anyhow::Result<String> {
    let mut h = Sha256::new();
    h.update(revision(repo)?.as_bytes());
    h.update(git(repo, &["status", "--porcelain"], &[0])?.as_bytes());
    h.update(git(repo, &["diff", base(repo), "--no-color"], &[0])?.as_bytes());
    for f in untracked(repo)? {
        h.update(f.as_bytes());
        let p = repo.join(&f);
        if p.is_symlink() {
            h.update(fs::read_link(&p)?.as_os_str().as_bytes());
        } else {
            h.update(fs::read(&p)?);
        }
    }
    Ok(hex(&h.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{git as tgit, git_repo};
    use std::fs;

    #[test]
    fn diff_includes_untracked_and_fingerprint_changes() {
        let (_t, repo) = git_repo();
        let before = fingerprint(&repo).unwrap();
        fs::write(repo.join("new.txt"), "halo\n").unwrap();
        fs::write(repo.join("a.txt"), "a2\n").unwrap();
        let d = diff_all(&repo).unwrap();
        assert!(d.contains("+halo") && d.contains("+a2"), "{d}");
        assert_ne!(before, fingerprint(&repo).unwrap());
        assert!(!is_clean(&repo).unwrap());
        assert_eq!(untracked(&repo).unwrap(), ["new.txt"]);
    }

    #[test]
    fn exclude_is_idempotent() {
        let (_t, repo) = git_repo();
        ensure_excluded(&repo).unwrap();
        ensure_excluded(&repo).unwrap();
        let text = fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert_eq!(text.lines().filter(|l| *l == ".tim-ai/").count(), 1);
    }

    #[test]
    fn repo_without_commits() {
        let tmp = tempfile::TempDir::new().unwrap();
        tgit(tmp.path(), &["init", "-q"]);
        fs::write(tmp.path().join("b.txt"), "isi\n").unwrap();
        assert_eq!(base(tmp.path()), EMPTY_TREE);
        assert!(diff_all(tmp.path()).unwrap().contains("+isi"));
        fingerprint(tmp.path()).unwrap();
    }

    #[test]
    fn run_hash_ignores_state_and_events() {
        let tmp = tempfile::TempDir::new().unwrap();
        let d = tmp.path();
        fs::write(d.join("plan.json"), "{}").unwrap();
        fs::write(d.join("state.json"), "1").unwrap();
        let h = run_hash(d).unwrap();
        fs::write(d.join("state.json"), "2").unwrap();
        fs::write(d.join("events.jsonl"), "x").unwrap();
        assert_eq!(h, run_hash(d).unwrap());
        fs::write(d.join("plan.json"), "{\"a\":1}").unwrap();
        assert_ne!(h, run_hash(d).unwrap());
    }

    #[test]
    fn run_hash_ignores_tmp_files_from_concurrent_saves() {
        let tmp = tempfile::TempDir::new().unwrap();
        fs::write(tmp.path().join("plan.json"), "{}").unwrap();
        let h = run_hash(tmp.path()).unwrap();
        fs::write(tmp.path().join("state.json.tmp"), "sedang disimpan").unwrap();
        assert_eq!(h, run_hash(tmp.path()).unwrap());
    }

    #[test]
    fn toplevel_outside_git_is_none() {
        let tmp = tempfile::TempDir::new().unwrap();
        assert_eq!(toplevel(tmp.path()), None);
        let (_t, repo) = git_repo();
        fs::create_dir(repo.join("sub")).unwrap();
        assert_eq!(toplevel(&repo.join("sub")), Some(repo.canonicalize().unwrap()));
        assert!(
            metadata_dirs(&repo)
                .unwrap()
                .contains(&repo.join(".git").canonicalize().unwrap())
        );
    }
}
