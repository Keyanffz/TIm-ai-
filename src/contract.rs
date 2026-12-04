//! Cek kontrak API: path dan field di kode tiap komponen cocok dengan `contract.json`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

static PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$?\{[^}]+\}|:[A-Za-z_]\w*").expect("regex tetap"));

/// Bentuk rute tanpa nama parameter: `/users/:id` dan `users/{id}` sama-sama `users/{}`.
#[must_use]
pub fn route_shape(url: &str) -> String {
    PARAM.replace_all(url.trim_matches('/'), "{}").into_owned()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}

#[must_use]
pub fn errors(endpoints: &[Value]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for e in endpoints {
        let (method, url) = (s(e, "method"), s(e, "path"));
        if !url.starts_with('/') || url.contains('?') || url.contains('#') || url.chars().any(char::is_whitespace) {
            problems.push(format!("path harus absolut tanpa query atau fragmen: '{url}'"));
        }
        if !seen.insert((method, url)) {
            problems.push(format!("endpoint ganda: {method} {url}"));
        }
        for side in ["request", "response"] {
            let names: Vec<&str> = list(e, side).iter().map(|f| s(f, "name")).collect();
            if names.len() != names.iter().collect::<HashSet<_>>().len() {
                problems.push(format!("{method} {url}: nama field {side} ganda"));
            }
        }
        let comps: Vec<&str> = list(e, "bindings").iter().map(|b| s(b, "component")).collect();
        if comps.len() != comps.iter().collect::<HashSet<_>>().len() {
            problems.push(format!("{method} {url}: binding komponen ganda"));
        }
        for b in list(e, "bindings") {
            let (literal, public) = (route_shape(s(b, "path_literal")), route_shape(url));
            if literal != public && public != format!("api/{literal}") {
                problems.push(format!(
                    "{method} {url}: path_literal berbeda untuk {}",
                    s(b, "component")
                ));
            }
        }
    }
    problems
}

/// Baca berkas proyek yang boleh dibaca: di dalam repo, bukan `.git`, `.tim-ai`, atau `.env*`.
fn read(repo: &Path, relative: &str) -> Result<String, String> {
    let deny = || "path kontrak harus menunjuk berkas proyek yang boleh dibaca".to_string();
    let root = repo.canonicalize().map_err(|e| e.to_string())?;
    if Path::new(relative).is_absolute() {
        return Err(deny());
    }
    let path: PathBuf = root.join(relative).canonicalize().map_err(|e| e.to_string())?;
    let inside = path.strip_prefix(&root).map_err(|_| deny())?;
    let blocked = inside.components().any(|c| match c {
        Component::Normal(p) => {
            let p = p.to_string_lossy();
            p == ".git" || p == ".tim-ai" || p.starts_with(".env")
        }
        _ => false,
    });
    if blocked {
        return Err(deny());
    }
    fs::read_to_string(&path).map_err(|e| e.to_string())
}

fn window(code: &str, start: usize, end: usize) -> &str {
    let mut a = start.saturating_sub(120);
    while !code.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = (end + 120).min(code.len());
    while !code.is_char_boundary(b) {
        b += 1;
    }
    &code[a..b]
}

