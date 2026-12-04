//! Tahap akhir: audit (deterministik, lalu LLM bila perlu), ringkasan, laporan PM, dan catatan vault.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::plan::{focus_note, skill_text};
use super::work::{decisions_path, lead, record_diffs, repo_plan, run_verify};
use super::{CallOpts, Run, check_quotes, heavier, s_of, stop, strs};
use crate::audit::{self, Check};
use crate::error::Status;
use crate::{config, events, gitutil, runner, say, team, vault};

fn p(path: &Path) -> Value {
    json!(path.display().to_string())
}

async fn audit_checks(
    run: &Run,
    cmds: &[String],
    component: &str,
    repo: &Path,
) -> anyhow::Result<(Vec<Check>, Vec<String>)> {
    let base_json = events::read_json(&run.repo_artifact("audit-baseline.json", component)).unwrap_or_default();
    let base: std::collections::HashMap<String, audit::CmdResult> = base_json
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    let code = v["code"].as_i64().and_then(|c| i32::try_from(c).ok()).unwrap_or(0);
                    (
                        k.clone(),
                        audit::CmdResult {
                            code,
                            out: s_of(v, "out"),
                            seconds: v["seconds"].as_f64().unwrap_or(0.0),
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let env = runner::clean_env(&run.cfg);
    let diff = gitutil::diff_all(repo)?;
    let fallback =
        json!({"failed": run.get("verify_failed").as_u64().unwrap_or(0), "commands": run.verify_cmds(Some(repo))});
    let verify = run
        .get("verify_repos_result")
        .get(repo.display().to_string())
        .cloned()
        .unwrap_or(fallback);
    let failed = usize::try_from(verify["failed"].as_u64().unwrap_or(0)).unwrap_or(0);
    let mut checks = audit::universal(
        &diff,
        repo_plan(run, component).as_ref(),
        failed,
        &strs(&verify["commands"]),
    );
    let reasons = audit::sensitive(&diff);
    let evidence = if reasons.is_empty() {
        "tidak ada berkas atau pola kode sensitif di perubahan".to_string()
    } else {
        let more = if reasons.len() > 6 {
            format!(" (+{} lagi)", reasons.len() - 6)
        } else {
            String::new()
        };
        format!(
            "{}{more}",
            reasons.iter().take(6).cloned().collect::<Vec<_>>().join("; ")
        )
    };
    checks.push(Check {
        id: "sensitive".into(),
        title: "Perubahan tidak menyentuh area keamanan".into(),
        kind: "universal".into(),
        status: if reasons.is_empty() { "pass" } else { "warn" }.into(),
        evidence,
    });
    for c in cmds {
        checks.push(audit::command_check(c, repo, &env, run.cfg.audit_timeout, Some(&base)).await);
    }
    Ok((checks, reasons))
}

fn count(checks: &[Check], status: &str) -> usize {
    checks.iter().filter(|c| c.status == status).count()
}

fn write_audit(run: &Run, out: &Value, component: &str) -> anyhow::Result<()> {
    events::write_json(&run.repo_artifact("audit.json", component), out)?;
    let checks: Vec<Check> = serde_json::from_value(out["checks"].clone()).unwrap_or_default();
    let criteria = out["criteria"].as_array().cloned().unwrap_or_default();
    let mut md = audit::to_md("Laporan audit", &checks, &criteria, &s_of(out, "summary"));
    let sec = &out["security"];
    md += "\n## Pemeriksaan keamanan oleh AI\n\n";
    if sec["ran"] == true {
        for r in sec["results"].as_array().cloned().unwrap_or_default() {
            md += &format!(
                "- {} ({}): {}. {}\n",
                s_of(&r, "role"),
                s_of(&r, "agent"),
                s_of(&r, "verdict"),
                s_of(&r, "summary")
            );
        }
        let found: String = out["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter(|f| s_of(f, "reason").starts_with("[keamanan]"))
            .map(|f| {
                format!(
                    "- [{}] {}:{}: {}\n",
                    s_of(f, "severity"),
                    s_of(f, "file"),
                    f["line"],
                    s_of(f, "reason")
                )
            })
            .collect();
        md += if found.is_empty() {
            "- tidak ada temuan\n"
        } else {
            &found
        };
    } else {
        let reasons = strs(&sec["reasons"]);
        let why = if reasons.is_empty() {
            ": perubahan tidak menyentuh area keamanan".to_string()
        } else {
            format!(": {}", reasons.iter().take(4).cloned().collect::<Vec<_>>().join("; "))
        };
        md += &format!("Tidak dijalankan{why}.\n");
    }
    if let Some(after) = out["checks_after"].as_array().filter(|a| !a.is_empty()) {
        let after: Vec<Check> = serde_json::from_value(json!(after)).unwrap_or_default();
        md += &format!("\n{}", audit::to_md("Setelah perbaikan audit", &after, &[], ""));
    }
    std::fs::write(run.repo_artifact("audit-report.md", component), md)?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn audit_repo(run: &Arc<Run>, component: &str, repo: &Path) -> anyhow::Result<String> {
    let cmds = run.audit_cmds(repo);
    let tag = if component.is_empty() {
        "0".to_string()
    } else {
        format!("0-{component}")
    };
    let title = if component.is_empty() {
        "Audit otomatis (cek universal dan cek stack)".to_string()
    } else {
        format!("Audit otomatis: {component}")
    };
    let report = run.repo_artifact("audit-report.md", component);
    run.begin(
        &title,
        &json!({"role": "orkestrator", "round": run.round(), "back": false}),
    )?;
    let file = report.file_name().map(|f| f.to_string_lossy().into_owned());
    run.ev("handoff", json!({"frm": "orchestrator", "to": "audit", "file": file, "note": format!("cek otomatis: universal + {} cek stack", cmds.len())}))?;
    let (checks, reasons) = audit_checks(run, &cmds, component, repo).await?;
    let (pass, fail, warn, lama, skip) = (
        count(&checks, "pass"),
        count(&checks, "fail"),
        count(&checks, "warn"),
        count(&checks, "lama"),
        count(&checks, "skip"),
    );
    say(&format!(
        "Audit otomatis: {pass} lulus, {fail} gagal, {warn} perlu dilihat, {lama} masalah lama, {skip} dilewati"
    ));
    let summary = if fail > 0 || warn > 0 {
        format!("{fail} cek gagal, {warn} perlu dilihat.")
    } else {
        "Semua cek otomatis lulus.".into()
    };
    let mut out = json!({
        "verdict": if fail > 0 { "revise" } else { "approve" }, "summary": summary,
        "findings": audit::to_findings(&checks), "audits": [], "checks": checks, "criteria": [],
        "security": {"ran": false, "reasons": reasons, "results": []},
    });
    write_audit(run, &out, component)?;
    let (auditors, guards) = (run.roles_of("auditor"), run.roles_of("security"));
    let smode = run.cfg.security_mode(repo).to_string();
    let run_security = !guards.is_empty() && (smode == "always" || (smode == "auto" && !reasons.is_empty()));
    let run_auditor =
        !auditors.is_empty() && (run.cfg.audit_llm == "always" || (run.cfg.audit_llm == "auto" && fail > 0));
    if run_auditor || run_security {
        let diff_now = gitutil::diff_all(repo)?;
        let diff_file = run.repo_artifact("diff.patch", component);
        std::fs::write(&diff_file, &diff_now)?;
        let rules: String = std::fs::read_to_string(run.cfg.vault.join("_Umum/Aturan Umum.md"))
            .map_or_else(|_| "(tidak ada)".into(), |t| t.chars().take(6000).collect());
        let mut base = Map::new();
        base.insert("feature".into(), run.get("feature"));
        base.insert("repo".into(), p(repo));
        base.insert("plan".into(), p(&run.path("plan.json")));
        base.insert("implement".into(), p(&run.repo_artifact("implement.json", component)));
        base.insert("diff".into(), p(&diff_file));
        base.insert("report".into(), p(&report));
        base.insert("context".into(), p(&run.path("context.md")));
        base.insert("decisions".into(), decisions_path(run)?);
        let mut calls = Vec::new();
        if run_auditor {
            for r in &auditors {
                let mut v = base.clone();
                v.insert("rules".into(), json!(rules));
                v.insert("focus".into(), json!(focus_note(run, r)));
                calls.push((r.clone(), tag.clone(), v));
            }
        }
        if run_security {
            let full = run.get("full_security") == true;
            let skill = if full {
                skill_text(run, "security")
            } else {
                "(mode hemat: panduan lengkap tidak dimuat, pakai daftar periksa di atas. Untuk pemeriksaan lengkap jalankan sendiri: tim-ai audit --ai --lengkap)".into()
            };
            let why = if reasons.is_empty() {
                "dijalankan paksa, tidak ada alasan terdeteksi".to_string()
            } else {
                reasons.join("; ")
            };
            for r in &guards {
                let mut v = base.clone();
                v.insert("reasons".into(), json!(why));
                v.insert("skill".into(), json!(skill));
                v.insert("focus".into(), json!(focus_note(run, r)));
                calls.push((r.clone(), tag.clone(), v));
            }
        }
        for (role, mut d, ag) in run.call_many(calls).await? {
            run.ev("handoff", json!({"frm": format!("{role} ({ag})"), "to": "orchestrator", "file": run.output_file(&role, &tag, &ag), "note": format!("{}: {}", s_of(&d, "verdict"), s_of(&d, "summary"))}))?;
            let n_findings = d["findings"].as_array().map_or(0, Vec::len);
            if run.cfg.kind(&role) == "security" {
                say(&format!(
                    "Keamanan {role} ({ag}): {}, {n_findings} temuan. {}",
                    s_of(&d, "verdict"),
                    s_of(&d, "summary")
                ));
                out["security"]["ran"] = json!(true);
                super::push(
                    &mut out["security"]["results"],
                    json!({"role": role, "agent": ag, "verdict": d["verdict"], "summary": d["summary"]}),
                );
                let mut findings = d["findings"].as_array().cloned().unwrap_or_default();
                check_quotes(repo, &mut findings, &diff_now);
                let blocker = findings.iter().any(|f| f["severity"] == "blocker");
                for mut f in findings {
                    f["reason"] = json!(format!("[keamanan] {}", s_of(&f, "reason")));
                    super::push(&mut out["findings"], f);
                }
                let v = if blocker {
                    "blocked".to_string()
                } else {
                    s_of(&d, "verdict")
                };
                out["verdict"] = json!(heavier(&s_of(&out, "verdict"), &v));
            } else {
                let n_criteria = d["criteria"].as_array().map_or(0, Vec::len);
                say(&format!(
                    "Audit {role} ({ag}): {}, {n_criteria} kriteria, {n_findings} temuan. {}",
                    s_of(&d, "verdict"),
                    s_of(&d, "summary")
                ));
                super::push(
                    &mut out["audits"],
                    json!({"role": role, "agent": ag, "verdict": d["verdict"], "summary": d["summary"]}),
                );
                for mut f in d["findings"].as_array_mut().map(std::mem::take).unwrap_or_default() {
                    f["reason"] = json!(format!("[{role}] {}", s_of(&f, "reason")));
                    super::push(&mut out["findings"], f);
                }
                for c in d["criteria"].as_array().cloned().unwrap_or_default() {
                    super::push(&mut out["criteria"], c);
                }
                out["verdict"] = json!(heavier(&s_of(&out, "verdict"), &s_of(&d, "verdict")));
            }
            let current = s_of(&out, "summary");
            out["summary"] = json!(if current.starts_with("Semua") || current.starts_with("0 cek") {
                s_of(&d, "summary")
            } else {
                format!("{current} | {}", s_of(&d, "summary"))
            });
        }
        write_audit(run, &out, component)?;
    }
    let verdict = s_of(&out, "verdict");
    if verdict == "approve" {
        return Ok("done".into());
    }
    let fixers = run.roles_of("fixer");
    if verdict == "blocked" || fixers.is_empty() || run.get("mode") == "audit" {
        return Ok(if verdict == "blocked" {
            "blocked"
        } else {
            "needs_attention"
        }
        .into());
    }
    let audit_file = run.repo_artifact("audit.json", component);
    let file = audit_file.file_name().map(|f| f.to_string_lossy().into_owned());
    run.ev(
        "handoff",
        json!({"frm": "audit", "to": fixers[0], "file": file, "note": "temuan audit diperbaiki oleh peran perbaikan"}),
    )?;
    let mut verify = run.verify_cmds(Some(repo));
    verify.extend(cmds.iter().cloned());
    let mut vars = Map::new();
    vars.insert("feature".into(), run.get("feature"));
    vars.insert("repo".into(), p(repo));
    vars.insert("plan".into(), p(&run.path("plan.json")));
    vars.insert("audit".into(), p(&audit_file));
    vars.insert("context".into(), p(&run.path("context.md")));
    vars.insert(
        "verify".into(),
        json!(if verify.is_empty() {
            "(tidak ada yang dikonfigurasi)".to_string()
        } else {
            verify.join(", ")
        }),
    );
    vars.insert("decisions".into(), decisions_path(run)?);
    let (data, agent) = run.call(&fixers[0], &tag, vars, CallOpts::default()).await?;
    events::write_json(&run.repo_artifact("audit-fix.json", component), &data)?;
    run.update(|s| {
        s["audit_fix"] =
            json!({"agent": agent, "role": fixers[0], "summary": data["summary"], "unfinished": data["unfinished"]});
    })?;
    say(&format!("Perbaikan audit ({agent}): {}", s_of(&data, "summary")));
    run_verify(run, Some("audit")).await?;
    record_diffs(run)?;
    let (after, _) = audit_checks(run, &cmds, component, repo).await?;
    say(&format!(
        "Audit setelah perbaikan: {} lulus, {} gagal, {} perlu dilihat",
        count(&after, "pass"),
        count(&after, "fail"),
        count(&after, "warn")
    ));
    let failed_after = count(&after, "fail");
    out["checks_after"] = json!(after);
    write_audit(run, &out, component)?;
    let unfinished = data["unfinished"].as_array().is_some_and(|u| !u.is_empty());
    Ok(if failed_after == 0 && !unfinished {
        "done"
    } else {
        "needs_attention"
    }
    .into())
}

pub(super) async fn stage_audit(run: &Arc<Run>) -> anyhow::Result<()> {
    if run.get("outcome") != "done" {
        return run.next_stage();
    }
    if !s_of(&run.s(), "team_pm").is_empty() {
        run.ev(
            "team_message",
            json!({"frm": lead(run), "to": "@audit", "action": "validate", "file": "review.json"}),
        )?;
    }
    for (component, repo) in run.work_repos() {
        if run.get("audit_outcomes").get(&component).is_none() {
            let outcome = audit_repo(run, &component, &repo).await?;
            run.update(|s| s["audit_outcomes"][&component] = json!(outcome))?;
        }
    }
    let results: Map<String, Value> = run.get("audit_outcomes").as_object().cloned().unwrap_or_default();
    if !run.repos.is_empty() {
        let reports: Map<String, Value> = results
            .keys()
            .map(|c| {
                (
                    c.clone(),
                    events::read_json(&run.repo_artifact("audit.json", c)).unwrap_or_default(),
                )
            })
            .collect();
        let verdict = reports.values().fold("approve".to_string(), |acc, d| {
            heavier(&acc, &s_of(d, "verdict")).to_string()
        });
        let summary = reports
            .iter()
            .map(|(c, d)| format!("{c}: {}", s_of(d, "summary")))
            .collect::<Vec<_>>()
            .join(" | ");
        let mut merged = json!({"verdict": verdict, "summary": summary, "components": reports});
        for key in ["audits", "findings", "checks", "criteria", "checks_after"] {
            let items: Vec<Value> = reports
                .iter()
                .flat_map(|(c, d)| {
                    d[key]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |mut e| {
                            e["component"] = json!(c);
                            e
                        })
                })
                .collect();
            merged[key] = json!(items);
        }
        merged["security"] = json!({
            "ran": reports.values().any(|d| d["security"]["ran"] == true),
            "reasons": reports.iter().flat_map(|(c, d)| strs(&d["security"]["reasons"]).into_iter().map(move |r| format!("{c}: {r}"))).collect::<Vec<_>>(),
            "results": reports.iter().flat_map(|(c, d)| d["security"]["results"].as_array().cloned().unwrap_or_default().into_iter().map(move |mut r| {
                r["role"] = json!(format!("{c}/{}", s_of(&r, "role")));
                r
            })).collect::<Vec<_>>(),
        });
        write_audit(run, &merged, "")?;
    }
    let order = ["done", "needs_attention", "blocked"];
    let mut outcome = results
        .values()
        .filter_map(Value::as_str)
        .max_by_key(|o| order.iter().position(|x| x == o).unwrap_or(0))
        .unwrap_or("done")
        .to_string();
    if outcome == "done" && run.get("contract_failed").as_i64().unwrap_or(0) > 0 {
        outcome = "needs_attention".into();
    }
    run.update(|s| s["outcome"] = json!(outcome))?;
    run.next_stage()
}

fn used_by(s: &Value, role: &str) -> String {
    let mut agents: Vec<String> = Vec::new();
    for u in s["used"].as_array().cloned().unwrap_or_default() {
        let a = s_of(&u, "agent");
        if s_of(&u, "role") == role && !agents.contains(&a) {
            agents.push(a);
        }
    }
    if agents.is_empty() {
        "-".into()
    } else {
        agents.join(", ")
    }
}

/// Butir ringkasan run untuk `summary.md` dan laporan PM.
#[allow(clippy::too_many_lines)]
fn summary(run: &Run) -> Vec<String> {
    let s = run.s().clone();
    let plan = events::read_json(&run.path("plan.json"));
    let rev = events::read_json(&run.path("review.json"));
    let outcome = s["outcome"].as_str().unwrap_or("done");
    let mut bullets = vec![format!(
        "Run {} ({}): status {outcome}, {} ronde revisi",
        s_of(&s, "id"),
        s_of(&s, "mode"),
        s["round"]
    )];
    if let Some(p) = &plan {
        let pm = run.roles_of("product").first().cloned().unwrap_or_default();
        bullets.push(format!("Rencana ({}): {}", used_by(&s, &pm), s_of(p, "summary")));
    }
    if let Some(crit) = events::read_json(&run.path("critique.json")) {
        let parts: Vec<String> = crit["critiques"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|c| {
                format!(
                    "{} ({}) {}, {} poin",
                    s_of(c, "role"),
                    s_of(c, "agent"),
                    s_of(c, "verdict"),
                    c["points"].as_array().map_or(0, Vec::len)
                )
            })
            .collect();
        bullets.push(format!(
            "Kritik rencana: {} kali direvisi; {}",
            s["plan_round"].as_i64().unwrap_or(0),
            parts.join("; ")
        ));
    }
    if let Some(imp) = events::read_json(&run.path("implement.json")) {
        let mut roles: Vec<String> = Vec::new();
        for u in s["used"].as_array().cloned().unwrap_or_default() {
            let r = s_of(&u, "role");
            let kind = run.cfg.roles.get(&r).map_or("", |_| run.cfg.kind(&r));
            if (r == config::IMPLEMENTER || config::COMPONENTS.contains(&kind)) && !roles.contains(&r) {
                roles.push(r);
            }
        }
        let mut who: Vec<String> = Vec::new();
        for r in &roles {
            let u = used_by(&s, r);
            if !who.contains(&u) {
                who.push(u);
            }
        }
        let who = if who.is_empty() {
            "-".to_string()
        } else {
            who.join(", ")
        };
        bullets.push(format!("Implementasi ({who}): {}", s_of(&imp, "summary")));
        let unfinished = strs(&imp["unfinished"]);
        if !unfinished.is_empty() {
            bullets.push(format!("Belum selesai: {}", unfinished.join("; ")));
        }
    }
    if run.path("verify.log").exists() {
        let ran = s["verify_repos_result"].as_object().is_some_and(|m| {
            m.values()
                .any(|r| r["commands"].as_array().is_some_and(|c| !c.is_empty()))
        }) || run.path("contract-check.json").exists();
        let failed = s["verify_failed"].as_i64().unwrap_or(0);
        let text = if !ran && run.verify_cmds(None).is_empty() {
            "tidak ada perintah".to_string()
        } else if failed == 0 {
            "lulus".into()
        } else {
            format!("{failed} gagal")
        };
        bullets.push(format!("Verifikasi: {text}"));
    }
    if let Some(qa) = events::read_json(&run.path("qa.json")) {
        let tests = qa["tests"].as_array().cloned().unwrap_or_default();
        let failed = tests.iter().filter(|t| t["status"] == "fail").count();
        bullets.push(format!(
            "QA: {failed} dari {} hasil tes gagal. {}",
            tests.len(),
            s_of(&qa, "summary")
        ));
    }
    for d in s["decisions"].as_array().cloned().unwrap_or_default() {
        bullets.push(format!(
            "Keputusan ({}): {} -> {} (dasar: {})",
            s_of(&d, "decision"),
            s_of(&d, "question"),
            s_of(&d, "answer"),
            s_of(&d, "basis")
        ));
    }
    if !s_of(&s, "team_pm").is_empty() {
        for m in team::decisions(&events::read_json(&run.path("team.json")).unwrap_or_default()) {
            bullets.push(format!(
                "Keputusan {} untuk {}: {} (alasan: {})",
                s_of(&m, "from"),
                s_of(&m, "to"),
                s_of(&m, "after"),
                s_of(&m, "reason")
            ));
        }
    }
    let spent: Vec<String> = s["usage"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(a, u)| {
                    let (i, o) = (u["in"].as_f64().unwrap_or(0.0), u["out"].as_f64().unwrap_or(0.0));
                    #[allow(clippy::cast_possible_truncation)]
                    let tokens = if i > 0.0 || o > 0.0 {
                        format!(
                            ", {}k masuk/{}k keluar",
                            (i / 1000.0).floor() as i64,
                            (o / 1000.0).floor() as i64
                        )
                    } else {
                        ", token tidak dilaporkan".into()
                    };
                    format!("{a} {}x{tokens}", u["calls"])
                })
                .collect()
        })
        .unwrap_or_default();
    if !spent.is_empty() {
        bullets.push(format!("Pemakaian: {}", spent.join("; ")));
    }
    if let Some(rev) = &rev {
        let n = rev["findings"].as_array().map_or(0, Vec::len);
        bullets.push(format!(
            "Review ({}): {}, {n} temuan. {}",
            used_by(&s, &lead(run)),
            s_of(rev, "verdict"),
            s_of(rev, "summary")
        ));
        if s["reviewer_same_as_implementer"] == true {
            bullets.push("Catatan: reviewer memakai agen yang sama dengan implementer".into());
        }
    }
    if let Some(aud) = events::read_json(&run.path("audit.json")) {
        let checks: Vec<Check> = serde_json::from_value(aud["checks"].clone()).unwrap_or_default();
        bullets.push(format!(
            "Audit otomatis: {} lulus, {} gagal, {} perlu dilihat, {} masalah lama, {} dilewati",
            count(&checks, "pass"),
            count(&checks, "fail"),
            count(&checks, "warn"),
            count(&checks, "lama"),
            count(&checks, "skip")
        ));
        let sec = &aud["security"];
        let results = sec["results"].as_array().cloned().unwrap_or_default();
        if sec["ran"] == true {
            let who = results
                .iter()
                .map(|r| format!("{} {}", s_of(r, "role"), s_of(r, "agent")))
                .collect::<Vec<_>>()
                .join(", ");
            let verdicts = results
                .iter()
                .map(|r| s_of(r, "verdict"))
                .collect::<Vec<_>>()
                .join(", ");
            let n = aud["findings"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|f| s_of(f, "reason").starts_with("[keamanan]"))
                .count();
            bullets.push(format!("Keamanan AI ({who}): {verdicts}, {n} temuan"));
        } else if sec["reasons"].as_array().is_some_and(|r| !r.is_empty()) {
            bullets.push("Keamanan AI tidak dijalankan walau area sensitif tersentuh (tidak ada peran keamanan atau security_ai = never)".into());
        }
        if let Some(audits) = aud["audits"].as_array().filter(|a| !a.is_empty()) {
            let who = audits
                .iter()
                .map(|a| format!("{} {}", s_of(a, "role"), s_of(a, "agent")))
                .collect::<Vec<_>>()
                .join(", ");
            let n = aud["findings"].as_array().map_or(0, Vec::len);
            bullets.push(format!(
                "Audit LLM ({who}): {}, {n} temuan. {}",
                s_of(&aud, "verdict"),
                s_of(&aud, "summary")
            ));
        }
        if let Some(f) = s.get("audit_fix").filter(|f| f.is_object()) {
            let unfinished = strs(&f["unfinished"]);
            let rest = if unfinished.is_empty() {
                String::new()
            } else {
                format!(" Belum: {}", unfinished.join("; "))
            };
            bullets.push(format!(
                "Perbaikan audit ({}): {}{rest}",
                s_of(f, "agent"),
                s_of(f, "summary")
            ));
        }
    }
    bullets
}

/// `files_changed` dari `implement.json` (satu implementer atau `components` milik tim), maksimal 15 nama.
fn changed_files(imp: &Value) -> Option<String> {
    let mut files: Vec<String> = strs(&imp["files_changed"]);
    if let Some(parts) = imp["components"].as_object() {
        files.extend(parts.values().flat_map(|d| strs(&d["files_changed"])));
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return None;
    }
    let more = files.len().saturating_sub(15);
    let mut text = files.into_iter().take(15).collect::<Vec<_>>().join(", ");
    if more > 0 {
        text += &format!(" (+{more} lainnya)");
    }
    Some(text)
}

/// Catatan mulai atau selesai PM di log proyek Second Brain (sekali per fase).
///
/// # Errors
/// `Stop(waiting_decision)` kalau log tidak bisa ditulis.
pub(super) fn pm_journal(run: &Run, phase: &str, bullets: &[String]) -> anyhow::Result<()> {
    if run.get("pm_journal").get(phase).is_some() {
        return Ok(());
    }
    let fail = |e: &dyn std::fmt::Display| {
        stop(
            Status::WaitingDecision,
            format!(
                "Catatan {phase} PM belum tersimpan di Second Brain: {e}. Lanjutkan run setelah jalur log bisa ditulis."
            ),
        )
    };
    let root = run.cfg.vault.canonicalize().unwrap_or_else(|_| run.cfg.vault.clone());
    let Some(main) = vault::find_project(&root, &run.repo) else {
        return run.ev("info", json!({"message": format!("Catatan {phase} PM disimpan di berkas run. Repo belum terdaftar di Second Brain.")}));
    };
    let log = vault::log_path(&main, None);
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if real(&main) != main || (log.exists() && real(&log) != log) {
        return Err(fail(&"catatan proyek atau log mengarah ke lokasi lain"));
    }
    let lines: Vec<String> = bullets
        .iter()
        .filter(|b| !b.trim().is_empty())
        .map(|b| vault::journal_line(b))
        .collect();
    let output =
        vault::write_log(&main, &format!("tim-ai {} {phase} (PM)", run.id()), &lines, true).map_err(|e| fail(&e))?;
    run.update(|s| s["pm_journal"][phase] = json!(output.display().to_string()))?;
    let name = output
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    run.ev(
        "info",
        json!({"message": format!("Catatan {phase} PM ditulis ke {name}.")}),
    )
}

pub(super) async fn stage_summary(run: &Arc<Run>) -> anyhow::Result<()> {
    let mut bullets = summary(run);
    let mut report = None;
    if run.pm_extras || run.path("team.json").exists() {
        report = team::write_report(run, &bullets).await?;
        bullets.push("Laporan PM dan alasan perubahan: pm-report.md".into());
    }
    let body: String = bullets.iter().map(|b| format!("- {b}\n")).collect();
    std::fs::write(run.path("summary.md"), format!("# Ringkasan run\n\n{body}"))?;
    for b in &bullets {
        say(b);
    }
    if run.pm_extras {
        let board = events::read_json(&run.path("team.json")).unwrap_or_default();
        let changes: Vec<String> = team::decisions(&board)
            .iter()
            .filter(|m| !s_of(m, "after").is_empty() && s_of(m, "after") != s_of(m, "before"))
            .map(|m| {
                if s_of(m, "before").is_empty() {
                    format!("Keputusan: {}. Alasan: {}", s_of(m, "after"), s_of(m, "reason"))
                } else {
                    format!(
                        "Perubahan dari {} menjadi {}. Alasan: {}",
                        s_of(m, "before"),
                        s_of(m, "after"),
                        s_of(m, "reason")
                    )
                }
            })
            .collect();
        let report = report.unwrap_or_default();
        let outcome = run.get("outcome").as_str().unwrap_or("done").to_string();
        let mut lines = vec![format!("Status run: {outcome}. {}", s_of(&report, "summary"))];
        lines.extend(strs(&report["results"]).into_iter().take(8));
        lines.extend(changes.into_iter().take(8));
        if let Some(files) = changed_files(&events::read_json(&run.path("implement.json")).unwrap_or_default()) {
            lines.push(format!("Berkas diubah: {files}"));
        }
        lines.extend(
            strs(&report["notes"])
                .into_iter()
                .take(5)
                .map(|i| format!("Untuk run berikutnya: {i}")),
        );
        lines.extend(
            strs(&report["remaining"])
                .into_iter()
                .take(8)
                .map(|i| format!("Masih perlu dicek: {i}")),
        );
        pm_journal(run, "selesai", &lines)?;
    }
    let status = run.get("outcome").as_str().unwrap_or("done").to_string();
    run.update(|s| s["status"] = json!(status))?;
    run.set_stage("done")
}
