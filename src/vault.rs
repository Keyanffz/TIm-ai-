use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Context;
use regex::Regex;

use crate::audit;

const CONTEXT_CAP: usize = 14_000;
static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^- \d{4}-\d{2}-\d{2}").expect("regex tetap"));
static UPDATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^updated:.*$").expect("regex tetap"));

fn today() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string()
}

/// Catatan utama proyek yang `code_paths`-nya memuat `repo`.
#[must_use]
pub fn find_project(vault: &Path, repo: &Path) -> Option<PathBuf> {
    let wanted = [format!("  - {}", repo.display()), format!("- {}", repo.display())];
    let pattern = format!("{}/Projects/*/*.md", glob::Pattern::escape(&vault.to_string_lossy()));
    let mut notes: Vec<PathBuf> = glob::glob(&pattern).ok()?.filter_map(Result::ok).collect();
    notes.sort();
    notes.into_iter().find(|note| {
        let parent = note.parent().and_then(Path::file_name);
        note.file_stem() == parent
            && fs::read_to_string(note).is_ok_and(|t| t.lines().any(|l| wanted.iter().any(|w| w == l)))
    })
}

fn cap(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_string()
    } else {
        format!("{}\n[dipotong]\n", text.chars().take(n).collect::<String>())
    }
}

