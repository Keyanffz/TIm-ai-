//! Tahap kerja: implementasi oleh tim PM, QA, verifikasi, dan review Tech Lead.

use std::path::Path;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::plan::{focus_note, planning_roles, planning_vars, revise_planning};
use super::{CallOpts, Run, add_finding, check_quotes, heavier, s_of, stop, strs};
use crate::error::Status;
use crate::{audit, contract, events, gitutil, runner, say, team};

fn p(path: &Path) -> Value {
    json!(path.display().to_string())
}

pub fn revision_note_round(run: &Run, kind: &str, n: i64) -> String {
    if n == 0 {
        return String::new();
    }
    if kind == "implementer" {
        return format!(
            "\nIni putaran revisi {n}. Perbaiki hanya temuan di {} dan kegagalan di {}. Jangan menambah cakupan.\n",
            run.path("review.json").display(),
            run.path("verify.log").display()
        );
    }
    format!(
        "\nIni putaran revisi {n}. Pastikan tiap temuan di review sebelumnya ({}) sudah beres.\n",
        run.path(&format!("review-r{}.json", n - 1)).display()
    )
}

pub fn revision_note(run: &Run, kind: &str) -> String {
    let n = run.round();
    let note = s_of(&run.s(), "note");
    if kind == "implementer" && !note.is_empty() {
        return format!(
            "\nCatatan dari pemilik repo (wajib diikuti): {note}\n{}",
            revision_note_round(run, kind, n)
        );
    }
    revision_note_round(run, kind, n)
}

pub fn contract_note(run: &Run) -> String {
    let path = run.path("contract.json");
    if path.exists() {
        format!(
            "Baca {}. Untuk komponenmu, cocokkan method dan path pada source. Tulis manifest setiap binding di path manifest yang disepakati. Gunakan format {{\"endpoints\": [{{\"method\", \"path\", \"request\", \"response\"}}]}} dengan empat properti per endpoint dan tipe sesuai kontrak. Manifest harus berasal dari implementasi. Tambahkan tes yang menjalankan kode untuk membuktikan kontrak.",
            path.display()
        )
    } else {
        "(fitur ini tidak punya kontrak API)".into()
    }
}

/// Tulis `decisions.md` dari keputusan pemilik dan PM; kembalikan path-nya atau "(tidak ada)".
pub(crate) fn decisions_path(run: &Run) -> anyhow::Result<Value> {
    let mut lines: Vec<String> = run
        .get("decisions")
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|d| {
            format!(
                "- {}\n  Jawaban ({}): {} (dasar: {})",
                s_of(d, "question"),
                s_of(d, "decision"),
                s_of(d, "answer"),
                s_of(d, "basis")
            )
        })
        .collect();
    if !s_of(&run.s(), "team_pm").is_empty() {
        let board = events::read_json(&run.path("team.json")).unwrap_or_default();
        lines.extend(team::decisions(&board).iter().map(|m| {
            format!(
                "- {} ke {}: {} (alasan: {})",
                s_of(m, "from"),
                s_of(m, "to"),
                s_of(m, "after"),
                s_of(m, "reason")
            )
        }));
    }
    if lines.is_empty() {
        return Ok(json!("(tidak ada)"));
    }
    std::fs::write(
        run.path("decisions.md"),
        format!("# Keputusan selama pengerjaan\n\n{}\n", lines.join("\n")),
    )?;
    Ok(p(&run.path("decisions.md")))
}

/// Simpan catatan Key dari `resume --note`.
pub fn add_note(run: &Run, text: &str) {
    let mut s = run.s();
    s["note"] = json!(text);
    super::push(
        &mut s["decisions"],
        json!({"question": "Catatan pemilik repo", "answer": text, "decision": "pemilik", "basis": "tim-ai resume --note"}),
    );
}

