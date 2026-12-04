use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::config::Config;
use crate::runner::{self, Duration, Env, Output};
use crate::{paths, schema};

/// Log agy menyebut perintah yang ditinjau sebelum ditolak: "Step 36 runs ... (`npm run x`)".
static STEP_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Step \d+ [^`\n]*`([^`\n]+)`").expect("regex tetap"));
/// Nama model agy yang sudah memuat effort (gemini-4-neon-high); `--effort` tambahan ditolak agy.
static EFFORT_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-(low|medium|high|xhigh|max)$").expect("regex tetap"));

const DENY_GIT: [&str; 6] = [
    "Bash(git commit*)",
    "Bash(git push*)",
    "Bash(git checkout*)",
    "Bash(git reset*)",
    "Bash(git rebase*)",
    "Bash(git merge*)",
];
const READ_ONLY_COMMANDS: [&str; 14] = [
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "grep",
    "pwd",
    "git status",
    "git diff",
    "git log",
    "git show",
    "git ls-files",
    "git rev-parse",
    "git blame",
];
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const CLAUDE_ALIASES: [(&str, &str); 4] = [
    ("fable", "Fable"),
    ("opus", "Opus"),
    ("sonnet", "Sonnet"),
    ("haiku", "Haiku"),
];

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// Agen gagal jalan: `kind` = limit, auth, timeout, missing, atau error.
    #[error("{kind}: {detail}")]
    Failure { kind: String, detail: String },
    /// Agen jalan tapi keluarannya tidak bisa dipakai.
    #[error("{0}")]
    Invalid(String),
    /// Agen berhenti karena perintahnya ditolak daftar izin.
    #[error("{0}")]
    Denied(String),
}

/// Satu panggilan agen untuk satu peran.
#[derive(Debug, Clone)]
pub struct Call<'a> {
    pub agent: &'a str,
    pub role: &'a str,
    pub repo: &'a Path,
    pub prompt: &'a str,
    pub out_file: &'a Path,
    pub verify: &'a [String],
    pub model: Option<String>,
    pub dirs: &'a [String],
    pub schema_name: Option<&'a str>,
    pub read_only: Option<bool>,
}

#[must_use]
pub fn model_has_effort(model: Option<&str>) -> bool {
    model.is_some_and(|m| EFFORT_SUFFIX.is_match(m))
}

/// Perintah terakhir yang ditolak menurut log agy.
#[must_use]
pub fn denied_command(log: &Path) -> Option<String> {
    let bytes = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    STEP_COMMAND.captures_iter(&text).last().map(|c| c[1].to_string())
}

/// Skema keluaran per jenis peran.
#[must_use]
pub fn schema_of(cfg: &Config, role: &str) -> &'static str {
    match cfg.kind(role) {
        "product" => "product",
        "architect" | "designer" => "plan",
        "qa" => "qa",
        "tech_lead" => "tech_lead",
        "critic" => "critique",
        "auditor" => "audit",
        "reviewer" | "security" => "review",
        _ => "implement",
    }
}

fn agy_settings(extra: &[String]) -> String {
    let allow: Vec<String> = READ_ONLY_COMMANDS
        .iter()
        .map(|c| format!("command({c})"))
        .chain(extra.iter().map(|c| format!("command({c})")))
        .collect();
    json!({"permissions": {"allow": allow}}).to_string()
}

fn strs(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| (*s).to_string()).collect()
}