/// Isi satu bagian `# <title>` di AGENT-GUIDE.md sampai heading `# ` berikutnya; kosong kalau tidak ada.
#[must_use]
pub fn guide_section(vault: &Path, title: &str) -> String {
    let Ok(text) = fs::read_to_string(vault.join("AGENT-GUIDE.md")) else {
        return String::new();
    };
    let heading = format!("# {title}");
    let mut lines = text.lines();
    if !lines.by_ref().any(|l| l == heading) {
        return String::new();
    }
    lines
        .take_while(|l| !l.starts_with("# "))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[must_use]
pub fn log_path(main: &Path, month: Option<&str>) -> PathBuf {
    let month = month.map_or_else(
        || jiff::ZonedDateTime::now().strftime("%Y-%m").to_string(),
        str::to_string,
    );
    let stem = main.file_stem().unwrap_or_default().to_string_lossy();
    main.parent()
        .unwrap_or(Path::new("."))
        .join("Log")
        .join(format!("{stem} - Log {month}.md"))
}

/// Teks dipecah tepat sebelum tiap entri `- YYYY-MM-DD`.
fn split_entries(text: &str) -> Vec<String> {
    let mut cuts: Vec<usize> = ENTRY.find_iter(text).map(|m| m.start()).collect();
    cuts.insert(0, 0);
    cuts.push(text.len());
    cuts.dedup();
    let mut parts: Vec<String> = cuts.windows(2).map(|w| text[w[0]..w[1]].to_string()).collect();
    if ENTRY.find(text).is_some_and(|m| m.start() == 0) {
        parts.insert(0, String::new());
    }
    if parts.is_empty() {
        parts.push(String::new());
    }
    parts
}

fn last_entries(path: &Path, n: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let parts: Vec<String> = split_entries(&text)
        .into_iter()
        .filter(|p| p.starts_with("- 20"))
        .collect();
    parts[parts.len().saturating_sub(n)..].concat()
}

/// Konteks untuk agen: catatan utama, aturan, pintu masuk, skill, catatan terkait, stack, dan log terbaru.
#[must_use]
pub fn build_context(vault: &Path, repo: &Path, feature: &str) -> (String, Option<PathBuf>) {
    let Some(main) = find_project(vault, repo) else {
        return (
            format!(
                "# Konteks\n\nFitur: {feature}\n\nRepo {} belum terdaftar di Second Brain (jalankan /brain-init).\n",
                repo.display()
            ),
            None,
        );
    };
    let read = |p: &Path| fs::read_to_string(p).unwrap_or_default();
    let name = main.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut parts = vec![format!(
        "# Konteks\n\nFitur: {feature}\n\n## Catatan utama ({name})\n\n{}",
        cap(&read(&main), CONTEXT_CAP)
    )];
    let aturan = vault.join("_Umum/Aturan Umum.md");
    if aturan.exists() {
        parts.push(format!("## Aturan Umum\n\n{}", cap(&read(&aturan), 4000)));
    }
    let door = guide_section(vault, "Pintu masuk");
    if !door.is_empty() {
        parts.push(format!("## Pintu masuk (dari AGENT-GUIDE)\n\n{}", cap(&door, 4000)));
    }
    let skills = vault.join("_Umum/Skills.md");
    if skills.exists() {
        parts.push(format!("## Skills\n\n{}", cap(&read(&skills), 4000)));
    }
    let stem = main.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = main.parent().unwrap_or(Path::new("."));
    let related = ["Keputusan", "Arsitektur", "Masalah"].map(|s| dir.join(format!("{stem} - {s}.md")));
    for note in related.iter().filter(|p| p.exists()).take(2) {
        let n = note.file_name().unwrap_or_default().to_string_lossy();
        parts.push(format!("## Catatan terkait ({n})\n\n{}", cap(&read(note), 6000)));
    }
    for stack in audit::stacks(vault, repo) {
        parts.push(format!("## Stack: {}\n\n{}", stack.name, cap(&stack.text, 3000)));
    }
    let tail = last_entries(&log_path(&main, None), 3);
    if !tail.is_empty() {
        let count = tail.chars().count();
        let tail = if count <= 6000 {
            tail
        } else {
            format!(
                "[bagian awal dipotong]\n{}",
                tail.chars().skip(count - 6000).collect::<String>()
            )
        };
        parts.push(format!("## Log terbaru\n\n{tail}"));
    }
    (parts.join("\n\n") + "\n", Some(main))
}

/// Satu baris log yang aman: kredensial disembunyikan, spasi dirapikan, maksimal 600 karakter.
#[must_use]
pub fn journal_line(text: &str) -> String {
    if audit::SECRETS.iter().any(|(_, rx)| rx.is_match(text)) {
        return "[detail disembunyikan karena menyerupai kredensial]".into();
    }
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(600)
        .collect()
}

/// Tambahkan entri ke log bulan berjalan; digabung ke entri hari ini kalau sudah ada.
///
/// # Errors
/// Folder log tidak bisa dibuat, dikunci, atau ditulis.
///
/// # Panics
/// Tidak pernah: daftar bagian log selalu berisi minimal satu.
pub fn write_log(main: &Path, headline: &str, bullets: &[String], unique: bool) -> anyhow::Result<PathBuf> {
    let today = today();
    let path = log_path(main, Some(&today[..7]));
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    // Kunci folder supaya dua penulis (hook dan tim-ai) tidak saling menimpa.
    let lock = File::open(dir).with_context(|| format!("membuka {}", dir.display()))?;
    lock.lock()?;
    let (text, mode) = if path.exists() {
        (
            fs::read_to_string(&path)?,
            fs::metadata(&path)?.permissions().mode() & 0o7777,
        )
    } else {
        let stem = main.file_stem().unwrap_or_default().to_string_lossy();
        (
            format!(
                "---\nproject: {stem}\ntype: log\nupdated: {today}\n---\n\n# {stem} - Log {}\n\n",
                &today[..7]
            ),
            0o600,
        )
    };
    let dup = text.lines().any(|l| {
        l == format!("  - {headline}")
            || (ENTRY.is_match(l) && l.starts_with("- ") && l.ends_with(&format!(": {headline}")))
    });
    if unique && dup {
        return Ok(path);
    }
    let text = UPDATED
        .replace(&text, format!("updated: {today}").as_str())
        .into_owned();
    let mut parts = split_entries(&text);
    let head = format!("- {today}:");
    if let Some(i) = parts.iter().position(|p| p.starts_with(&head)) {
        let mut p = parts[i].trim_end_matches('\n').to_string();
        p.push_str("\n  - ");
        p.push_str(headline);
        p.push('\n');
        p.extend(bullets.iter().map(|b| format!("    - {b}\n")));
        parts[i] = p;
    } else {
        let last = parts.last_mut().expect("selalu ada satu bagian");
        let sep = if last.starts_with("- ") { "\n" } else { "\n\n" };
        *last = format!("{}{sep}", last.trim_end_matches('\n'));
        let mut entry = format!("- {today}: {headline}\n");
        entry.extend(bullets.iter().map(|b| format!("  - {b}\n")));
        parts.push(entry);
    }
    let staged = tempfile::NamedTempFile::new_in(dir)?;
    fs::write(staged.path(), parts.concat())?;
    fs::set_permissions(staged.path(), fs::Permissions::from_mode(mode))?;
    staged.persist(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{demo_vault, git_repo};
    use std::fs;

    #[test]
    fn find_project_and_context() {
        let (tmp, repo) = git_repo();
        let vault = demo_vault(tmp.path(), &repo);
        assert_eq!(find_project(&vault, &repo).unwrap().file_name().unwrap(), "Demo.md");
        let (ctx, main) = build_context(&vault, &repo, "fitur x");
        assert!(ctx.contains("Uji.") && main.is_some());
        assert!(find_project(&vault, Path::new("/tidak/ada")).is_none());
        assert!(
            build_context(&vault, Path::new("/tidak/ada"), "f")
                .0
                .contains("belum terdaftar")
        );
    }

    #[test]
    fn context_has_front_door_skills_and_newest_log() {
        let (tmp, repo) = git_repo();
        let vault = demo_vault(tmp.path(), &repo);
        fs::write(
            vault.join("AGENT-GUIDE.md"),
            "# Pintu masuk\n\n| form | `security-audit` |\n\n# Membaca\n\nbukan ini\n",
        )
        .unwrap();
        fs::create_dir_all(vault.join("_Umum")).unwrap();
        fs::write(vault.join("_Umum/Skills.md"), "# Skills\n- `/start`: muat konteks\n").unwrap();
        let main = find_project(&vault, &repo).unwrap();
        let log = log_path(&main, None);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(
            &log,
            format!(
                "- 2026-12-01: lama\n  - {}\n- 2026-12-02: paling baru\n  - catatan akhir\n",
                "x".repeat(9000)
            ),
        )
        .unwrap();
        let (ctx, _) = build_context(&vault, &repo, "fitur x");
        assert!(ctx.contains("`security-audit`") && !ctx.contains("bukan ini"));
        assert!(ctx.contains("muat konteks") && ctx.contains("catatan akhir"));
        assert_eq!(guide_section(&vault, "Tidak ada"), "");
    }

    #[test]
    fn write_log_merges_into_todays_entry() {
        let (tmp, repo) = git_repo();
        let vault = demo_vault(tmp.path(), &repo);
        let main = find_project(&vault, &repo).unwrap();
        let p = write_log(&main, "tim-ai: a", &["satu".into()], false).unwrap();
        let today = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
        assert!(
            fs::read_to_string(&p)
                .unwrap()
                .contains(&format!("- {today}: tim-ai: a\n  - satu"))
        );
        write_log(&main, "tim-ai: b", &["dua".into()], false).unwrap();
        write_log(&main, "tim-ai: b", &["dua".into()], true).unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert_eq!(text.matches(&format!("- {today}:")).count(), 1);
        assert_eq!(text.matches("tim-ai: b").count(), 1);
        assert!(text.contains("  - tim-ai: b\n    - dua") && text.contains(&format!("updated: {today}")));
    }

    #[test]
    fn journal_line_hides_credentials() {
        assert_eq!(
            journal_line("pakai token ghp_abcdefghijklmnopqrstuvwxyz"),
            "[detail disembunyikan karena menyerupai kredensial]"
        );
        assert_eq!(journal_line("  rapi\n  sekali "), "rapi sekali");
    }
}