pub(crate) fn ask_human(run: &Run, questions: &[Value], why: &str) -> String {
    let lines: Vec<String> = questions
        .iter()
        .map(|q| {
            let opts = strs(&q["options"]);
            let suffix = if opts.is_empty() {
                String::new()
            } else {
                format!(" (opsi: {})", opts.join("; "))
            };
            format!("- {}{suffix}", s_of(q, "question"))
        })
        .collect();
    format!(
        "{why} Jawab dengan: tim-ai resume {} --note \"jawabanmu\"\n{}",
        run.id(),
        lines.join("\n")
    )
}

/// # Errors
/// `decisions.md` tidak bisa ditulis.
pub fn implement_vars(run: &Run, component: &str, repo: &Path, revision: &str) -> anyhow::Result<Map<String, Value>> {
    let verify = run.verify_cmds(Some(repo)).join(", ");
    let mut m = Map::new();
    m.insert("feature".into(), run.get("feature"));
    m.insert("repo".into(), p(repo));
    m.insert("plan".into(), p(&run.path("plan.json")));
    m.insert("context".into(), p(&run.path("context.md")));
    m.insert(
        "verify".into(),
        json!(if verify.is_empty() {
            "(tidak ada yang dikonfigurasi)".to_string()
        } else {
            verify
        }),
    );
    m.insert("revision".into(), json!(revision));
    m.insert("decisions".into(), decisions_path(run)?);
    m.insert("contract".into(), json!(contract_note(run)));
    m.insert(
        "component".into(),
        json!(if component.is_empty() {
            String::new()
        } else {
            format!("Komponenmu: {component}. Kerjakan bagian {component} di repo ini.")
        }),
    );
    m.insert("team_instruction".into(), json!(""));
    Ok(m)
}

async fn save_audit_baselines(run: &Run) -> anyhow::Result<()> {
    for (component, repo) in run.work_repos() {
        let cmds = run.audit_cmds(&repo);
        let baseline = run.repo_artifact("audit-baseline.json", &component);
        if !cmds.is_empty() && !baseline.exists() {
            let name = repo.file_name().unwrap_or_default().to_string_lossy();
            run.ev(
                "info",
                json!({"message": format!("baseline audit {name}: {} cek sebelum ada perubahan", cmds.len())}),
            )?;
            let base = audit::baseline(&cmds, &repo, &runner::clean_env(&run.cfg), run.cfg.audit_timeout).await;
            let map: Map<String, Value> = base
                .into_iter()
                .map(|(k, r)| (k, json!({"code": r.code, "out": r.out, "seconds": r.seconds})))
                .collect();
            events::write_json(&baseline, &map)?;
        }
    }
    Ok(())
}

pub(super) async fn stage_implement(run: &Arc<Run>) -> anyhow::Result<()> {
    let rnd = run.round();
    let target = s_of(&run.s(), "revision_target");
    if planning_roles(run).contains(&target) && run.get("planning_revision").as_i64() != Some(rnd) {
        revise_planning(run, &target, rnd).await?;
    }
    let writers = run.writers()?;
    save_audit_baselines(run).await?;
    let active: IndexMap<String, (String, std::path::PathBuf)> = match writers.get(&target) {
        Some(w) => IndexMap::from([(target.clone(), w.clone())]),
        None => writers.clone(),
    };
    let waiting = team::Team::new(run, active, &writers).work().await?;
    if !waiting.is_empty() {
        return Err(stop(
            Status::WaitingDecision,
            ask_human(
                run,
                &waiting,
                "PM perlu keputusanmu untuk melanjutkan tugas yang tertahan.",
            ),
        ));
    }
    run.next_stage()
}