/// Argumen CLI dan isi stdin untuk satu panggilan.
///
/// # Errors
/// Agen `manual` atau tidak dikenal, atau berkas skema tidak terbaca.
pub fn build(cfg: &Config, call: &Call, timeout_secs: i64) -> anyhow::Result<(Vec<String>, Option<String>)> {
    let role = &cfg.roles[call.role];
    let model = call.model.clone().or_else(|| role.models.get(call.agent).cloned());
    let effort = role.efforts.get(call.agent);
    let schema_path = schema::path_of(call.schema_name.unwrap_or_else(|| schema_of(cfg, call.role)));
    let read_only = call.read_only.unwrap_or_else(|| cfg.read_only(call.role));
    let mut argv = cfg.command(call.agent);
    match call.agent {
        "claude" => {
            let schema_text = fs::read_to_string(&schema_path)?;
            argv.extend(strs(&["-p", "--output-format", "json", "--json-schema"]));
            argv.push(schema_text);
            argv.extend(strs(&[
                "--no-session-persistence",
                "--setting-sources",
                "project,local",
                "--strict-mcp-config",
                "--permission-prompts",
                "none",
            ]));
            if read_only {
                argv.extend(strs(&[
                    "--tools",
                    "Read,Grep,Glob",
                    "--allowedTools",
                    "Read",
                    "Grep",
                    "Glob",
                ]));
            } else {
                let vault = cfg.vault.display();
                argv.extend(strs(&[
                    "--permission-mode",
                    "acceptEdits",
                    "--tools",
                    "Read,Edit,Write,Glob,Grep,Bash",
                    "--allowedTools",
                ]));
                argv.extend(strs(&[
                    "Read",
                    "Edit",
                    "Write",
                    "Glob",
                    "Grep",
                    "Bash(git diff *)",
                    "Bash(git status *)",
                ]));
                argv.extend(call.verify.iter().map(|c| format!("Bash({c}*)")));
                argv.push("--disallowedTools".into());
                argv.extend(strs(&DENY_GIT));
                argv.extend([format!("Edit(/{vault}/**)"), format!("Write(/{vault}/**)")]);
            }
            if let Some(m) = &model {
                argv.extend(["--model".into(), m.clone()]);
            }
            if let Some(e) = effort {
                argv.extend(["--effort".into(), e.clone()]);
            }
            Ok((argv, Some(call.prompt.to_string())))
        }
        "codex" => {
            argv.extend(strs(&["exec", "-C"]));
            argv.push(call.repo.to_string_lossy().into_owned());
            argv.extend(strs(&["-s", if read_only { "read-only" } else { "workspace-write" }]));
            argv.extend(strs(&[
                "--json",
                "--ephemeral",
                "--ignore-user-config",
                "--skip-git-repo-check",
                "--output-schema",
            ]));
            argv.push(schema_path.to_string_lossy().into_owned());
            argv.push("-o".into());
            argv.push(call.out_file.to_string_lossy().into_owned());
            if let Some(m) = &model {
                argv.extend(["-m".into(), m.clone()]);
            }
            if let Some(e) = effort {
                argv.extend(["-c".into(), format!("model_reasoning_effort=\"{e}\"")]);
            }
            argv.push("-".into());
            Ok((argv, Some(call.prompt.to_string())))
        }
        "agy" => {
            let settings = if read_only {
                agy_settings(&[])
            } else {
                agy_settings(call.verify)
            };
            argv.extend([
                "-p".into(),
                call.prompt.to_string(),
                "--output-format".into(),
                "json".into(),
                "--json-schema".into(),
            ]);
            argv.push(schema_path.to_string_lossy().into_owned());
            argv.extend(strs(&[
                "--mode",
                if read_only { "plan" } else { "accept-edits" },
                "--sandbox",
                "--print-timeout",
            ]));
            argv.extend([
                format!("{timeout_secs}s"),
                "--settings".into(),
                settings,
                "--log-file".into(),
            ]);
            argv.push(format!("{}.agy.log", call.out_file.display()));
            for d in call.dirs {
                argv.extend(["--add-dir".into(), d.clone()]);
            }
            if let Some(m) = &model {
                argv.extend(["--model".into(), m.clone()]);
            }
            if let Some(e) = effort
                && !model_has_effort(model.as_deref())
            {
                argv.extend(["--effort".into(), e.clone()]);
            }
            Ok((argv, None))
        }
        other => anyhow::bail!("agen tidak bisa dijalankan otomatis: {other}"),
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[must_use]
pub fn denied_message(actions: &Value, read_only: bool, command: Option<&str>) -> String {
    let seen = command.map_or_else(|| cut(&actions.to_string(), 200), str::to_string);
    if read_only {
        format!(
            "tidak ada keluaran karena perintah yang bukan baca-saja ditolak ({seen}). Jangan menjalankan kode atau tes, cukup baca file dan jawab dengan JSON"
        )
    } else {
        format!(
            "tidak ada keluaran karena perintah di luar daftar izin ditolak ({seen}). Jangan ulangi perintah itu: hanya perintah verifikasi proyek dan git baca-saja yang boleh. Cek git status dan git diff, lanjutkan pekerjaanmu tanpa menghapus yang sudah ada, lalu jawab dengan JSON"
        )
    }
}

fn invalid(e: impl std::fmt::Display) -> AgentError {
    AgentError::Invalid(format!("keluaran bukan JSON yang bisa dibaca: {e}"))
}

fn text_of(v: &Value) -> String {
    v.as_str().map_or_else(
        || if v.is_null() { String::new() } else { v.to_string() },
        str::to_string,
    )
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => true,
    }
}

/// Ambil JSON jawaban dari keluaran agen.
///
/// # Errors
/// Agen melaporkan galat, perintahnya ditolak, atau keluarannya bukan JSON.
pub fn parse(agent: &str, out: &str, out_file: &Path, read_only: bool) -> Result<Value, AgentError> {
    if agent == "codex" {
        let text = fs::read_to_string(out_file).map_err(invalid)?;
        return serde_json::from_str(&text).map_err(invalid);
    }
    let env: Value = serde_json::from_str(out).map_err(invalid)?;
    let structured = env.get("structured_output").filter(|v| !v.is_null()).cloned();
    if agent == "claude" {
        if truthy(&env["is_error"]) {
            let result = text_of(&env["result"]);
            return Err(AgentError::Failure {
                kind: runner::kind_of(&result).into(),
                detail: cut(&result, 300),
            });
        }
        if let Some(data) = structured {
            return Ok(data);
        }
        let result = env
            .get("result")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("result tidak ada"))?;
        return serde_json::from_str(result).map_err(invalid);
    }
    if env["status"] != "SUCCESS" {
        let detail = if truthy(&env["error"]) {
            text_of(&env["error"])
        } else {
            text_of(&env["status"])
        };
        return Err(AgentError::Failure {
            kind: runner::kind_of(&detail).into(),
            detail: cut(&detail, 300),
        });
    }
    if let Some(data) = structured {
        return Ok(data);
    }
    if !truthy(&env["response"]) && truthy(&env["denied_actions"]) {
        let mut log = out_file.as_os_str().to_owned();
        log.push(".agy.log");
        let cmd = denied_command(Path::new(&log));
        return Err(AgentError::Denied(denied_message(
            &env["denied_actions"],
            read_only,
            cmd.as_deref(),
        )));
    }
    let response = env
        .get("response")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("response tidak ada"))?;
    serde_json::from_str(response).map_err(invalid)
}

