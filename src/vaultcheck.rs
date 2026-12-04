//! `tim-ai vault`: cek link, nama, frontmatter, `code_paths`, dan ukuran catatan di Second Brain.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::gitutil;

const TYPES: [&str; 12] = [
    "utama",
    "arsitektur",
    "fitur",
    "keputusan",
    "masalah",
    "production",
    "log",
    "umum",
    "stack",
    "inbox",
    "home",
    "guide",
];
const STATUSES: [&str; 3] = ["active", "done", "paused"];
static WIKILINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\]\|#]+)(?:#[^\]\|]*)?(?:\|[^\]]*)?\]\]").expect("regex tetap"));
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```.*?```|`[^`\n]*`").expect("regex tetap"));
static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("regex tetap"));
static FRONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\A---\n(.*?)\n---\n").expect("regex tetap"));
static CODE_PATHS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^code_paths:\n((?:[ \t]+- .*\n?)*)").expect("regex tetap"));

fn frontmatter(text: &str) -> Option<&str> {
    FRONT.captures(text).and_then(|c| c.get(1)).map(|m| m.as_str())
}

fn field(fm: &str, key: &str) -> Option<String> {
    let re = Regex::new(&format!(r"(?m)^{}:[ \t]*(.*)$", regex::escape(key))).ok()?;
    re.captures(fm).map(|c| c[1].trim().trim_matches('"').to_string())
}

fn code_paths(fm: &str) -> Vec<String> {
    let with_nl = format!("{fm}\n");
    CODE_PATHS
        .captures(&with_nl)
        .map(|c| {
            c[1].lines()
                .filter_map(|l| l.split_once("- ").map(|(_, p)| p.trim().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            markdown_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

fn md_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Galat dan peringatan struktur vault.
///
/// # Panics
/// Tidak pernah: nama proyek di-escape sebelum jadi regex.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn check(root: &Path) -> (Vec<String>, Vec<String>) {
    let mut err = Vec::new();
    let mut warn = Vec::new();
    let mut notes = Vec::new();
    markdown_files(root, &mut notes);
    notes.retain(|p| {
        let rel = p.strip_prefix(root).unwrap_or(p);
        !rel.components()
            .any(|c| c.as_os_str() == ".obsidian" || c.as_os_str() == "Templates")
    });
    notes.sort();
    let rel: HashMap<&PathBuf, String> = notes
        .iter()
        .map(|p| (p, p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()))
        .collect();
    let mut stems: BTreeMap<String, usize> = BTreeMap::new();
    for p in &notes {
        *stems.entry(stem(p)).or_default() += 1;
    }
    err.extend(
        stems
            .iter()
            .filter(|(_, n)| **n > 1)
            .map(|(s, _)| format!("nama berkas kembar: {s}")),
    );
    let mut targets = notes.clone();
    targets.extend(md_in(&root.join("Templates")));
    let mut known: HashSet<String> = targets
        .iter()
        .map(|p| {
            p.strip_prefix(root)
                .unwrap_or(p)
                .with_extension("")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    known.extend(
        targets
            .iter()
            .map(|p| stem(p))
            .filter(|s| stems.get(s).copied().unwrap_or(0) == 1),
    );
    let text: HashMap<&PathBuf, String> = notes
        .iter()
        .map(|p| (p, fs::read_to_string(p).unwrap_or_default()))
        .collect();

    for p in &notes {
        let r = &rel[p];
        let body = CODE.replace_all(&text[p], "");
        for m in WIKILINK.captures_iter(&body) {
            if !known.contains(m[1].trim()) {
                err.push(format!("{r}: link rusak {}", &m[0]));
            }
        }
        let Some(fm) = frontmatter(&text[p]) else {
            err.push(format!("{r}: tidak ada frontmatter"));
            continue;
        };
        for key in ["project", "type", "updated"] {
            if field(fm, key).is_none_or(|v| v.is_empty()) {
                err.push(format!("{r}: frontmatter kurang '{key}'"));
            }
        }
        if let Some(t) = field(fm, "type").filter(|t| !t.is_empty() && !TYPES.contains(&t.as_str())) {
            err.push(format!("{r}: type '{t}' tidak dikenal"));
        }
        if field(fm, "updated").is_some_and(|u| !u.is_empty() && !DATE.is_match(&u)) {
            err.push(format!("{r}: updated harus YYYY-MM-DD"));
        }
    }

    let home = text.get(&root.join("Home.md")).cloned().unwrap_or_default();
    let mut folders: Vec<PathBuf> = fs::read_dir(root.join("Projects"))
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    for folder in folders {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let main = folder.join(format!("{name}.md"));
        let Some(main_text) = text.get(&main) else {
            err.push(format!("Projects/{name}: catatan utama {name}.md tidak ada"));
            continue;
        };
        let rm = &rel[&main];
        let fm = frontmatter(main_text).unwrap_or_default();
        if field(fm, "name").as_deref() != Some(name.as_str()) {
            err.push(format!("{rm}: name harus '{name}'"));
        }
        let status = field(fm, "status");
        if !status.as_deref().is_some_and(|s| STATUSES.contains(&s)) {
            err.push(format!(
                "{rm}: status harus salah satu dari ['active', 'done', 'paused']"
            ));
        }
        let paths = code_paths(fm);
        if paths.is_empty() {
            err.push(format!("{rm}: code_paths kosong"));
        }
        for path in &paths {
            if gitutil::toplevel(Path::new(path)).as_deref() != Some(Path::new(path)) {
                err.push(format!("{rm}: code_paths bukan root git yang ada: {path}"));
            }
        }
        let status_text = status.unwrap_or_else(|| "None".into());
        match home.lines().find(|l| l.contains(&format!("[[Projects/{name}/{name}|"))) {
            None => err.push(format!("Home.md: proyek {name} tidak tercantum")),
            Some(row) if !row.contains(&format!("| {status_text} |")) => {
                err.push(format!(
                    "Home.md: status {name} beda dengan catatan utama ({status_text})"
                ));
            }
            Some(_) => {}
        }
        let main_lines = main_text.lines().count();
        if main_lines > 100 {
            warn.push(format!(
                "{rm}: catatan utama {main_lines} baris (sebaiknya di bawah 100)"
            ));
        }
        for p in md_in(&folder).into_iter().filter(|p| *p != main) {
            let Some(t) = text.get(&p) else { continue };
            let rp = &rel[&p];
            if !main_text.contains(&format!("[[Projects/{name}/{}", stem(&p))) {
                warn.push(format!("{rp}: tidak ada di tabel catatan utama"));
            }
            let n = t.lines().count();
            if n > 300 {
                warn.push(format!("{rp}: {n} baris, pertimbangkan dipecah"));
            }
            if field(frontmatter(t).unwrap_or_default(), "project").is_some_and(|v| v != name) {
                err.push(format!("{rp}: project tidak sama dengan folder"));
            }
        }
        let log_name =
            Regex::new(&format!(r"^{} - Log \d{{4}}-\d{{2}}$", regex::escape(&name))).expect("nama di-escape");
        for p in md_in(&folder.join("Log")) {
            let rp = &rel[&p];
            if !log_name.is_match(&stem(&p)) {
                err.push(format!("{rp}: nama log harus '{name} - Log YYYY-MM'"));
            }
            let t = &text[&p];
            if t.len() > 80_000 {
                warn.push(format!(
                    "{rp}: {} KB (jangan dibaca penuh; ringkas bulan lama kalau perlu)",
                    t.chars().count() / 1000
                ));
            }
        }
    }
    let inbox = notes
        .iter()
        .filter(|p| p.parent().and_then(Path::file_name).is_some_and(|n| n == "Inbox"))
        .count();
    if inbox > 10 {
        warn.push(format!("Inbox berisi {inbox} catatan, jalankan /brain-weekly"));
    }
    (err, warn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::git_repo;
    use std::fs;

    fn make(v: &Path, repo: &Path) -> PathBuf {
        fs::create_dir_all(v.join("Templates")).unwrap();
        fs::create_dir_all(v.join("Projects/Demo/Log")).unwrap();
        fs::write(v.join("Templates/Proyek.md"), "---\nproject: x\n---\n").unwrap();
        fs::write(v.join("Home.md"), "---\nproject: umum\ntype: home\nupdated: 2026-11-30\n---\n\n| [[Projects/Demo/Demo|Demo]] | active | uji |\nLihat [[Templates/Proyek|Proyek]].\n").unwrap();
        let main = v.join("Projects/Demo/Demo.md");
        fs::write(&main, format!("---\nname: Demo\nstatus: active\ncode_paths:\n  - {}\nstack:\n  - Python\ncreated: 2026-11-30\nproject: Demo\ntype: utama\nupdated: 2026-11-30\n---\n\n## Kalau butuh X, baca Y\n\n| a | [[Projects/Demo/Demo - Fitur|Fitur]] |\n| b | [[Projects/Demo/Log/Demo - Log 2026-11|Log]] |\n", repo.display())).unwrap();
        fs::write(
            v.join("Projects/Demo/Demo - Fitur.md"),
            "---\nproject: Demo\ntype: fitur\nupdated: 2026-11-30\n---\n\n# Fitur\n",
        )
        .unwrap();
        fs::write(
            v.join("Projects/Demo/Log/Demo - Log 2026-11.md"),
            "---\nproject: Demo\ntype: log\nupdated: 2026-11-30\n---\n\n- 2026-11-30: a\n",
        )
        .unwrap();
        main
    }

    #[test]
    fn valid_vault_has_no_errors() {
        let (tmp, repo) = git_repo();
        let v = tmp.path().join("vault");
        make(&v, &repo.canonicalize().unwrap());
        let (err, warn) = check(&v);
        assert!(err.is_empty() && warn.is_empty(), "{err:?} {warn:?}");
    }

    #[test]
    fn detects_defects() {
        let (tmp, repo) = git_repo();
        let v = tmp.path().join("vault");
        let main = make(&v, &repo.canonicalize().unwrap());
        fs::write(
            v.join("Projects/Demo/Demo - Fitur.md"),
            "---\nproject: Demo\ntype: aneh\nupdated: kemarin\n---\n\n[[tidak ada]] `[[dalam kode]]`\n",
        )
        .unwrap();
        fs::write(
            v.join("Projects/Demo/Demo - Masalah.md"),
            "---\nproject: Demo\ntype: masalah\nupdated: 2026-11-30\n---\n",
        )
        .unwrap();
        let text = fs::read_to_string(&main)
            .unwrap()
            .replace(&repo.canonicalize().unwrap().display().to_string(), "/tidak/ada/repo")
            .replace("status: active", "status: aktif");
        fs::write(&main, text).unwrap();
        let home = fs::read_to_string(v.join("Home.md"))
            .unwrap()
            .replace("active", "paused");
        fs::write(v.join("Home.md"), home).unwrap();
        let (err, warn) = check(&v);
        let joined = err.join("\n");
        for needle in [
            "type 'aneh'",
            "updated harus",
            "link rusak [[tidak ada]]",
            "status harus",
            "bukan root git",
            "status Demo beda",
        ] {
            assert!(joined.contains(needle), "{needle}\n{joined}");
        }
        assert!(!joined.contains("dalam kode"));
        assert!(
            warn.iter().any(|w| w.contains("Demo - Masalah.md: tidak ada di tabel")),
            "{warn:?}"
        );
    }

    #[test]
    fn missing_main_note_and_bad_log_name() {
        let (tmp, repo) = git_repo();
        let v = tmp.path().join("vault");
        make(&v, &repo.canonicalize().unwrap());
        fs::create_dir_all(v.join("Projects/Kosong")).unwrap();
        fs::write(
            v.join("Projects/Demo/Log/salah.md"),
            "---\nproject: Demo\ntype: log\nupdated: 2026-11-30\n---\n",
        )
        .unwrap();
        let (err, _) = check(&v);
        assert!(err.iter().any(|e| e.contains("Kosong.md tidak ada")), "{err:?}");
        assert!(err.iter().any(|e| e.contains("nama log harus")));
    }
}