pub(super) async fn stage_qa(run: &Arc<Run>) -> anyhow::Result<()> {
    if let Some(role) = run.roles_of("qa").first().cloned() {
        let rnd = run.round();
        let mut reports = Map::new();
        for (component, repo) in run.work_repos() {
            let previous = run.repo_artifact("qa.json", &component);
            let report = run.repo_artifact(&format!("qa-r{rnd}.json"), &component);
            let data = if let Some(d) = events::read_json(&report) {
                d
            } else {
                let note = s_of(&run.s(), "note");
                let mut vars = planning_vars(run, &(revision_note_round(run, "implementer", rnd) + &note));
                let verify = run.verify_cmds(Some(&repo)).join(", ");
                vars.insert("plan".into(), p(&run.path("plan.json")));
                vars.insert("repo".into(), p(&repo));
                vars.insert("implement".into(), p(&run.repo_artifact("implement.json", &component)));
                vars.insert(
                    "verify".into(),
                    json!(if verify.is_empty() {
                        "(tidak ada yang dikonfigurasi)".to_string()
                    } else {
                        verify
                    }),
                );
                vars.insert(
                    "previous".into(),
                    if previous.exists() {
                        p(&previous)
                    } else {
                        json!("(belum ada)")
                    },
                );
                vars.insert("decisions".into(), decisions_path(run)?);
                vars.insert(
                    "contract".into(),
                    if run.path("contract.json").exists() {
                        p(&run.path("contract.json"))
                    } else {
                        json!("(tidak diperlukan)")
                    },
                );
                vars.insert(
                    "component".into(),
                    json!(if component.is_empty() {
                        String::new()
                    } else {
                        format!("Komponenmu: {component}. Kerjakan tes di repo ini.")
                    }),
                );
                let tag = if component.is_empty() {
                    rnd.to_string()
                } else {
                    format!("{rnd}-{component}")
                };
                let (data, agent) = run.call(&role, &tag, vars, CallOpts::default()).await?;
                events::write_json(&report, &data)?;
                let file = report.file_name().map(|f| f.to_string_lossy().into_owned());
                run.ev("handoff", json!({"frm": format!("{role} ({agent})"), "to": "orchestrator", "file": file, "note": data["summary"]}))?;
                data
            };
            events::write_json(&previous, &data)?;
            reports.insert(component, data);
        }
        run.update(|s| {
            if let Some(m) = s.as_object_mut() {
                m.remove("note");
            }
        })?;
        if !run.repos.is_empty() {
            let summary = reports
                .iter()
                .map(|(c, d)| format!("{c}: {}", s_of(d, "summary")))
                .collect::<Vec<_>>()
                .join(" | ");
            let tests: Vec<Value> = reports
                .iter()
                .flat_map(|(c, d)| {
                    d["tests"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |mut t| {
                            t["component"] = json!(c);
                            t
                        })
                })
                .collect();
            events::write_json(
                &run.path("qa.json"),
                &json!({"summary": summary, "tests": tests, "components": reports}),
            )?;
        }
    }
    run.next_stage()
}

pub(super) async fn stage_verify(run: &Arc<Run>) -> anyhow::Result<()> {
    if let Some(qa) = run.roles_of("qa").first()
        && !s_of(&run.s(), "team_pm").is_empty()
        && run.path("qa.json").exists()
    {
        run.ev(
            "team_message",
            json!({"frm": qa, "to": "@verify", "action": "validate", "file": "qa.json"}),
        )?;
    }
    run_verify(run, None).await?;
    run.next_stage()
}