fn check_binding(e: &Value, b: &Value, repos: &HashMap<String, PathBuf>) -> Result<String, String> {
    let (method, url) = (s(e, "method"), s(e, "path"));
    let repo = repos
        .get(s(b, "component"))
        .ok_or_else(|| format!("komponen {} tidak ada di grup repo", s(b, "component")))?;
    let code = read(repo, s(b, "source"))?;
    let lit = regex::escape(s(b, "path_literal"));
    let route = Regex::new(&format!("'{lit}'|\"{lit}\"|`{lit}`")).map_err(|e| e.to_string())?;
    let method_re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(method))).map_err(|e| e.to_string())?;
    let found = route
        .find(&code)
        .is_some_and(|m| method_re.is_match(window(&code, m.start(), m.end())));
    if !found {
        return Err(format!(
            "method atau path literal tidak ditemukan di {}",
            s(b, "source")
        ));
    }
    let manifest: Value = serde_json::from_str(&read(repo, s(b, "manifest"))?).map_err(|e| e.to_string())?;
    let matches: Vec<&Value> = list(&manifest, "endpoints")
        .iter()
        .filter(|m| s(m, "method") == method && s(m, "path") == url)
        .collect();
    let [entry] = matches.as_slice() else {
        return Err(format!("harus ada satu endpoint yang cocok di {}", s(b, "manifest")));
    };
    for side in ["request", "response"] {
        let by_name = |xs: &[Value]| {
            xs.iter()
                .map(|f| (s(f, "name").to_string(), f.clone()))
                .collect::<HashMap<_, _>>()
        };
        let (got, want) = (list(entry, side), list(e, side));
        if got.len() != want.len() || by_name(got) != by_name(want) {
            return Err(format!("skema {side} berbeda di {}", s(b, "manifest")));
        }
    }
    Ok(format!("{} + {}", s(b, "source"), s(b, "manifest")))
}

/// Satu laporan `{binding, status, detail}` per binding tiap endpoint.
#[must_use]
pub fn check(endpoints: &[Value], repos: &HashMap<String, PathBuf>) -> Vec<Value> {
    let mut reports = Vec::new();
    for e in endpoints {
        for b in list(e, "bindings") {
            let prefix = format!("{}: {} {}", s(b, "component"), s(e, "method"), s(e, "path"));
            reports.push(match check_binding(e, b, repos) {
                Ok(detail) => json!({"binding": prefix, "status": "pass", "detail": detail}),
                Err(detail) => json!({"binding": prefix, "status": "fail", "detail": detail}),
            });
        }
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn endpoint() -> Value {
        json!({"method": "GET", "path": "/api/items/{id}", "request": [], "response": [{"name": "id", "type": "int", "required": true}],
               "bindings": [{"component": "backend", "source": "routes.php", "manifest": "api.json", "path_literal": "items/{id}"}]})
    }

    #[test]
    fn errors_catch_duplicates_and_mismatched_literals() {
        assert_eq!(errors(&[endpoint()]).len(), 0);
        let mut bad = endpoint();
        bad["bindings"][0]["path_literal"] = json!("barang/{id}");
        assert!(errors(&[bad]).iter().any(|e| e.contains("path_literal berbeda")));
        assert!(
            errors(&[endpoint(), endpoint()])
                .iter()
                .any(|e| e.contains("endpoint ganda"))
        );
        let mut q = endpoint();
        q["path"] = json!("/api/items?x=1");
        assert!(errors(&[q]).iter().any(|e| e.contains("path harus absolut")));
        assert_eq!(route_shape("/users/:id/posts/${pid}"), "users/{}/posts/{}");
    }

    #[test]
    fn check_reads_source_and_manifest_inside_repo() {
        let tmp = tempfile::TempDir::new().unwrap();
        let repo = tmp.path();
        fs::write(
            repo.join("routes.php"),
            "Route::get('items/{id}', [ItemController::class, 'show']);",
        )
        .unwrap();
        fs::write(repo.join("api.json"), json!({"endpoints": [{"method": "GET", "path": "/api/items/{id}", "request": [], "response": [{"name": "id", "type": "int", "required": true}]}]}).to_string()).unwrap();
        let repos = std::collections::HashMap::from([("backend".to_string(), repo.to_path_buf())]);
        let r = check(&[endpoint()], &repos);
        assert_eq!(r[0]["status"], "pass", "{r:?}");
        let mut escape = endpoint();
        escape["bindings"][0]["source"] = json!("../luar.php");
        assert_eq!(check(&[escape], &repos)[0]["status"], "fail");
        fs::write(repo.join("api.json"), json!({"endpoints": []}).to_string()).unwrap();
        assert_eq!(check(&[endpoint()], &repos)[0]["status"], "fail");
    }
}
