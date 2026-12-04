//! Katalog skill lokal yang bisa dipilih PM per tugas.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::paths;

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_:-]{0,79}$").expect("regex tetap"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^---[ \t]*$").expect("regex tetap"));
pub const MAX_PER_TASK: usize = 4;
pub const BODY_LIMIT: usize = 60_000;
const TRUNCATED: &str = "\n[bagian akhir dipotong]";

/// Isi SKILL.md sampai `limit` byte; kosong kalau path bukan berkas biasa yang sudah kanonik.
#[must_use]
pub fn read(path: &Path, limit: usize) -> String {
    if path.canonicalize().ok().as_deref() != Some(path) || !path.is_file() {
        return String::new();
    }
    let mut buf = Vec::new();
    let Ok(file) = File::open(path) else {
        return String::new();
    };
    if file.take(limit as u64 + 1).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let more = buf.len() > limit;
    buf.truncate(limit);
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if more {
        text.push_str(TRUNCATED);
    }
    text
}

/// Frontmatter di awal berkas (maksimal sekitar 6000 karakter) dan apakah berkas berisi sesuatu.
fn header(path: &Path) -> (String, bool) {
    let mut buf = Vec::new();
    let Ok(file) = File::open(path) else {
        return (String::new(), false);
    };
    if file.take(6000).read_to_end(&mut buf).is_err() {
        return (String::new(), false);
    }
    let text = String::from_utf8_lossy(&buf);
    if !text.starts_with("---\n") {
        return (String::new(), !text.is_empty());
    }
    let mut out = String::from("---\n");
    for line in text[4..].split_inclusive('\n') {
        out.push_str(line);
        if line.trim_end() == "---" {
            break;
        }
    }
    (out, true)
}