/// Jalankan perintah verifikasi, cek database dari catatan stack, dan cek kontrak API.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run_verify(run: &Run, label: Option<&str>) -> anyhow::Result<()> {
    let rnd = run.round();
    let env = runner::clean_env(&run.cfg);
    let title = if label == Some("audit") {
        "Verifikasi setelah perbaikan audit".to_string()
    } else if rnd == 0 {
        "Verifikasi implementasi awal".to_string()
    } else {
        format!("Verifikasi setelah perbaikan dari review ronde {rnd}")
    };
    let n = run.begin(
        &title,
        &json!({"role": "orkestrator", "round": rnd, "back": rnd > 0 && label != Some("audit")}),
    )?;
    let mut database_failed = 0;
    let (mut lines, mut db_lines) = (Vec::<String>::new(), Vec::<String>::new());
    let mut results = Map::new();
    for (component, repo) in run.work_repos() {
        let (mut repo_lines, mut repo_db, mut failed) = (Vec::new(), Vec::new(), 0);
        let commands = run.verify_cmds(Some(&repo));
        let mut database = Vec::new();
        for c in audit::stack_commands(&run.cfg.vault, &repo, audit::Kind::Database) {
            if !database.contains(&c) {
                database.push(c);
            }
        }
        for (is_db, group) in [(false, &commands), (true, &database)] {
            for command in group {
                let name = if component.is_empty() {
                    command.clone()
                } else {
                    format!("{component}: {command}")
                };
                run.ev(
                    "verify_start",
                    json!({"n": n, "cmd": name, "repo": repo.display().to_string()}),
                )?;
                let result = audit::run_cmd(command, &repo, &env, run.cfg.verify_timeout).await;
                let ok = result.code == 0;
                failed += usize::from(!ok);
                if is_db {
                    database_failed += usize::from(!ok);
                }
                let tail: String = {
                    let c = result.out.chars().count();
                    result.out.chars().skip(c.saturating_sub(3000)).collect()
                };
                let entry = format!("### {name}\nexit {}\n{tail}\n", result.code);
                if is_db {
                    repo_db.push(entry);
                } else {
                    repo_lines.push(entry);
                }
                run.ev(
                    "verify_end",
                    json!({"n": n, "cmd": name, "code": result.code, "repo": repo.display().to_string()}),
                )?;
            }
        }
        let mut all = commands.clone();
        all.extend(database.clone());
        results.insert(repo.display().to_string(), json!({"failed": failed, "commands": all}));
        repo_lines.extend(repo_db.iter().cloned());
        if repo_lines.is_empty() {
            repo_lines.push(format!(
                "Tidak ada perintah verifikasi yang dikonfigurasi untuk {}.\n",
                repo.display()
            ));
        }
        if !component.is_empty() {
            std::fs::write(run.repo_artifact("verify.log", &component), repo_lines.join("\n"))?;
            lines.push(format!("## {component} ({})\n", repo.display()));
        }
        lines.extend(repo_lines);
        db_lines.extend(repo_db);
    }
    if !db_lines.is_empty() {
        std::fs::write(run.path("database.log"), db_lines.join("\n"))?;
    }
    let api = events::read_json(&run.path("contract.json"));
    let contract_failed = if let Some(api) = &api {
        let endpoints = api["endpoints"].as_array().cloned().unwrap_or_default();
        let repos: std::collections::HashMap<String, std::path::PathBuf> = if run.repos.is_empty() {
            endpoints
                .iter()
                .flat_map(|e| e["bindings"].as_array().cloned().unwrap_or_default())
                .map(|b| (s_of(&b, "component"), run.repo.clone()))
                .collect()
        } else {
            run.repos.iter().map(|(c, p)| (c.clone(), p.clone())).collect()
        };
        let reports = contract::check(&endpoints, &repos);
        events::write_json(&run.path("contract-check.json"), &reports)?;
        lines.extend(reports.iter().map(|r| {
            format!(
                "### Kontrak API {}\n{}: {}\n",
                s_of(r, "binding"),
                s_of(r, "status"),
                s_of(r, "detail")
            )
        }));
        reports.iter().filter(|r| r["status"] == "fail").count()
    } else {
        0
    };
    let text = lines.join("\n");
    std::fs::write(run.path("verify.log"), &text)?;
    std::fs::write(
        run.path(&format!(
            "verify-{}.log",
            label.map_or_else(|| format!("r{rnd}"), str::to_string)
        )),
        &text,
    )?;
    let failed: u64 = results.values().filter_map(|r| r["failed"].as_u64()).sum::<u64>() + contract_failed as u64;
    let ran = api.is_some()
        || results
            .values()
            .any(|r| r["commands"].as_array().is_some_and(|c| !c.is_empty()));
    run.update(|s| {
        s["database_failed"] = json!(database_failed);
        s["contract_failed"] = json!(contract_failed);
        s["verify_repos_result"] = Value::Object(results);
        s["verify_failed"] = json!(failed);
    })?;
    let label_txt = label.map_or_else(String::new, |l| format!(" ({l})"));
    let verdict = if !ran {
        "tidak ada perintah".to_string()
    } else if failed == 0 {
        "lulus".into()
    } else {
        format!("{failed} cek gagal")
    };
    say(&format!("Verifikasi{label_txt}: {verdict}"));
    Ok(())
}

