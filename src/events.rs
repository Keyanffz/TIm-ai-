use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
pub use serde_json::{Map, Value};

use crate::paths;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Registered {
    pub id: String,
    pub repo: String,
    pub run_dir: PathBuf,
    pub ts: String,
}

/// Daftar semua run lintas repo: `$TIM_AI_STATE/runs.jsonl` (bawaan `~/.local/state/tim-ai`).
#[must_use]
pub fn registry_path() -> PathBuf {
    let base = std::env::var("TIM_AI_STATE").unwrap_or_else(|_| "~/.local/state/tim-ai".into());
    paths::expand_tilde(&base).join("runs.jsonl")
}

/// Waktu lokal, mis. `2026-12-04T10:00:00+0700`.
#[must_use]
pub fn now() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%z").to_string()
}

/// Tulis JSON berindentasi 2 secara atomik (berkas `.tmp` lalu rename).
///
/// # Errors
/// Serialisasi atau penulisan gagal.
pub fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, text).with_context(|| format!("menulis {}", path.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("mengganti {}", path.display()))
}

/// `None` kalau berkas tidak ada atau JSON-nya rusak.
#[must_use]
pub fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn append_line(path: &Path, value: &Value) -> anyhow::Result<()> {
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    // Satu write per baris dengan O_APPEND supaya penulis paralel tidak memotong baris orang lain.
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .with_context(|| format!("menambah ke {}", path.display()))
}

/// Tambah satu kejadian ke `events.jsonl` folder run.
///
/// # Errors
/// Penulisan gagal.
pub fn emit(run_dir: &Path, kind: &str, data: Map<String, Value>) -> anyhow::Result<()> {
    let mut obj = Map::new();
    obj.insert("ts".into(), now().into());
    obj.insert("kind".into(), kind.into());
    obj.extend(data);
    append_line(&run_dir.join("events.jsonl"), &Value::Object(obj))
}

/// # Errors
/// Folder state tidak bisa dibuat atau ditulis.
pub fn register(run_id: &str, repo: &Path, run_dir: &Path) -> anyhow::Result<()> {
    register_in(&registry_path(), run_id, repo, run_dir)
}

/// # Errors
/// Folder state tidak bisa dibuat atau ditulis.
pub fn register_in(registry: &Path, run_id: &str, repo: &Path, run_dir: &Path) -> anyhow::Result<()> {
    if let Some(dir) = registry.parent() {
        fs::create_dir_all(dir)?;
    }
    let row = Registered {
        id: run_id.into(),
        repo: repo.to_string_lossy().into_owned(),
        run_dir: run_dir.to_path_buf(),
        ts: now(),
    };
    append_line(registry, &serde_json::to_value(row)?)
}

#[must_use]
pub fn registered() -> Vec<Registered> {
    registered_in(&registry_path())
}

/// Run terdaftar, terbaru dulu, satu per id; baris rusak dan folder yang sudah hilang dilewati.
#[must_use]
pub fn registered_in(registry: &Path) -> Vec<Registered> {
    let Ok(text) = fs::read_to_string(registry) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Registered>(line).ok())
        .filter(|r| r.run_dir.is_dir() && seen.insert(r.id.clone()))
        .collect()
}

/// Tulis ulang daftar run tanpa baris rusak dan run yang foldernya sudah tidak ada.
///
/// # Errors
/// Daftar tidak bisa ditulis.
pub fn compact_in(registry: &Path) -> anyhow::Result<()> {
    let Ok(text) = fs::read_to_string(registry) else {
        return Ok(());
    };
    let kept: String = text
        .lines()
        .filter(|l| serde_json::from_str::<Registered>(l).is_ok_and(|r| r.run_dir.is_dir()))
        .map(|l| format!("{l}\n"))
        .collect();
    let mut tmp = registry.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, kept)?;
    fs::rename(&tmp, registry).with_context(|| format!("mengganti {}", registry.display()))
}

/// Folder run `id`: `<cwd>/.tim-ai/runs/<id>` kalau ada, lalu daftar run terdaftar.
#[must_use]
pub fn find_run(id: &str, cwd: &Path) -> Option<PathBuf> {
    std::iter::once(cwd.join(".tim-ai").join("runs").join(id))
        .chain(registered().into_iter().filter(|r| r.id == id).map(|r| r.run_dir))
        .find(|d| d.join("state.json").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn write_json_matches_python_format() {
        let tmp = tempfile::TempDir::new().unwrap();
        let p = tmp.path().join("a.json");
        write_json(&p, &json!({"z": 1, "a": "ü", "l": []})).unwrap();
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "{\n  \"z\": 1,\n  \"a\": \"ü\",\n  \"l\": []\n}\n"
        );
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn read_json_missing_or_broken_is_none() {
        let tmp = tempfile::TempDir::new().unwrap();
        assert!(read_json(&tmp.path().join("tidak-ada.json")).is_none());
        fs::write(tmp.path().join("rusak.json"), "{").unwrap();
        assert!(read_json(&tmp.path().join("rusak.json")).is_none());
    }

    #[test]
    fn emit_appends_lines_in_order() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut data = Map::new();
        data.insert("file".into(), json!("plan.json"));
        emit(tmp.path(), "handoff", data).unwrap();
        emit(tmp.path(), "done", Map::new()).unwrap();
        let text = fs::read_to_string(tmp.path().join("events.jsonl")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("{\"ts\":"));
        let first: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(
            first.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["ts", "kind", "file"]
        );
        assert_eq!(first["kind"], "handoff");
    }

    #[test]
    fn registered_newest_first_dedup_and_skips() {
        let tmp = tempfile::TempDir::new().unwrap();
        let reg = tmp.path().join("state").join("runs.jsonl");
        let (a, b, gone) = (tmp.path().join("a"), tmp.path().join("b"), tmp.path().join("gone"));
        for d in [&a, &b, &gone] {
            fs::create_dir(d).unwrap();
        }
        register_in(&reg, "a", Path::new("/repo"), &a).unwrap();
        register_in(&reg, "b", Path::new("/repo"), &b).unwrap();
        register_in(&reg, "gone", Path::new("/repo"), &gone).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&reg)
            .unwrap()
            .write_all(b"rusak{\n")
            .unwrap();
        register_in(&reg, "a", Path::new("/repo"), &a).unwrap();
        fs::remove_dir(&gone).unwrap();
        let ids: Vec<String> = registered_in(&reg).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn now_has_offset() {
        let re = regex::Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{4}$").unwrap();
        assert!(re.is_match(&now()), "{}", now());
    }
}
