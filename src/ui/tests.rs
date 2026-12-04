use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;

struct Fixture {
    tmp: tempfile::TempDir,
    app: Router,
}

fn fixture() -> Fixture {
    let tmp = tempfile::TempDir::new().unwrap();
    crate::testutil::config_in(tmp.path(), "");
    let state = AppState::new(tmp.path().join("config.toml"), tmp.path().join("state/runs.jsonl"));
    Fixture {
        app: router(state),
        tmp,
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let code = res.status();
    let body = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (code, String::from_utf8_lossy(&body).into_owned())
}

fn get(path: &str) -> Request<Body> {
    Request::get(path)
        .header("host", "127.0.0.1:8765")
        .body(Body::empty())
        .unwrap()
}

fn post(method: &str, path: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:8765")
        .header("origin", "http://127.0.0.1:8765")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn guard_rejects_foreign_host_origin_and_content_type() {
    let f = fixture();
    let evil = Request::get("/api/roles")
        .header("host", "evil.com")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, evil).await.0, StatusCode::FORBIDDEN);
    let cross = Request::post("/api/settings")
        .header("host", "127.0.0.1:8765")
        .header("origin", "http://evil.com")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(send(&f.app, cross).await.0, StatusCode::FORBIDDEN);
    let form = Request::post("/api/settings")
        .header("host", "localhost:8765")
        .header("content-type", "text/plain")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(send(&f.app, form).await.0, StatusCode::FORBIDDEN);
    let (code, page) = send(&f.app, get("/")).await;
    assert_eq!(code, StatusCode::OK);
    assert!(page.contains("<html"));
}