/// Simpan diff tiap repo kerja ke folder run.
pub(crate) fn record_diffs(run: &Run) -> anyhow::Result<IndexMap<String, String>> {
    let mut diffs = IndexMap::new();
    let mut combined = Vec::new();
    for (component, repo) in run.work_repos() {
        let diff = gitutil::diff_all(&repo)?;
        if !component.is_empty() {
            std::fs::write(run.repo_artifact("diff.patch", &component), &diff)?;
            combined.push(format!("=== {component}: {} ===\n{diff}", repo.display()));
        }
        diffs.insert(component, diff);
    }
    let text = if run.repos.is_empty() {
        diffs.get("").cloned().unwrap_or_default()
    } else {
        combined.join("\n")
    };
    std::fs::write(run.path("diff.patch"), text)?;
    Ok(diffs)
}

/// Rencana untuk satu komponen: `affected_files` berawalan `komponen/` saja, tanpa awalan.
pub(crate) fn repo_plan(run: &Run, component: &str) -> Option<Value> {
    let mut plan = events::read_json(&run.path("plan.json"))?;
    if !component.is_empty() {
        let prefix = format!("{component}/");
        plan["affected_files"] = json!(
            strs(&plan["affected_files"])
                .iter()
                .filter_map(|f| f.strip_prefix(&prefix))
                .collect::<Vec<_>>()
        );
    }
    Some(plan)
}

pub(super) fn lead(run: &Run) -> String {
    run.roles_of("tech_lead").first().cloned().unwrap_or_default()
}

