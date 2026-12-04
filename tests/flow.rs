#![allow(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::needless_pass_by_value
)]
//! Skenario alur PM dengan `tests/fake_agent.py`, dijalankan lewat biner `tim-ai`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Std;

use assert_cmd::Command;
use serde_json::{Value, json};

fn git(repo: &Path, args: &[&str]) {
    assert!(
        Std::new("git")
            .arg("-C")
            .arg(repo)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    );
}

fn new_repo(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "awal"]);
    dir.canonicalize().unwrap()
}

struct Env {
    tmp: tempfile::TempDir,
    repo: PathBuf,
}

const PLAN: &str = r#"{"summary": "tambah fungsi", "steps": [{"title": "tulis", "detail": "buat new.py"}], "affected_files": ["new.py"], "done_criteria": ["file ada"], "risks": []}"#;

fn plan() -> Value {
    serde_json::from_str(PLAN).unwrap()
}

fn product(extra: Value) -> Value {
    let mut p = plan();
    for (k, v) in [
        (
            "features",
            json!([{"name": "fitur", "priority": "high", "done_criteria": ["kriteria PM"]}]),
        ),
        ("components", json!(["backend"])),
        ("api", json!(false)),
        ("database", json!(false)),
        ("ui", json!(false)),
    ] {
        p[k] = v;
    }
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

fn pm_product(extra: Value) -> Value {
    let mut p = product(extra);
    p["role_skills"] = json!([]);
    p["journal_open"] = json!("Lingkup: tambah fungsi baru.");
    p
}

fn assign(roles: &[&str]) -> Value {
    json!({"json": {"summary": "PM membagi tugas", "tasks": roles.iter().map(|r| json!({"role": r, "assignment": format!("Tangani {r}"), "depends_on": [], "skills": []})).collect::<Vec<_>>()}})
}

fn write(file: &str) -> Value {
    json!({"write": {file: "x = 1\n"}, "json": {"summary": format!("{file} dibuat"), "files_changed": [file], "unfinished": [], "questions": []}})
}

fn approve() -> Value {
    json!({"json": {"verdict": "approve", "summary": "bagus", "findings": [], "revision_target": ""}})
}

fn report() -> Value {
    json!({"json": {"summary": "Fitur selesai", "results": ["fungsi baru diuji"], "remaining": [], "notes": ["Fungsi baru ada di new.py"]}})
}

fn role(name: &str, kind: &str, agent: &str) -> String {
    format!("[roles.{name}]\nkind = \"{kind}\"\nagent = \"{agent}\"\ntimeout = 20\n")
}

impl Env {
    fn new(extra_roles: &str) -> Self {
        let tmp = tempfile::TempDir::new().unwrap();
        let repo = new_repo(&tmp.path().join("repo"));
        let vault = tmp.path().join("vault");
        fs::create_dir_all(vault.join("Projects/Demo")).unwrap();
        fs::write(
            vault.join("Projects/Demo/Demo.md"),
            format!(
                "---\nname: Demo\ncode_paths:\n  - {}\n---\n\n## Tujuan\nUji.\n",
                repo.display()
            ),
        )
        .unwrap();
        let env = Self { tmp, repo };
        env.config(extra_roles, "");
        env
    }

    fn config(&self, extra_roles: &str, tail: &str) {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_agent.py");
        let f = fake.to_str().unwrap();
        let text = format!(
            "vault = {:?}\nmax_rounds = 2\nverify_timeout = 30\n[roles.implementer]\nagent = \"claude\"\nfallback = []\ntimeout = 20\n{extra_roles}\n{tail}\n[agents]\nclaude = [\"python3\", {f:?}, \"claude\"]\ncodex = [\"python3\", {f:?}, \"codex\"]\nagy = [\"python3\", {f:?}, \"agy\"]\n[env]\nremove = [\"ANTHROPIC_API_KEY\"]\n",
            self.tmp.path().join("vault").to_str().unwrap()
        );
        fs::write(self.tmp.path().join("config.toml"), text).unwrap();
    }

    fn script(&self, s: &Value) {
        fs::write(self.tmp.path().join("script.json"), s.to_string()).unwrap();
    }

    fn tim(&self, args: &[&str]) -> std::process::Output {
        Command::cargo_bin("tim-ai")
            .unwrap()
            .args(args)
            .arg("--repo")
            .arg(&self.repo)
            .env("TIM_AI_CONFIG", self.tmp.path().join("config.toml"))
            .env("TIM_AI_STATE", self.tmp.path().join("state"))
            .env("FAKE_SCRIPT", self.tmp.path().join("script.json"))
            .env("FAKE_STATE", self.tmp.path().join("fake"))
            .output()
            .unwrap()
    }

    fn run_dir(&self) -> PathBuf {
        fs::read_dir(self.repo.join(".tim-ai/runs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }

    fn read(&self, name: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.run_dir().join(name)).unwrap()).unwrap()
    }

    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.tmp.path().join("fake/calls.jsonl"))
            .map(|t| t.lines().map(|l| serde_json::from_str(l).unwrap()).collect())
            .unwrap_or_default()
    }

    fn roles_called(&self) -> Vec<String> {
        self.calls()
            .iter()
            .map(|c| c["role"].as_str().unwrap().to_string())
            .collect()
    }
}