#[tokio::test]
async fn role_api_create_update_delete() {
    let f = fixture();
    let (code, body) = send(&f.app, get("/api/roles")).await;
    assert_eq!(code, StatusCode::OK);
    let roles: Value = serde_json::from_str(&body).unwrap();
    assert!(
        roles["roles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "implementer" && r["core"] == true)
    );
    assert_eq!(roles["pm_coordination"], true);
    let new = json!({"create": true, "kind": "security", "focus": "auth", "timeout": 300, "chain": [{"agent": "claude", "model": "opus", "effort": "high"}, {"agent": "codex"}]});
    let (code, body) = send(&f.app, post("POST", "/api/roles/keamanan", &new)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let cfg = crate::config::load(&f.tmp.path().join("config.toml")).unwrap();
    assert_eq!(cfg.chain("keamanan"), ["claude", "codex"]);
    assert_eq!(cfg.roles["keamanan"].models["claude"], "opus");
    assert_eq!(
        send(&f.app, post("POST", "/api/roles/keamanan", &new)).await.0,
        StatusCode::CONFLICT
    );
    let (code, _) = send(&f.app, post("DELETE", "/api/roles/keamanan", &json!({}))).await;
    assert_eq!(code, StatusCode::OK);
    let (code, body) = send(&f.app, post("DELETE", "/api/roles/implementer", &json!({}))).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    let (code, body) = send(
        &f.app,
        post("POST", "/api/settings", &json!({"max_rounds": 3, "plan_rounds": 2})),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(
        crate::config::load(&f.tmp.path().join("config.toml"))
            .unwrap()
            .max_rounds,
        3
    );
}

#[tokio::test]
async fn run_detail_file_access_and_revision() {
    let f = fixture();
    let dir = f.tmp.path().join("repo/.tim-ai/runs/r1");
    std::fs::create_dir_all(dir.join("prompts")).unwrap();
    std::fs::write(dir.join("state.json"), json!({"id": "r1", "repo": f.tmp.path().join("repo"), "feature": "uji", "status": "done", "stage": "done", "round": 0, "mode": "run", "roles": {}}).to_string()).unwrap();
    std::fs::write(dir.join("events.jsonl"), "{\"kind\": \"start\"}\nrusak\n").unwrap();
    std::fs::write(dir.join("plan.json"), "{\"summary\": \"x\"}").unwrap();
    std::fs::write(dir.join("prompts/pm-r0.md"), "prompt").unwrap();
    std::fs::write(f.tmp.path().join("rahasia.txt"), "jangan").unwrap();
    crate::events::register_in(
        &f.tmp.path().join("state/runs.jsonl"),
        "r1",
        &f.tmp.path().join("repo"),
        &dir,
    )
    .unwrap();
    let (code, body) = send(&f.app, get("/api/runs")).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()[0]["feature"], "uji");
    let (code, body) = send(&f.app, get("/api/run/r1")).await;
    assert_eq!(code, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["events"].as_array().unwrap().len(), 1);
    assert_eq!(data["artifacts"]["plan.json"], "{\"summary\": \"x\"}");
    assert_eq!(data["files"]["prompts"], json!(["pm-r0.md"]));
    let rev = data["rev"].as_str().unwrap();
    let (_, same) = send(&f.app, get(&format!("/api/run/r1?rev={rev}"))).await;
    assert_eq!(serde_json::from_str::<Value>(&same).unwrap()["same"], true);
    assert_eq!(
        send(&f.app, get("/api/run/r1/file?name=prompts/pm-r0.md")).await,
        (StatusCode::OK, "prompt".into())
    );
    assert_eq!(
        send(&f.app, get("/api/run/r1/file?name=../../../rahasia.txt")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(send(&f.app, get("/api/run/tidak-ada")).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn start_run_validates_input() {
    let f = fixture();
    let (code, body) = send(
        &f.app,
        post("POST", "/api/runs", &json!({"mode": "hapus", "repo": "/"})),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body.contains("mode harus run, plan, atau review"));
    let (code, body) = send(
        &f.app,
        post("POST", "/api/runs", &json!({"mode": "run", "repo": f.tmp.path()})),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body.contains("bukan repo git"));
}

#[test]
fn launcher_strips_deleted_suffix() {
    assert_eq!(
        launcher_path(Path::new("/x/target/release/tim-ai (deleted)")),
        PathBuf::from("/x/target/release/tim-ai")
    );
    assert_eq!(launcher_path(Path::new("/x/tim-ai")), PathBuf::from("/x/tim-ai"));
}

#[tokio::test]
async fn start_run_reports_early_exit_without_waiting() {
    let f = fixture();
    let repo = f.tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    crate::testutil::git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a"), "a").unwrap();
    crate::testutil::git(&repo, &["add", "."]);
    crate::testutil::git(&repo, &["commit", "-q", "-m", "a"]);
    let start = std::time::Instant::now();
    let (code, _) = send(
        &f.app,
        post(
            "POST",
            "/api/runs",
            &json!({"mode": "plan", "repo": repo, "feature": "x"}),
        ),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn delete_action_removes_finished_run_only() {
    let f = fixture();
    let reg = f.tmp.path().join("state/runs.jsonl");
    let mk = |id: &str, stage: &str| {
        let dir = f.tmp.path().join("repo/.tim-ai/runs").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), json!({"id": id, "repo": f.tmp.path().join("repo"), "stage": stage, "mode": "run", "team_pm": "pm", "roles": {}}).to_string()).unwrap();
        crate::events::register_in(&reg, id, &f.tmp.path().join("repo"), &dir).unwrap();
        dir
    };
    let done = mk("selesai", "done");
    let running = mk("jalan", "implement");
    let (code, body) = send(&f.app, post("POST", "/api/run/jalan/delete", &json!({}))).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    assert!(running.exists());
    let (code, body) = send(&f.app, post("POST", "/api/run/selesai/delete", &json!({}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(!done.exists());
    assert!(!std::fs::read_to_string(&reg).unwrap().contains("selesai"));
}

#[test]
fn page_assembles_every_part_in_order() {
    let page = assemble(|_, built| built.to_string());
    assert!(!page.contains("{{css}}") && !page.contains("{{js}}"));
    let mut last = 0;
    for (name, text) in CSS.iter().chain(JS.iter()) {
        let at = page.find(text).unwrap_or_else(|| panic!("{name} tidak ada di halaman"));
        assert!(at >= last, "{name} keluar dari urutan");
        last = at;
    }
    assert!(page.find("<style>").unwrap() < page.find(CSS[0].1).unwrap());
    assert!(page.rfind(JS[6].1).unwrap() < page.find("</script>").unwrap());
}