#[allow(clippy::too_many_lines)]
pub(super) async fn stage_review(run: &Arc<Run>) -> anyhow::Result<()> {
    let rnd = run.round();
    let mode = s_of(&run.s(), "mode");
    let team_pm = !s_of(&run.s(), "team_pm").is_empty();
    let diffs = record_diffs(run)?;
    let lead = lead(run);
    let lines: usize = diffs.values().map(|d| d.lines().count()).sum();
    run.ev(
        "handoff",
        json!({"frm": "orchestrator", "to": lead, "file": "diff.patch", "note": format!("{lines} baris diff")}),
    )?;
    if team_pm && run.path("verify.log").exists() {
        run.ev(
            "team_message",
            json!({"frm": "@verify", "to": lead, "action": "validate", "file": "verify.log"}),
        )?;
    }
    let mut extra_files = Vec::new();
    for (component, diff) in &diffs {
        for f in audit::outside_plan(repo_plan(run, component).as_ref(), diff) {
            extra_files.push(if component.is_empty() {
                f
            } else {
                format!("{component}/{f}")
            });
        }
    }
    let mut base = Map::new();
    base.insert(
        "outside_plan".into(),
        json!(if extra_files.is_empty() {
            "(tidak ada)".to_string()
        } else {
            extra_files.join(", ")
        }),
    );
    base.insert("feature".into(), run.get("feature"));
    base.insert("repo".into(), p(&run.repo));
    base.insert(
        "plan".into(),
        if run.path("plan.json").exists() {
            p(&run.path("plan.json"))
        } else {
            json!("(tidak ada, tinjau perubahan apa adanya)")
        },
    );
    base.insert(
        "implement".into(),
        if run.path("implement.json").exists() {
            p(&run.path("implement.json"))
        } else {
            json!("(tidak ada)")
        },
    );
    base.insert("diff".into(), p(&run.path("diff.patch")));
    base.insert("verify_log".into(), p(&run.path("verify.log")));
    base.insert("context".into(), p(&run.path("context.md")));
    base.insert("revision".into(), json!(revision_note(run, "reviewer")));
    base.insert("decisions".into(), decisions_path(run)?);
    base.insert(
        "repo_scope".into(),
        json!(if run.repos.is_empty() {
            String::new()
        } else {
            format!(
                "Repo komponen:\n{}\nSebut berkas temuan sebagai komponen/path, misalnya mobile/lib/api.dart.",
                run.repo_list()
            )
        }),
    );
    let extras = run.roles_of("reviewer");
    let note = "Nilai perubahan hanya dari sudut ini. Masalah di luar fokus sudah ditangani reviewer utama.\n";
    let qa_report = run.path("qa.json");
    let qa = events::read_json(&qa_report);
    let qa_roles: Vec<String> = if qa.is_some() {
        run.roles_of("qa").into_iter().take(1).collect()
    } else {
        Vec::new()
    };
    let writer_roles: Vec<String> = if mode == "run" {
        run.writers()?.keys().cloned().collect()
    } else {
        Vec::new()
    };
    let mut targets = writer_roles.clone();
    targets.extend(planning_roles(run));
    targets.extend(qa_roles.clone());
    let design_review = run.path(&format!("design-review-r{rnd}.json"));
    let mut design = events::read_json(&design_review);
    if let (true, Some(designer), None) = (
        run.path("desain.json").exists(),
        run.roles_of("designer").first().cloned(),
        &design,
    ) {
        let mut vars = base.clone();
        vars.insert(
            "focus".into(),
            json!(format!(
                "Review alur layar, responsivitas, aksesibilitas, serta keadaan kosong, memuat dan gagal sesuai {}.\n",
                run.path("desain.json").display()
            )),
        );
        let opts = CallOpts {
            prompt_kind: Some("reviewer".into()),
            schema_name: Some("review".into()),
            ..CallOpts::default()
        };
        let (result, agent) = run.call(&designer, &format!("{rnd}design"), vars, opts).await?;
        let d = json!({"role": designer, "agent": agent, "result": result});
        events::write_json(&design_review, &d)?;
        events::write_json(&run.path("design-review.json"), &d["result"])?;
        if team_pm {
            let file = design_review.file_name().map(|f| f.to_string_lossy().into_owned());
            run.ev(
                "team_message",
                json!({"frm": designer, "to": lead, "action": "validate", "file": file}),
            )?;
        }
        design = Some(d);
    }
    base.insert("targets".into(), json!(targets.join(", ")));
    base.insert(
        "design_review".into(),
        if design.is_some() {
            p(&design_review)
        } else {
            json!("(tidak diperlukan)")
        },
    );
    base.insert(
        "qa".into(),
        if qa.is_some() {
            p(&qa_report)
        } else {
            json!("(tidak dijalankan)")
        },
    );
    let mut calls = vec![(lead.clone(), rnd.to_string(), {
        let mut v = base.clone();
        v.insert("focus".into(), json!(""));
        v
    })];
    for r in &extras {
        let mut v = base.clone();
        v.insert("focus".into(), json!(focus_note(run, r) + note));
        calls.push((r.clone(), rnd.to_string(), v));
    }
    let mut results = run.call_many(calls).await?;
    if let Some(d) = &design {
        results.push((s_of(d, "role"), d["result"].clone(), s_of(d, "agent")));
    }
    let agent = results[0].2.clone();
    let used = run.get("used");
    let impl_agents: Vec<String> = used
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|u| writer_roles.contains(&s_of(u, "role")))
        .map(|u| s_of(u, "agent"))
        .collect();
    let mut data = results[0].1.clone();
    let mut findings: Vec<Value> = data["findings"].as_array().cloned().unwrap_or_default();
    let mut verdict = s_of(&data, "verdict");
    let mut summary = s_of(&data, "summary");
    for (role, extra, ag) in &results {
        let report = match &design {
            Some(d) if *role == s_of(d, "role") => design_review
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _ => run.output_file(role, &rnd.to_string(), ag),
        };
        run.ev("handoff", json!({"frm": format!("{role} ({ag})"), "to": "orchestrator", "file": report, "note": format!("{}: {}", s_of(extra, "verdict"), s_of(extra, "summary"))}))?;
        let count = extra["findings"].as_array().map_or(0, Vec::len);
        say(&format!(
            "Review {role} ({ag}): {}, {count} temuan. {}",
            s_of(extra, "verdict"),
            s_of(extra, "summary")
        ));
        if *role == lead {
            continue;
        }
        for f in extra["findings"].as_array().cloned().unwrap_or_default() {
            let mut f = f;
            f["reason"] = json!(format!("[{role}] {}", s_of(&f, "reason")));
            add_finding(&mut findings, &f);
        }
        verdict = heavier(&verdict, &s_of(extra, "verdict")).to_string();
        summary += &format!(" | {role}: {}", s_of(extra, "summary"));
    }
    let marked = if run.repos.is_empty() {
        check_quotes(&run.repo, &mut findings, diffs.get("").map_or("", String::as_str))
    } else {
        let mut marked = 0;
        for finding in &mut findings {
            let file = s_of(finding, "file");
            let (component, rest) = file.split_once('/').unwrap_or((file.as_str(), ""));
            let Some(diff) = diffs.get(component) else {
                if finding["severity"] != "minor" {
                    finding["reason"] = json!(format!("[repo temuan tidak dikenali] {}", s_of(finding, "reason")));
                    marked += 1;
                }
                continue;
            };
            let mut ev = vec![finding.clone()];
            ev[0]["file"] = json!(rest);
            marked += check_quotes(&run.repos[component], &mut ev, diff);
            finding["reason"] = ev[0]["reason"].clone();
        }
        marked
    };
    if marked > 0 {
        run.ev("info", json!({"message": format!("{marked} temuan blocker atau major tanpa kutipan yang cocok dengan kode (ditandai, severity tidak diubah)")}))?;
        say(&format!(
            "Catatan: {marked} temuan blocker atau major tanpa kutipan yang cocok dengan kode; ditandai di review.json."
        ));
    }
    let default = if writer_roles.len() == 1 {
        writer_roles[0].clone()
    } else {
        String::new()
    };
    let design_target = design
        .as_ref()
        .filter(|d| d["result"]["verdict"] == "revise")
        .map(|d| s_of(d, "role"));
    let mut target = s_of(&data, "revision_target");
    if target.is_empty() {
        target = design_target.unwrap_or(default);
    }
    if verdict == "revise" && mode == "run" && !targets.contains(&target) {
        verdict = "blocked".into();
        summary += &format!(" | Tujuan revisi tidak aktif: {target}");
    }
    let qa_failed = qa.as_ref().is_some_and(|q| {
        q["tests"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t["status"] == "fail"))
    });
    let checks_failed =
        run.get("contract_failed").as_i64().unwrap_or(0) > 0 || run.get("database_failed").as_i64().unwrap_or(0) > 0;
    if verdict == "approve" && (qa_failed || checks_failed) {
        verdict = "blocked".into();
        summary += " | Cek QA, kontrak, atau database masih gagal. Baca laporan terkait.";
    }
    data["findings"] = json!(findings);
    data["verdict"] = json!(verdict);
    data["summary"] = json!(summary);
    data["revision_target"] = json!(if verdict == "revise" {
        target.clone()
    } else {
        String::new()
    });
    events::write_json(&run.path(&format!("review-r{rnd}.json")), &data)?;
    events::write_json(&run.path("review.json"), &data)?;
    run.update(|s| s["reviewer_same_as_implementer"] = json!(impl_agents.contains(&agent)))?;
    if verdict == "approve" || mode == "review" {
        let outcome = match verdict.as_str() {
            "approve" => "done",
            "revise" => "needs_attention",
            _ => "blocked",
        };
        run.update(|s| s["outcome"] = json!(outcome))?;
        return run.next_stage();
    }
    if verdict == "blocked" {
        run.update(|s| s["outcome"] = json!("blocked"))?;
        return run.next_stage();
    }
    if rnd >= run.cfg.max_rounds {
        run.update(|s| s["outcome"] = json!("needs_attention"))?;
        return run.next_stage();
    }
    run.update(|s| {
        s["round"] = json!(rnd + 1);
        s["revision_target"] = json!(target);
    })?;
    run.ev(
        "handoff",
        json!({"frm": lead, "to": target, "file": "review.json", "note": "revisi"}),
    )?;
    run.set_stage(if qa_roles.contains(&target) { "qa" } else { "implement" })
}