fn code(out: &std::process::Output) -> i32 {
    out.status.code().unwrap()
}

fn text(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn plan_mode_runs_planners_in_order_and_merges() {
    let roles = role("pm", "product", "codex")
        + &role("arsitek", "architect", "codex")
        + &role("desainer", "designer", "codex");
    let e = Env::new(&roles);
    let mut db = plan();
    db["affected_files"] = json!(["db.py"]);
    let mut ui = plan();
    ui["affected_files"] = json!(["screen.dart"]);
    e.script(&json!({"pm": [{"json": product(json!({"database": true, "ui": true}))}], "arsitek": [{"json": db}], "desainer": [{"json": ui}]}));
    let out = e.tim(&["plan", "fitur x"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert_eq!(e.roles_called(), ["pm", "arsitek", "desainer"]);
    let plan = e.read("plan.json");
    assert_eq!(plan["affected_files"], json!(["new.py", "db.py", "screen.dart"]));
    assert!(
        plan["done_criteria"]
            .as_array()
            .unwrap()
            .contains(&json!("kriteria PM"))
    );
}

#[test]
fn pm_run_happy_path_writes_report_and_vault_log() {
    let e = Env::new(&(role("pm", "product", "codex") + &role("tech_lead", "tech_lead", "codex")));
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), report()], "implementer": [write("new.py")], "tech_lead": [approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert_eq!(e.roles_called(), ["pm", "pm", "implementer", "tech_lead", "pm"]);
    assert!(e.repo.join("new.py").exists());
    let dir = e.run_dir();
    assert!(
        fs::read_to_string(dir.join("pm-report.md"))
            .unwrap()
            .contains("fungsi baru diuji")
    );
    assert!(
        fs::read_to_string(dir.join("summary.md"))
            .unwrap()
            .contains("Review (codex): approve")
    );
    let state = e.read("state.json");
    assert_eq!(state["status"], "done");
    let log = fs::read_dir(e.tmp.path().join("vault/Projects/Demo/Log"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("mulai (PM)") && log.contains("selesai (PM)"), "{log}");
    assert!(
        log.contains("Berkas diubah: ") && log.contains("Untuk run berikutnya: Fungsi baru ada di new.py"),
        "{log}"
    );
    assert!(
        fs::read_to_string(dir.join("prompts/implementer-r0task0.md"))
            .unwrap()
            .contains("Pembagian kerja PM: Tangani implementer")
    );
}

#[test]
fn escalation_waits_for_owner_then_resume_finishes() {
    let e = Env::new(&(role("pm", "product", "codex") + &role("tech_lead", "tech_lead", "codex")));
    let ask = json!({"json": {"summary": "bertanya", "files_changed": [], "unfinished": [], "questions": [{"to": "", "question": "Nama fungsi A atau B?", "options": ["A", "B"]}]}});
    let escalate = json!({"json": {"action": "escalate", "summary": "Pilih nama", "to": "", "before": "", "after": "", "reason": "Keputusan produk", "skills": []}});
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), escalate, report()], "implementer": [ask, write("new.py")], "tech_lead": [approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 4, "{}", text(&out));
    assert!(text(&out).contains("tim-ai resume"));
    let id = e.read("state.json")["id"].as_str().unwrap().to_string();
    let out = e.tim(&["resume", &id, "--note", "Pakai A"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    let board = e.read("team.json");
    let actions: Vec<String> = board["rounds"]["0"]["tasks"]["implementer"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["action"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(actions, ["ask", "escalate", "owner"]);
    assert_eq!(
        e.roles_called(),
        ["pm", "pm", "implementer", "pm", "implementer", "tech_lead", "pm"]
    );
}

#[test]
fn limit_falls_back_to_next_agent() {
    let lead = "[roles.tech_lead]\nkind = \"tech_lead\"\nagent = \"codex\"\nfallback = [\"agy\"]\ntimeout = 20\n";
    let e = Env::new(&(role("pm", "product", "claude") + lead));
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), report()], "implementer": [write("new.py")],
                     "codex:tech_lead": [{"fail": "limit"}], "agy:tech_lead": [approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    let leads: Vec<String> = e
        .calls()
        .iter()
        .filter(|c| c["role"] == "tech_lead")
        .map(|c| c["kind"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(leads, ["codex", "agy"]);
    assert_eq!(e.read("state.json")["dead"], json!(["codex"]));
}

#[test]
fn read_only_role_that_writes_aborts_run() {
    let e = Env::new(&(role("pm", "product", "codex") + &role("tech_lead", "tech_lead", "codex")));
    let sneaky = json!({"write": {"hack.py": "x\n"}, "json": {"verdict": "approve", "summary": "ok", "findings": [], "revision_target": ""}});
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"])], "implementer": [write("new.py")], "tech_lead": [sneaky]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 5, "{}", text(&out));
    assert!(text(&out).contains("peran baca-saja mengubah isi repo"));
}

#[test]
fn run_without_product_manager_is_refused() {
    let e = Env::new(&role("tech_lead", "tech_lead", "codex"));
    let out = e.tim(&["run", "tambah fitur"]);
    assert_eq!(code(&out), 2, "{}", text(&out));
    assert!(text(&out).contains("Product Manager"));
}

#[test]
fn review_mode_reviews_uncommitted_changes() {
    let e = Env::new(&role("tech_lead", "tech_lead", "codex"));
    fs::write(e.repo.join("b.py"), "y = 2\n").unwrap();
    e.script(&json!({"tech_lead": [approve()]}));
    let out = e.tim(&["review", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert_eq!(e.read("review.json")["verdict"], "approve");
    assert!(
        fs::read_to_string(e.run_dir().join("diff.patch"))
            .unwrap()
            .contains("+y = 2")
    );
}

#[test]
fn backend_and_mobile_write_in_parallel_across_repos() {
    if Std::new("bwrap").arg("--version").output().is_err() {
        return;
    }
    let roles = role("pm", "product", "codex")
        + &role("tech_lead", "tech_lead", "codex")
        + &role("backend", "backend", "claude")
        + &role("mobile", "mobile", "claude");
    let e = Env::new(&roles);
    let mobile = new_repo(&e.tmp.path().join("mobile"));
    e.config(
        &roles,
        &format!(
            "[repos.{:?}]\nbackend = {:?}\nmobile = {:?}\n",
            e.repo.to_str().unwrap(),
            e.repo.to_str().unwrap(),
            mobile.to_str().unwrap()
        ),
    );
    let both = |file: &str, peer: PathBuf| {
        let mut w = write(file);
        w["wait_for"] = json!(peer.to_str().unwrap());
        w
    };
    e.script(&json!({
        "pm": [{"json": pm_product(json!({"components": ["backend", "mobile"]}))}, assign(&["backend", "mobile"]), report()],
        "backend": [both("be.py", mobile.join("mo.py"))],
        "mobile": [both("mo.py", e.repo.join("be.py"))],
        "tech_lead": [approve()],
    }));
    let out = e.tim(&["run", "dua komponen", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert!(e.repo.join("be.py").exists() && mobile.join("mo.py").exists());
    let events = fs::read_to_string(e.run_dir().join("events.jsonl")).unwrap();
    assert!(events.contains("PM menjadwalkan tugas paralel"));
}

fn revise(target: &str) -> Value {
    json!({"json": {"verdict": "revise", "summary": "perlu perbaikan", "findings": [{"severity": "major", "file": "new.py", "line": 1, "reason": "kurang", "evidence": "x = 1", "suggestion": "tambah"}], "revision_target": target}})
}

fn team_roles() -> String {
    role("pm", "product", "codex") + &role("tech_lead", "tech_lead", "codex")
}

#[test]
fn lead_revision_goes_back_to_writer_then_approves() {
    let e = Env::new(&team_roles());
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), assign(&["implementer"]), report()],
                     "implementer": [write("new.py"), write("new.py")], "tech_lead": [revise("implementer"), approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert_eq!(
        e.roles_called(),
        [
            "pm",
            "pm",
            "implementer",
            "tech_lead",
            "pm",
            "implementer",
            "tech_lead",
            "pm"
        ]
    );
    assert_eq!(e.read("review-r0.json")["revision_target"], "implementer");
    assert!(
        fs::read_to_string(e.run_dir().join("prompts/implementer-r1task0.md"))
            .unwrap()
            .contains("putaran revisi 1")
    );
    assert_eq!(e.read("state.json")["round"], 1);
}

#[test]
fn approval_cannot_hide_failing_qa() {
    let e = Env::new(&(team_roles() + &role("qa", "qa", "claude")));
    let qa = json!({"json": {"summary": "gagal", "files_changed": [], "tests": [{"command": "true", "status": "fail", "details": "gagal"}]}});
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), report()], "implementer": [write("new.py")], "qa": [qa], "tech_lead": [approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 6, "{}", text(&out));
    assert_eq!(e.read("review.json")["verdict"], "blocked");
}

#[test]
fn contract_check_passes_and_wrong_type_blocks() {
    for (field_type, expected) in [("integer", 0), ("string", 6)] {
        let e = Env::new(&(team_roles() + &role("arsitek", "architect", "codex")));
        let field = json!({"name": "id", "type": "integer", "required": true});
        let binding = json!({"component": "backend", "source": "routes.py", "path_literal": "/api/items", "manifest": "contract-observed.json"});
        let endpoint =
            json!({"method": "GET", "path": "/api/items", "request": [], "response": [field], "bindings": [binding]});
        let manifest = json!({"endpoints": [{"method": "GET", "path": "/api/items", "request": [], "response": [{"name": "id", "type": field_type, "required": true}]}]});
        let mut arch = plan();
        arch["contract"] = json!([endpoint]);
        let mut imp = write("new.py");
        imp["write"]["routes.py"] = json!("router.get(\"/api/items\")\n");
        imp["write"]["contract-observed.json"] = json!(manifest.to_string());
        e.script(&json!({"pm": [{"json": pm_product(json!({"api": true}))}, assign(&["implementer"]), report()], "arsitek": [{"json": arch}],
                         "implementer": [imp], "tech_lead": [approve()]}));
        let out = e.tim(&["run", "kontrak", "--verify", "true"]);
        assert_eq!(code(&out), expected, "{}", text(&out));
        assert!(
            fs::read_to_string(e.run_dir().join("prompts/implementer-r0task0.md"))
                .unwrap()
                .contains("contract.json")
        );
        let status = &e.read("contract-check.json")[0]["status"];
        assert_eq!(status, if expected == 0 { "pass" } else { "fail" });
    }
}

#[test]
fn secret_found_by_audit_is_fixed_and_rechecked() {
    let e = Env::new(&(team_roles() + &role("perbaikan", "fixer", "claude")));
    let secret = json!({"write": {"new.py": "password = \"supersecret123\"\n"}, "json": {"summary": "dibuat", "files_changed": ["new.py"], "unfinished": [], "questions": []}});
    let fix = json!({"write": {"new.py": "import os\npassword = os.environ[\"PASS\"]\n"}, "json": {"summary": "secret dipindah ke env", "files_changed": ["new.py"], "unfinished": [], "questions": []}});
    e.script(&json!({"pm": [{"json": pm_product(json!({}))}, assign(&["implementer"]), report()], "implementer": [secret], "perbaikan": [fix], "tech_lead": [approve()]}));
    let out = e.tim(&["run", "tambah fitur", "--verify", "true"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    let audit = e.read("audit.json");
    assert!(
        audit["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "secrets" && c["status"] == "fail")
    );
    assert!(
        audit["checks_after"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "secrets" && c["status"] == "pass")
    );
    assert!(
        fs::read_to_string(e.run_dir().join("audit-report.md"))
            .unwrap()
            .contains("Setelah perbaikan audit")
    );
}

#[test]
fn critique_revise_rewrites_plan() {
    let e = Env::new(&(role("pm", "product", "codex") + &role("kritikus", "critic", "claude")));
    let mut second = product(json!({}));
    second["summary"] = json!("rencana final");
    let crit = json!({"json": {"verdict": "revise", "summary": "kurang tes", "points": [{"severity": "major", "point": "tambah tes", "evidence": "tidak ada di konteks", "suggestion": "tulis tes"}]}});
    e.script(&json!({"pm": [{"json": product(json!({}))}, {"json": second}], "kritikus": [crit]}));
    let out = e.tim(&["plan", "fitur"]);
    assert_eq!(code(&out), 0, "{}", text(&out));
    assert_eq!(e.read("plan.json")["summary"], "rencana final");
    let crit = e.read("critique-r0.json");
    assert!(
        crit["critiques"][0]["points"][0]["point"]
            .as_str()
            .unwrap()
            .starts_with("[kutipan tidak ada di konteks]")
    );
}

#[test]
fn audit_ai_runs_security_role_on_uncommitted_changes() {
    let e = Env::new(&role("keamanan", "security", "claude"));
    fs::write(e.repo.join("auth.py"), "x = 1\n").unwrap();
    let block = json!({"json": {"verdict": "revise", "summary": "ada celah", "findings": [{"severity": "blocker", "file": "auth.py", "line": 1, "reason": "akses terbuka", "evidence": "x = 1", "suggestion": "cek pemilik"}]}});
    e.script(&json!({"keamanan": [block]}));
    let out = e.tim(&["audit", "--ai"]);
    assert_eq!(code(&out), 6, "{}", text(&out));
    let audit = e.read("audit.json");
    assert_eq!(audit["verdict"], "blocked");
    assert_eq!(audit["security"]["ran"], true);
}
