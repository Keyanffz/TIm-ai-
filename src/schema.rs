use std::path::PathBuf;

use anyhow::{Context, anyhow};
pub use serde_json::Value;

use crate::paths;

#[must_use]
pub fn path_of(name: &str) -> PathBuf {
    paths::home().join("schemas").join(format!("{name}.json"))
}

/// # Errors
/// Berkas skema tidak ada atau bukan JSON.
pub fn load(name: &str) -> anyhow::Result<Value> {
    let p = path_of(name);
    let text = std::fs::read_to_string(&p).with_context(|| format!("membaca {}", p.display()))?;
    serde_json::from_str(&text).with_context(|| format!("skema {} bukan JSON", p.display()))
}

/// Semua pelanggaran `value` terhadap `schema` (Draft 2020-12), sebagai `"<path>: <pesan>"`.
///
/// # Errors
/// Skema sendiri tidak valid.
pub fn errors(value: &Value, schema: &Value) -> anyhow::Result<Vec<String>> {
    let validator = jsonschema::draft202012::new(schema).map_err(|e| anyhow!("skema tidak valid: {e}"))?;
    Ok(validator
        .iter_errors(value)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect())
}

/// # Errors
/// Skema `name` tidak terbaca atau tidak valid.
pub fn validate(name: &str, value: &Value) -> anyhow::Result<Vec<String>> {
    errors(value, &load(name)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan() -> Value {
        json!({"summary": "tambah fungsi", "steps": [{"title": "tulis", "detail": "buat new.py"}], "affected_files": ["new.py"], "done_criteria": ["file ada"], "risks": []})
    }

    #[test]
    fn valid_documents() {
        let implement =
            json!({"summary": "new.py dibuat", "files_changed": ["new.py"], "unfinished": [], "questions": []});
        let approve = json!({"verdict": "approve", "summary": "bagus", "findings": []});
        assert_eq!(validate("plan", &plan()).unwrap(), Vec::<String>::new());
        assert_eq!(validate("implement", &implement).unwrap(), Vec::<String>::new());
        assert_eq!(validate("review", &approve).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn rejects_bad_documents() {
        let bad = |v: Value| validate("review", &v).unwrap();
        assert_ne!(
            bad(json!({"verdict": "maybe", "summary": "x", "findings": []})),
            Vec::<String>::new()
        );
        assert_ne!(bad(json!({"verdict": "approve", "summary": "x"})), Vec::<String>::new());
        assert_ne!(
            bad(json!({"verdict": "approve", "summary": "x", "findings": [], "extra": 1})),
            Vec::<String>::new()
        );
        let line = bad(
            json!({"verdict": "revise", "summary": "x", "findings": [{"severity": "major", "file": "a", "line": "1", "reason": "r", "evidence": "", "suggestion": ""}]}),
        );
        assert!(line.iter().any(|e| e.contains("line")), "{line:?}");
        let mut p = plan();
        p["steps"] = json!([]);
        assert_ne!(validate("plan", &p).unwrap(), Vec::<String>::new());
        assert_ne!(
            errors(&json!(true), &json!({"type": "integer"})).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn every_schema_compiles() {
        let mut n = 0;
        for entry in std::fs::read_dir(crate::paths::home().join("schemas")).unwrap() {
            let name = entry
                .unwrap()
                .path()
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            errors(&json!({}), &load(&name).unwrap()).unwrap();
            n += 1;
        }
        assert_eq!(n, 17);
    }
}