/// Nama dan deskripsi dari frontmatter; `fallback` kalau nama tidak ada.
#[must_use]
pub fn identity(text: &str, fallback: &str) -> (String, String) {
    let meta = if let Some(rest) = text.strip_prefix("---\n") {
        FENCE.split(rest).next().unwrap_or_default()
    } else {
        ""
    };
    let field = |name: &str| -> String {
        let Ok(re) = Regex::new(&format!(r"(?m)^{name}:[ \t]*(.*)$")) else {
            return String::new();
        };
        let Some(m) = re.captures(meta) else {
            return String::new();
        };
        let mut value = m[1].trim().to_string();
        if value.starts_with('>') || value.starts_with('|') {
            let end = m.get(0).map_or(meta.len(), |x| x.end());
            let rest = meta.get(end + 1..).unwrap_or_default();
            value = rest
                .lines()
                .take_while(|l| l.is_empty() || l.starts_with(char::is_whitespace))
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(" ");
        }
        value
            .trim_matches(|c| c == '"' || c == '\'')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let name = field("name");
    (
        if name.is_empty() { fallback.to_string() } else { name },
        field("description"),
    )
}

fn globbed(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let full = format!("{}/{pattern}", glob::Pattern::escape(&root.to_string_lossy()));
    let mut v: Vec<PathBuf> = glob::glob(&full)
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Semua skill yang dikenal: dari config, folder skill repo, folder skill pengguna, dan cache plugin Codex.
#[must_use]
pub fn inventory(cfg: &Config, repos: &[PathBuf]) -> Map<String, Value> {
    let home = paths::expand_tilde("~");
    let mut items: BTreeMap<String, Value> = BTreeMap::new();
    let mut add = |key: &str, path: &Path, source: &str| {
        if items.contains_key(key) || !NAME.is_match(key) {
            return;
        }
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if path.file_name().is_none_or(|n| n != "SKILL.md") {
            return;
        }
        let (meta, available) = if path.is_file() {
            header(&path)
        } else {
            (String::new(), false)
        };
        let (title, description) = identity(&meta, key);
        items.insert(
            key.to_string(),
            json!({"id": key, "name": title.chars().take(100).collect::<String>(),
                   "description": description.chars().take(300).collect::<String>(),
                   "path": path.to_string_lossy(), "source": source, "available": available}),
        );
    };
    for (key, path) in &cfg.skills {
        add(key, &paths::expand_tilde(path), "config.toml");
    }
    let mut roots: Vec<(PathBuf, &str)> = repos
        .iter()
        .flat_map(|r| [".agents", ".codex", ".claude"].map(|t| (r.join(t).join("skills"), "Proyek")))
        .collect();
    roots.extend(
        [(".agents", "Agents"), (".codex", "Codex"), (".claude", "Claude")]
            .map(|(t, l)| (home.join(t).join("skills"), l)),
    );
    for (root, label) in &roots {
        for pattern in ["*/SKILL.md", ".system/*/SKILL.md", "synced/*/*/SKILL.md"] {
            for file in globbed(root, pattern) {
                let key = file
                    .parent()
                    .and_then(Path::file_name)
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                add(&key, &file, label);
            }
        }
    }
    let mut cached = globbed(&home.join(".codex/plugins/cache"), "*/*/*/skills/*/SKILL.md");
    cached.reverse();
    for file in cached {
        let key = file
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        add(&key, &file, "Plugin Codex");
    }
    items.into_iter().collect()
}

/// Daftar singkat skill yang tersedia untuk prompt PM.
#[must_use]
pub fn brief(catalog: &Map<String, Value>) -> String {
    let lines: Vec<String> = catalog
        .iter()
        .filter(|(_, i)| i["available"] == true)
        .map(|(k, i)| {
            let d: String = i["description"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(160)
                .collect();
            format!(
                "- {k}: {}",
                if d.is_empty() {
                    i["name"].as_str().unwrap_or_default().to_string()
                } else {
                    d
                }
            )
        })
        .collect();
    if lines.is_empty() {
        "(tidak ada skill yang tersedia)".into()
    } else {
        lines.join("\n")
    }
}

/// Masalah pada pilihan skill PM untuk satu tugas.
#[must_use]
pub fn problems(items: &[Value], catalog: &Map<String, Value>) -> Vec<String> {
    let keys: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap_or_default()).collect();
    let unavailable: std::collections::BTreeSet<&str> = keys
        .iter()
        .copied()
        .filter(|k| catalog.get(*k).is_none_or(|c| c["available"] != true))
        .collect();
    let mut errors = Vec::new();
    if !unavailable.is_empty() {
        errors.push(format!(
            "Skill tidak tersedia: {}",
            unavailable.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    let distinct: std::collections::HashSet<&&str> = keys.iter().collect();
    if distinct.len() != keys.len() || keys.len() > MAX_PER_TASK {
        errors.push(format!("Pilih maksimal {MAX_PER_TASK} skill berbeda per tugas."));
    }
    if items.iter().any(|i| {
        let r = i["reason"].as_str().unwrap_or_default();
        r.trim().is_empty() || r.chars().count() > 300
    }) {
        errors.push("Setiap pilihan skill perlu alasan, maksimal 300 karakter.".into());
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn identity_reads_folded_description() {
        let text = "---\nname: \"antislop-ui\"\ndescription: >\n  Aturan UI\n  untuk tampilan.\nlain: x\n---\nisi";
        assert_eq!(
            identity(text, "cadangan"),
            ("antislop-ui".to_string(), "Aturan UI untuk tampilan.".to_string())
        );
        assert_eq!(identity("tanpa frontmatter", "cadangan").0, "cadangan");
    }

    #[test]
    fn inventory_reads_config_and_repo_skills() {
        let tmp = tempfile::TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        let dir = repo.join(".claude/skills/uji-skill");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: Uji\ndescription: Skill uji\n---\nbadan",
        )
        .unwrap();
        let cfg_skill = tmp.path().join("lain/SKILL.md");
        fs::create_dir_all(cfg_skill.parent().unwrap()).unwrap();
        fs::write(&cfg_skill, "---\nname: Lain\n---\n").unwrap();
        let mut cfg = crate::testutil::config_in(tmp.path(), "");
        cfg.skills
            .insert("dari-config".into(), cfg_skill.to_string_lossy().into_owned());
        let cat = inventory(&cfg, &[repo]);
        assert_eq!(cat["uji-skill"]["description"], "Skill uji");
        assert_eq!(cat["uji-skill"]["source"], "Proyek");
        assert_eq!(cat["dari-config"]["source"], "config.toml");
        assert_eq!(cat["dari-config"]["available"], true);
        assert!(brief(&cat).contains("- uji-skill: Skill uji"));
        assert!(read(&dir.join("SKILL.md"), 5).ends_with("[bagian akhir dipotong]"));
    }

    #[test]
    fn problems_limit_and_reason() {
        let cat = json!({"a": {"available": true}, "b": {"available": false}});
        let items = vec![json!({"id": "a", "reason": "perlu"}), json!({"id": "b", "reason": ""})];
        let p = problems(&items, cat.as_object().unwrap());
        assert!(p.iter().any(|e| e == "Skill tidak tersedia: b"));
        assert!(p.iter().any(|e| e.contains("alasan")));
        let many: Vec<Value> = (0..5).map(|_| json!({"id": "a", "reason": "x"})).collect();
        assert!(
            problems(&many, cat.as_object().unwrap())
                .iter()
                .any(|e| e.contains("maksimal 4"))
        );
    }
}