/// Pemakaian token dari keluaran agen; `{}` kalau tidak dilaporkan.
#[must_use]
pub fn usage_of(agent: &str, out: &str) -> Value {
    if agent == "codex" {
        // `--json`: satu event per baris; pemakaian ada di tiap `turn.completed`.
        let (mut i, mut o, mut c, mut seen) = (0, 0, 0, false);
        for e in out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if e["type"] == "turn.completed" {
                let n = |k: &str| e["usage"][k].as_i64().unwrap_or(0);
                (i, o, c, seen) = (
                    i + n("input_tokens"),
                    o + n("output_tokens"),
                    c + n("cached_input_tokens"),
                    true,
                );
            }
        }
        return if seen {
            json!({"in": i, "out": o, "cache_read": c})
        } else {
            json!({})
        };
    }
    let Ok(env) = serde_json::from_str::<Value>(out) else {
        return json!({});
    };
    let u = &env["usage"];
    let n = |k: &str| u[k].as_i64().unwrap_or(0);
    match agent {
        "claude" => {
            let cost = (env["total_cost_usd"].as_f64().unwrap_or(0.0) * 10_000.0).round() / 10_000.0;
            json!({
                "in": n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens"),
                "out": n("output_tokens"),
                "cost_usd": cost,
                "turns": env["num_turns"],
                "cache_read": n("cache_read_input_tokens"),
            })
        }
        "agy" => json!({"in": n("input_tokens"), "out": n("output_tokens") + n("thinking_tokens")}),
        _ => json!({}),
    }
}

/// Pesan galat dari event `--json` codex; baris bukan JSON dibiarkan, event lain dibuang.
fn codex_errors(out: &str) -> String {
    out.lines()
        .filter_map(|l| match serde_json::from_str::<Value>(l) {
            Ok(e) => e["message"]
                .as_str()
                .or_else(|| e["error"]["message"].as_str())
                .filter(|_| matches!(e["type"].as_str(), Some("error" | "turn.failed")))
                .map(str::to_string),
            Err(_) => Some(l.to_string()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn first_line(o: &Output) -> String {
    let text = o.text();
    let t = text.trim();
    if t.is_empty() {
        format!("exit {}", o.code)
    } else {
        cut(t.lines().next().unwrap_or_default(), 300)
    }
}

/// Jalankan agen, baca keluarannya, dan cocokkan dengan skemanya.
///
/// # Errors
/// Lihat [`AgentError`].
pub async fn invoke(
    cfg: &Config,
    call: &Call<'_>,
    env: &Env,
    sandbox: &[String],
) -> Result<(Value, Output, Value), AgentError> {
    let timeout = cfg.roles[call.role].timeout;
    let schema_name = call.schema_name.unwrap_or_else(|| schema_of(cfg, call.role));
    // Di dalam sandbox folder run baca-saja, jadi keluaran ditulis ke folder sementara lalu dibaca dari sana.
    let tmp = if sandbox.is_empty() {
        None
    } else {
        Some(
            tempfile::Builder::new()
                .prefix("tim-ai-output-")
                .tempdir_in("/tmp")
                .map_err(|e| AgentError::Invalid(e.to_string()))?,
        )
    };
    let output: PathBuf = match &tmp {
        Some(d) => d.path().join(call.out_file.file_name().unwrap_or_default()),
        None => call.out_file.to_path_buf(),
    };
    let local = Call {
        out_file: &output,
        schema_name: Some(schema_name),
        ..call.clone()
    };
    let (argv, stdin) = build(cfg, &local, timeout).map_err(|e| AgentError::Invalid(e.to_string()))?;
    let argv = if sandbox.is_empty() {
        argv
    } else {
        sandbox.iter().cloned().chain(["--".into()]).chain(argv).collect()
    };
    let secs = u64::try_from(timeout).unwrap_or(0) + 30;
    let res = runner::run(&argv, call.repo, env, Duration::from_secs(secs), stdin.as_deref()).await;
    if tmp.is_some() && call.agent == "agy" {
        let log = PathBuf::from(format!("{}.agy.log", output.display()));
        if log.is_file() && !log.is_symlink() {
            let _ = fs::copy(&log, format!("{}.agy.log", call.out_file.display()));
        }
    }
    let kind = runner::classify(&res);
    if kind != "ok" {
        let shown = if call.agent == "codex" {
            Output {
                out: codex_errors(&res.out),
                ..res.clone()
            }
        } else {
            res.clone()
        };
        return Err(AgentError::Failure {
            kind: runner::classify(&shown).into(),
            detail: first_line(&shown),
        });
    }
    if tmp.is_some() && output.is_symlink() {
        return Err(AgentError::Invalid("keluaran agen harus berupa berkas biasa".into()));
    }
    let read_only = call.read_only.unwrap_or_else(|| cfg.read_only(call.role));
    let data = parse(call.agent, &res.out, &output, read_only)?;
    let problems = schema::validate(schema_name, &data).map_err(|e| AgentError::Invalid(e.to_string()))?;
    if !problems.is_empty() {
        return Err(AgentError::Invalid(
            problems.iter().take(6).cloned().collect::<Vec<_>>().join("; "),
        ));
    }
    let usage = usage_of(call.agent, &res.out);
    Ok((data, res, usage))
}

fn model(id: &str, name: &str, efforts: &[String]) -> Value {
    json!({"id": id, "name": name, "efforts": efforts})
}

fn last_line(o: &Output) -> String {
    let text = o.text();
    cut(
        text.trim()
            .lines()
            .last()
            .map_or_else(|| format!("exit {}", o.code), str::to_string)
            .as_str(),
        200,
    )
}

/// Daftar model yang diterima CLI agen: `{"models": [...], "source": str, "error": str|null}`.
pub async fn catalog_of(cfg: &Config, agent: &str) -> Value {
    let all = || EFFORTS.iter().map(|e| (*e).to_string()).collect::<Vec<_>>();
    match agent {
        "claude" => json!({
            "models": CLAUDE_ALIASES.iter().map(|(a, n)| model(a, &format!("{n} (versi terbaru)"), &all())).collect::<Vec<_>>(),
            "source": "alias dari claude --help (CLI tidak punya perintah daftar model)",
            "error": null,
        }),
        "agy" => {
            let mut argv = cfg.command("agy");
            argv.push("models".into());
            let res = runner::run(
                &argv,
                &paths::home(),
                &runner::clean_env(cfg),
                Duration::from_secs(45),
                None,
            )
            .await;
            let models: Vec<Value> = res
                .out
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .filter(|(id, _)| !id.trim().is_empty())
                .map(|(id, name)| {
                    let id = id.trim();
                    let efforts = if model_has_effort(Some(id)) { Vec::new() } else { all() };
                    model(id, name.split('\t').next().unwrap_or_default().trim(), &efforts)
                })
                .collect();
            let error = if models.is_empty() {
                Value::from(last_line(&res))
            } else {
                Value::Null
            };
            json!({"models": models, "source": "agy models", "error": error})
        }
        "codex" => {
            let mut argv = cfg.command("codex");
            argv.extend(["debug".into(), "models".into()]);
            let res = runner::run(
                &argv,
                &paths::home(),
                &runner::clean_env(cfg),
                Duration::from_secs(45),
                None,
            )
            .await;
            let parsed: Option<Vec<Value>> = serde_json::from_str::<Value>(&res.out)
                .ok()
                .and_then(|v| v["models"].as_array().cloned());
            let Some(mut items) = parsed else {
                return json!({"models": [], "source": "codex debug models", "error": last_line(&res)});
            };
            items.sort_by_key(|m| m["priority"].as_i64().unwrap_or(999));
            let models: Vec<Value> = items
                .iter()
                .filter(|m| m["visibility"].as_str().unwrap_or("list") == "list")
                .filter_map(|m| {
                    let slug = m["slug"].as_str()?;
                    let name = m["display_name"].as_str().filter(|s| !s.is_empty()).unwrap_or(slug);
                    let efforts: Vec<String> = m["supported_reasoning_levels"]
                        .as_array()
                        .map(|xs| {
                            xs.iter()
                                .filter_map(|e| e["effort"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(model(slug, name, &efforts))
                })
                .collect();
            let error = if models.is_empty() {
                Value::from("daftar kosong")
            } else {
                Value::Null
            };
            json!({"models": models, "source": "codex debug models", "error": error})
        }
        _ => json!({"models": [], "source": "", "error": null}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::config_in;
    use serde_json::json;
    use std::fs;

    fn with_plain_agents(cfg: &mut Config) {
        for a in ["claude", "codex", "agy"] {
            cfg.agents.insert(a.into(), vec![a.into()]);
        }
    }

    fn argv(cfg: &Config, agent: &str, role: &str, verify: &[String], out: &Path) -> Vec<String> {
        let call = Call {
            agent,
            role,
            repo: Path::new("/repo"),
            prompt: "PROMPT",
            out_file: out,
            verify,
            model: None,
            dirs: &[],
            schema_name: None,
            read_only: None,
        };
        build(cfg, &call, 60).unwrap().0
    }

    fn setup() -> (tempfile::TempDir, Config) {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut cfg = config_in(tmp.path(), "");
        with_plain_agents(&mut cfg);
        (tmp, cfg)
    }

    fn after<'a>(a: &'a [String], flag: &str) -> &'a str {
        &a[a.iter().position(|x| x == flag).unwrap() + 1]
    }

    fn allow_rules(a: &[String]) -> Vec<String> {
        let v: Value = serde_json::from_str(after(a, "--settings")).unwrap();
        v["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn claude_implementer_is_narrow_and_blocks_vault_and_commit() {
        let (tmp, cfg) = setup();
        let a = argv(
            &cfg,
            "claude",
            "implementer",
            &["npm run lint".into()],
            &tmp.path().join("o.json"),
        );
        for want in [
            "--permission-prompts",
            "none",
            "project,local",
            "Bash(npm run lint*)",
            "Bash(git commit*)",
            "--strict-mcp-config",
        ] {
            assert!(a.contains(&want.to_string()), "{want}");
        }
        assert!(a.contains(&format!("Edit(/{}/**)", cfg.vault.display())));
        assert!(!a.contains(&"--dangerously-skip-permissions".to_string()));
    }

    #[test]
    fn claude_read_only_has_no_write_tools() {
        let (tmp, cfg) = setup();
        let a = argv(&cfg, "claude", "tech_lead", &[], &tmp.path().join("o.json"));
        assert_eq!(after(&a, "--tools"), "Read,Grep,Glob");
        assert!(a.contains(&"--strict-mcp-config".to_string()));
    }

    #[test]
    fn codex_sandbox_by_role() {
        let (tmp, cfg) = setup();
        let o = tmp.path().join("o.json");
        assert_eq!(after(&argv(&cfg, "codex", "tech_lead", &[], &o), "-s"), "read-only");
        let w = argv(&cfg, "codex", "implementer", &[], &o);
        assert_eq!(after(&w, "-s"), "workspace-write");
        assert!(!w.contains(&"danger-full-access".to_string()));
        assert_eq!(w.last().unwrap(), "-");
    }

    #[test]
    fn agy_writer_and_reader_permissions() {
        let (tmp, cfg) = setup();
        let o = tmp.path().join("o.json");
        let w = argv(&cfg, "agy", "implementer", &["npm run lint".into()], &o);
        assert_eq!(after(&w, "--mode"), "accept-edits");
        assert!(w.contains(&"--sandbox".to_string()));
        let allow = allow_rules(&w);
        assert!(allow.contains(&"command(npm run lint)".into()));
        for danger in ["git commit", "git push", "git checkout", "rm"] {
            assert!(!allow.iter().any(|r| r.contains(danger)), "{danger}");
        }
        let extra = argv(
            &cfg,
            "agy",
            "implementer",
            &["npm run lint".into(), "npm run format:check".into()],
            &o,
        );
        assert!(allow_rules(&extra).contains(&"command(npm run format:check)".into()));
        assert_eq!(after(&w, "--log-file"), format!("{}.agy.log", o.display()));
        let r = argv(&cfg, "agy", "tech_lead", &[], &o);
        assert_eq!(after(&r, "--mode"), "plan");
        let allow = allow_rules(&r);
        assert!(allow.contains(&"command(ls)".into()));
        for danger in ["python", "rm", "sed", "git commit", "git checkout", "find", "npm"] {
            assert!(!allow.iter().any(|x| x.contains(danger)), "{danger}");
        }
    }

    #[test]
    fn agy_effort_flag_only_without_effort_in_model_name() {
        assert!(model_has_effort(Some("gemini-4-neon-high")));
        assert!(model_has_effort(Some("gemini-4-hydrogen-xhigh")));
        assert!(!model_has_effort(Some("gemini-pro-orchestrator")));
        assert!(!model_has_effort(None));
        let (tmp, mut cfg) = setup();
        let o = tmp.path().join("o.json");
        let role = cfg.roles.get_mut("implementer").unwrap();
        role.models.insert("agy".into(), "gemini-4-neon-high".into());
        role.efforts.insert("agy".into(), "medium".into());
        let a = argv(&cfg, "agy", "implementer", &[], &o);
        assert_eq!(after(&a, "--model"), "gemini-4-neon-high");
        assert!(!a.contains(&"--effort".to_string()));
        cfg.roles
            .get_mut("implementer")
            .unwrap()
            .models
            .insert("agy".into(), "gemini-pro-orchestrator".into());
        assert_eq!(after(&argv(&cfg, "agy", "implementer", &[], &o), "--effort"), "medium");
    }

    #[test]
    fn denied_command_is_read_from_agy_log() {
        let tmp = tempfile::TempDir::new().unwrap();
        let log = tmp.path().join("x.agy.log");
        fs::write(&log, "I1201 runner.go:961] reason=\"Step 36 runs a routine local formatter check command (`npm run format:check`), which\"\nI1201 Print mode: soft-denying\n").unwrap();
        assert_eq!(denied_command(&log).as_deref(), Some("npm run format:check"));
        assert_eq!(denied_command(&tmp.path().join("tidak-ada.log")), None);
        fs::write(&log, "tidak ada baris langkah\n").unwrap();
        assert_eq!(denied_command(&log), None);
        fs::write(&log, "reason=\"Step 2 executes `npm run format:check`, which falls\"\n").unwrap();
        assert_eq!(denied_command(&log).as_deref(), Some("npm run format:check"));
        let msg = denied_message(
            &json!([{"action": "command", "display_name": "Bash"}]),
            false,
            Some("npm run format:check"),
        );
        assert!(msg.contains("npm run format:check") && !msg.contains("display_name"));
    }

    #[test]
    fn denied_hint_differs_for_read_only_and_writer() {
        let env = json!({"status": "SUCCESS", "response": "", "denied_actions": [{"action": "command", "command": "npm run format:check"}]}).to_string();
        let msg = |ro| match parse("agy", &env, Path::new("/tidak/ada.json"), ro) {
            Err(AgentError::Denied(m)) => m,
            other => panic!("{other:?}"),
        };
        assert!(msg(true).contains("npm run format:check") && msg(true).contains("cukup baca file"));
        let w = msg(false);
        assert!(!w.contains("cukup baca file") && w.contains("daftar izin") && w.contains("git status"));
    }

    fn script(dir: &Path, body: &Value) -> crate::runner::Env {
        let sf = dir.join("script.json");
        fs::write(&sf, body.to_string()).unwrap();
        let mut env: crate::runner::Env = std::env::vars().collect();
        env.push(("FAKE_SCRIPT".into(), sf.to_string_lossy().into_owned()));
        env.push(("FAKE_STATE".into(), dir.join("fake").to_string_lossy().into_owned()));
        env
    }

    #[tokio::test]
    async fn invoke_parses_each_agent_and_classifies_failures() {
        let tmp = tempfile::TempDir::new().unwrap();
        let cfg = config_in(tmp.path(), "");
        let ok = json!({"verdict": "approve", "summary": "bagus", "findings": []});
        let env = script(
            tmp.path(),
            &json!({"codex:tech_lead": [{"json": ok}, {"fail": "limit"}], "agy:tech_lead": [{"fail": "limit"}], "claude:tech_lead": [{"raw": "bukan json"}]}),
        );
        let out = tmp.path().join("o.json");
        let mk = |agent| Call {
            agent,
            role: "tech_lead",
            repo: tmp.path(),
            prompt: "[tim-ai:role=tech_lead] tolong review",
            out_file: &out,
            verify: &[],
            model: None,
            dirs: &[],
            schema_name: Some("review"),
            read_only: None,
        };
        let (data, _, usage) = invoke(&cfg, &mk("codex"), &env, &[]).await.unwrap();
        assert_eq!(data, ok);
        assert_eq!(usage, json!({"in": 2000, "out": 40, "cache_read": 1500}));
        match invoke(&cfg, &mk("codex"), &env, &[]).await {
            Err(AgentError::Failure { kind, detail }) => {
                assert_eq!(kind, "limit");
                assert_eq!(detail, "You've hit your usage limit");
            }
            other => panic!("{other:?}"),
        }
        match invoke(&cfg, &mk("agy"), &env, &[]).await {
            Err(AgentError::Failure { kind, .. }) => assert_eq!(kind, "limit"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            invoke(&cfg, &mk("claude"), &env, &[]).await,
            Err(AgentError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn invoke_rejects_schema_violation_and_reports_usage() {
        let tmp = tempfile::TempDir::new().unwrap();
        let cfg = config_in(tmp.path(), "");
        let env = script(
            tmp.path(),
            &json!({"claude:tech_lead": [{"json": {"verdict": "mungkin"}}, {"json": {"verdict": "approve", "summary": "x", "findings": []}}]}),
        );
        let out = tmp.path().join("o.json");
        let call = Call {
            agent: "claude",
            role: "tech_lead",
            repo: tmp.path(),
            prompt: "[tim-ai:role=tech_lead]",
            out_file: &out,
            verify: &[],
            model: None,
            dirs: &[],
            schema_name: Some("review"),
            read_only: None,
        };
        assert!(matches!(
            invoke(&cfg, &call, &env, &[]).await,
            Err(AgentError::Invalid(_))
        ));
        let (_, _, usage) = invoke(&cfg, &call, &env, &[]).await.unwrap();
        assert_eq!(usage["in"], 1000);
        assert_eq!(usage["out"], 50);
    }

    #[tokio::test]
    async fn catalog_from_fake_agents() {
        let tmp = tempfile::TempDir::new().unwrap();
        let cfg = config_in(tmp.path(), "");
        let agy = catalog_of(&cfg, "agy").await;
        assert_eq!(agy["models"][0]["id"], "gem-a");
        let codex = catalog_of(&cfg, "codex").await;
        assert_eq!(codex["models"].as_array().unwrap().len(), 1);
        assert_eq!(codex["models"][0]["efforts"], json!(["low", "high"]));
        assert_eq!(catalog_of(&cfg, "claude").await["models"].as_array().unwrap().len(), 4);
    }
}
