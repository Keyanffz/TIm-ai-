//! Tim yang dipimpin PM: pembagian tugas, konsultasi antarperan, gelombang penulis paralel, dan laporan PM.

use std::path::PathBuf;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::config;
use crate::flow::work_api::{contract_note, implement_vars, planning_vars, revision_note, revision_note_round};
use crate::flow::{CallOpts, Run, Validate, push, s_of, strs};
use crate::{events, runner, skills};

/// Pesan keputusan PM atau pemilik di papan tim.
#[must_use]
pub fn decisions(board: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for work in board["rounds"]
        .as_object()
        .map(|m| m.values().cloned().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        for task in work["tasks"]
            .as_object()
            .map(|m| m.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
        {
            for m in task["messages"].as_array().cloned().unwrap_or_default() {
                if m["action"] == "decide" || m["action"] == "owner" {
                    out.push(m);
                }
            }
        }
    }
    out
}

fn p(path: &std::path::Path) -> Value {
    json!(path.display().to_string())
}

pub struct Team<'a> {
    run: &'a Arc<Run>,
    pm: String,
    rnd: String,
    active: IndexMap<String, (String, PathBuf)>,
    repos: IndexMap<String, PathBuf>,
    path: PathBuf,
    board: Value,
    sandbox: Option<Vec<String>>,
}

struct Write {
    role: String,
    tag: String,
    vars: Map<String, Value>,
    opts: CallOpts,
}

impl<'a> Team<'a> {
    #[must_use]
    pub fn new(
        run: &'a Arc<Run>,
        active: IndexMap<String, (String, PathBuf)>,
        writers: &IndexMap<String, (String, PathBuf)>,
    ) -> Self {
        let pm = s_of(&run.s(), "team_pm");
        let mut repos = IndexMap::from([(pm.clone(), run.repo.clone())]);
        for kind in ["architect", "designer", "qa", "tech_lead", "backend", "mobile", "web"] {
            if let Some(first) = run.roles_of(kind).first() {
                let component = config::COMPONENTS.contains(&kind);
                if run.repos.is_empty() || !component || run.repos.contains_key(kind) {
                    repos.insert(
                        first.clone(),
                        run.repos.get(kind).cloned().unwrap_or_else(|| run.repo.clone()),
                    );
                }
            }
        }
        for (role, (_, repo)) in writers {
            repos.insert(role.clone(), repo.clone());
        }
        let path = run.path("team.json");
        let board = events::read_json(&path).unwrap_or_else(|| json!({"pm": pm, "rounds": {}}));
        Self {
            run,
            pm,
            rnd: run.round().to_string(),
            active,
            repos,
            path,
            board,
            sandbox: None,
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        events::write_json(&self.path, &self.board)
    }

    fn task(&mut self, role: &str) -> &mut Value {
        &mut self.board["rounds"][&self.rnd]["tasks"][role]
    }

    fn tasks(&self) -> Map<String, Value> {
        self.board["rounds"][&self.rnd]["tasks"]
            .as_object()
            .cloned()
            .unwrap_or_default()
    }

    async fn call(
        &self,
        role: &str,
        tag: &str,
        kind: &str,
        title: &str,
        mut context: Map<String, Value>,
        opts: CallOpts,
    ) -> anyhow::Result<Option<Value>> {
        let mut vars = planning_vars(self.run, "");
        let repo = context
            .remove("repo")
            .filter(|r| !r.is_null())
            .unwrap_or_else(|| p(&self.repos[role]));
        vars.extend(context);
        vars.insert("repo".into(), repo);
        vars.insert(
            "board".into(),
            if self.path.exists() {
                p(&self.path)
            } else {
                json!("(belum dibuat)")
            },
        );
        let opts = CallOpts {
            prompt_kind: Some(kind.into()),
            schema_name: Some(opts.schema_name.clone().unwrap_or_else(|| kind.into())),
            consultation: true,
            title: Some(title.into()),
            ..opts
        };
        Ok(self.run.call_role(role, tag, vars, opts).await?.map(|(d, _)| d))
    }

    #[allow(clippy::too_many_lines)]
    async fn assign(&mut self) -> anyhow::Result<()> {
        let active: Vec<String> = self.active.keys().cloned().collect();
        let pm_extras = self.run.pm_extras;
        let catalog = self.run.skill_catalog.clone();
        let validate: Validate = Arc::new(move |data: &Value| {
            let list = data["tasks"].as_array().cloned().unwrap_or_default();
            let by_role: IndexMap<String, Value> = list.iter().map(|t| (s_of(t, "role"), t.clone())).collect();
            let mut keys: Vec<&String> = by_role.keys().collect();
            keys.sort();
            let mut want: Vec<&String> = active.iter().collect();
            want.sort();
            if by_role.len() != list.len() || keys != want {
                return vec!["Tiap peran penulis aktif wajib muncul tepat sekali.".into()];
            }
            let mut ready: Vec<String> = Vec::new();
            loop {
                let remaining: Vec<&String> = by_role.keys().filter(|r| !ready.contains(r)).collect();
                if remaining.is_empty() {
                    break;
                }
                let unlocked: Vec<String> = remaining
                    .iter()
                    .filter(|r| strs(&by_role[**r]["depends_on"]).iter().all(|d| ready.contains(d)))
                    .map(|r| (*r).clone())
                    .collect();
                if unlocked.is_empty() {
                    return vec!["Dependensi harus mengarah ke peran aktif dan tidak membentuk putaran.".into()];
                }
                ready.extend(unlocked);
            }
            if !pm_extras {
                return Vec::new();
            }
            by_role
                .values()
                .flat_map(|t| skills::problems(t["skills"].as_array().map_or(&[], Vec::as_slice), &catalog))
                .collect()
        });
        let skill_options = if pm_extras {
            format!(
                "Isi skills untuk tiap tugas dengan id dan reason. Pilih sampai empat skill yang langsung membantu tugas itu. Kosongkan daftar bila tidak perlu.\nKatalog skill:\n{}",
                skills::brief(&self.run.skill_catalog)
            )
        } else {
            String::new()
        };
        let mut ctx = Map::new();
        ctx.insert("skill_options".into(), json!(skill_options));
        ctx.insert("plan".into(), p(&self.run.path("plan.json")));
        ctx.insert(
            "active".into(),
            json!(
                self.active
                    .iter()
                    .map(|(r, (_, repo))| format!("- {r}: {}", repo.display()))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        );
        ctx.insert("revision".into(), json!(revision_note(self.run, "implementer")));
        ctx.insert(
            "review".into(),
            if self.rnd == "0" {
                json!("(belum ada)")
            } else {
                p(&self.run.path("review.json"))
            },
        );
        let contract = self.run.path("contract.json");
        ctx.insert(
            "contract".into(),
            if contract.exists() {
                p(&contract)
            } else {
                json!("(tidak diperlukan)")
            },
        );
        let opts = CallOpts {
            schema_name: pm_extras.then(|| "pm_team_plan".into()),
            validate: Some(validate),
            ..CallOpts::default()
        };
        let data = self
            .call(
                &self.pm.clone(),
                &format!("assign{}", self.rnd),
                "team_plan",
                "PM membagi tugas",
                ctx,
                opts,
            )
            .await?
            .unwrap_or_default();
        let tasks: Map<String, Value> = data["tasks"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut t| {
                t["status"] = json!("ready");
                t["attempt"] = json!(0);
                t["messages"] = json!([]);
                t["questions"] = json!([]);
                (s_of(&t, "role"), t)
            })
            .collect();
        self.board["rounds"][&self.rnd] = json!({"summary": data["summary"], "tasks": tasks});
        self.save()?;
        for t in data["tasks"].as_array().cloned().unwrap_or_default() {
            let file = self.path.file_name().map(|f| f.to_string_lossy().into_owned());
            self.run.ev(
                "team_message",
                json!({"frm": self.pm, "to": t["role"], "action": "assign", "note": t["assignment"], "file": file}),
            )?;
        }
        Ok(())
    }

    fn message(&mut self, role: &str, msg: Value) {
        push(&mut self.task(role)["messages"], msg);
    }

    fn notify(&self, role: &str) -> anyhow::Result<()> {
        let tasks = self.tasks();
        let m = tasks[role]["messages"]
            .as_array()
            .and_then(|a| a.last())
            .cloned()
            .unwrap_or_default();
        let file = self.path.file_name().map(|f| f.to_string_lossy().into_owned());
        self.run.ev(
            "team_message",
            json!({"frm": m["from"], "to": m["to"], "action": m["action"], "note": m["summary"], "file": file}),
        )
    }

    #[allow(clippy::too_many_lines)]
    async fn discuss(&mut self, role: &str) -> anyhow::Result<()> {
        let task = self.tasks()[role].clone();
        let thread = task["thread"].clone();
        let recipient = s_of(&thread, "to");
        let limit = self.run.cfg.max_questions;
        let consultations = thread["consultations"].as_i64().unwrap_or(0);
        let may_ask = consultations + i64::from(recipient != self.pm) < limit;
        let may_add_skills = self.run.pm_extras && recipient == self.pm;
        let return_to = strs(&thread["return_to"]);
        let allowed: Vec<String> = self
            .repos
            .keys()
            .filter(|r| **r != recipient && **r != self.pm && !return_to.contains(r))
            .cloned()
            .collect();
        let pm = self.pm.clone();
        let current_skills = task["skills"].as_array().cloned().unwrap_or_default();
        let catalog = self.run.skill_catalog.clone();
        let to_pm = recipient == pm;
        let validate: Validate = Arc::new(move |data: &Value| {
            let action = s_of(data, "action");
            if action == "ask" {
                if !may_ask || !allowed.contains(&s_of(data, "to")) {
                    return vec!["Pilih rekan aktif yang tersedia, atau jawab dari bukti yang ada.".into()];
                }
            } else if to_pm {
                let ok = matches!(action.as_str(), "decide" | "escalate")
                    && !s_of(data, "reason").trim().is_empty()
                    && !(action == "decide" && s_of(data, "after").trim().is_empty());
                if !ok {
                    return vec![
                        "PM harus memilih decide dengan perubahan dan alasan, atau escalate dengan alasan.".into(),
                    ];
                }
            } else if action != "answer" {
                return vec!["Rekan hanya bisa menjawab atau bertanya ke rekan lain. Sampaikan ketidakpastian dalam jawaban bila perlu.".into()];
            }
            if may_add_skills && data["skills"].as_array().is_some_and(|s| !s.is_empty()) {
                if action != "decide" {
                    return vec!["Tambahkan skill hanya pada keputusan untuk tugas ini.".into()];
                }
                let mut all = current_skills.clone();
                all.extend(data["skills"].as_array().cloned().unwrap_or_default());
                return skills::problems(&all, &catalog);
            }
            Vec::new()
        });
        let skill_options = if may_add_skills {
            let current = task["skills"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|p| s_of(p, "id"))
                .collect::<Vec<_>>();
            format!(
                "Jika permintaan tugas ini membutuhkan skill tambahan, pilih decide dan tulis hanya tambahan pada skills (id dan reason). Isi [] untuk keputusan biasa.\nSkill tugas saat ini: {}\nKatalog skill:\n{}",
                if current.is_empty() {
                    "-".to_string()
                } else {
                    current.join(", ")
                },
                skills::brief(&self.run.skill_catalog)
            )
        } else {
            String::new()
        };
        let mut ctx = Map::new();
        ctx.insert("skill_options".into(), json!(skill_options));
        ctx.insert("pm".into(), json!(self.pm));
        ctx.insert("requester".into(), json!(role));
        ctx.insert("plan".into(), p(&self.run.path("plan.json")));
        ctx.insert(
            "people".into(),
            json!(self.repos.keys().cloned().collect::<Vec<_>>().join(", ")),
        );
        ctx.insert("transcript".into(), json!(task["messages"].to_string()));
        ctx.insert("ask".into(), json!(if may_ask { "boleh" } else { "batas tercapai" }));
        ctx.insert("contract".into(), json!(contract_note(self.run)));
        ctx.insert("task".into(), task["assignment"].clone());
        let qa_roles = self.run.roles_of("qa");
        ctx.insert(
            "repo".into(),
            if qa_roles.contains(&recipient) {
                p(&self.active[role].1)
            } else {
                Value::Null
            },
        );
        let n_messages = task["messages"].as_array().map_or(0, Vec::len);
        let opts = CallOpts {
            schema_name: may_add_skills.then(|| "pm_team_message".into()),
            validate: Some(validate),
            optional: recipient != self.pm,
            ..CallOpts::default()
        };
        let data = self
            .call(&recipient, &format!("team{}-{role}-{n_messages}", self.rnd), "team_message", &format!("{recipient} menanggapi pertanyaan {role}"), ctx, opts)
            .await?
            .unwrap_or_else(|| json!({"action": "answer", "summary": "Rekan ini tidak bisa menjawab. Gunakan bukti yang tersedia atau konsultasikan ke rekan lain."}));
        let action = s_of(&data, "action");
        match action.as_str() {
            "ask" => {
                let to = s_of(&data, "to");
                self.message(
                    role,
                    json!({"from": recipient, "to": to, "action": "ask", "summary": data["summary"]}),
                );
                let t = self.task(role);
                push(&mut t["thread"]["return_to"], json!(recipient));
                t["thread"]["to"] = json!(to);
            }
            "answer" => {
                let t = self.task(role);
                let back = t["thread"]["return_to"].as_array_mut().and_then(Vec::pop);
                let next = back
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| pm.clone());
                t["thread"]["to"] = json!(next);
                self.message(
                    role,
                    json!({"from": recipient, "to": next, "action": "answer", "summary": data["summary"]}),
                );
            }
            _ => {
                self.message(
                    role,
                    json!({"from": pm, "to": role, "action": action, "summary": data["summary"], "before": data["before"], "after": data["after"], "reason": data["reason"]}),
                );
                let t = self.task(role);
                if may_add_skills && let Some(extra) = data["skills"].as_array().filter(|s| !s.is_empty()) {
                    for s in extra {
                        push(&mut t["skills"], s.clone());
                    }
                }
                if let Some(m) = t.as_object_mut() {
                    m.remove("thread");
                }
                if action == "escalate" {
                    t["status"] = json!("waiting");
                    t["waiting"] = json!(format!("{} ({})", s_of(&data, "summary"), s_of(&data, "reason")));
                }
            }
        }
        if recipient != pm {
            let t = self.task(role);
            if t["thread"].is_object() {
                t["thread"]["consultations"] = json!(consultations + 1);
            }
        }
        self.save()?;
        self.notify(role)
    }

    fn start_thread(&mut self, role: &str) -> anyhow::Result<()> {
        let question = {
            let t = self.task(role);
            let q = t["questions"]
                .as_array_mut()
                .filter(|a| !a.is_empty())
                .map(|a| a.remove(0));
            q.unwrap_or_default()
        };
        let mut recipient = s_of(&question, "to");
        if recipient.is_empty() || self.run.cfg.max_questions == 0 {
            recipient.clone_from(&self.pm);
        }
        self.message(role, json!({"from": role, "to": recipient, "action": "ask", "summary": question["question"], "options": question["options"]}));
        self.task(role)["thread"] = json!({"to": recipient, "return_to": [], "consultations": 0});
        self.save()?;
        self.notify(role)
    }

    fn write_tag(&self, role: &str) -> String {
        format!(
            "{}task{}",
            self.rnd,
            self.tasks()[role]["attempt"].as_i64().unwrap_or(0)
        )
    }

    fn prepare_write(&self, role: &str) -> anyhow::Result<Write> {
        let task = self.tasks()[role].clone();
        let (component, repo) = self.active[role].clone();
        let run = self.run;
        let revision = revision_note_round(run, "implementer", run.round());
        let mut instruction = format!(
            "Pembagian kerja PM: {}\nBaca papan kerja {} dan keputusan PM sebelum melanjutkan. Riwayat pesan untuk tugasmu: {}\nUntuk setiap pertanyaan isi juga `to` dengan nama rekan yang bisa membantu ({}) atau string kosong untuk PM. Pakai keputusan tercatat, jangan ajukan ulang pertanyaan yang sudah dijawab.",
            s_of(&task, "assignment"),
            self.path.display(),
            task["messages"],
            self.repos.keys().cloned().collect::<Vec<_>>().join(", ")
        );
        if task["attempt"].as_i64().unwrap_or(0) > 0 {
            instruction += "\nLanjutkan dari perubahan yang sudah ada di repo.";
        }
        if run.pm_extras {
            instruction += "\nKalau panduan tambahan bisa membantu, minta skill ke PM lewat questions. Sebutkan kebutuhanmu agar PM bisa memilih dari katalog.";
        }
        let allowed: Vec<String> = self.repos.keys().filter(|r| r.as_str() != role).cloned().collect();
        let max_q = usize::try_from(run.cfg.max_questions.max(1)).unwrap_or(1);
        let validate: Validate = Arc::new(move |data: &Value| {
            let qs = data["questions"].as_array().cloned().unwrap_or_default();
            if qs.iter().any(|q| {
                let to = s_of(q, "to");
                !to.is_empty() && !allowed.contains(&to)
            }) {
                return vec!["Pertanyaan harus ditujukan ke rekan aktif atau PM.".into()];
            }
            if qs.len() > max_q {
                return vec!["Ringkas pertanyaan agar jumlahnya sesuai batas konsultasi.".into()];
            }
            Vec::new()
        });
        let mut vars = implement_vars(run, &component, &repo, &revision)?;
        vars.insert("team_instruction".into(), json!(instruction));
        Ok(Write {
            role: role.into(),
            tag: self.write_tag(role),
            vars,
            opts: CallOpts {
                prompt_kind: Some("implementer".into()),
                schema_name: Some("team_implement".into()),
                validate: Some(validate),
                title: Some(format!("{role} mengerjakan tugas dari PM")),
                chosen_skills: task["skills"].as_array().cloned(),
                ..CallOpts::default()
            },
        })
    }

    fn recover_writes(&mut self) -> anyhow::Result<()> {
        let accepted = self.run.get("parallel_results");
        for (role, task) in self.tasks() {
            if task["status"] != "ready" {
                continue;
            }
            let tag = self.write_tag(&role);
            if let Some(agent) = accepted[format!("{role}-r{tag}")].as_str()
                && let Some(data) = events::read_json(&self.run.path(&self.run.output_file(&role, &tag, agent)))
            {
                self.finish_write(&role, &data, agent)?;
            }
        }
        Ok(())
    }

    fn finish_write(&mut self, role: &str, data: &Value, agent: &str) -> anyhow::Result<()> {
        let component = self.active[role].0.clone();
        let max_q = self.run.cfg.max_questions.max(1);
        let pm = self.pm.clone();
        let t = self.task(role);
        let attempt = t["attempt"].as_i64().unwrap_or(0) + 1;
        t["attempt"] = json!(attempt);
        t["result"] = data.clone();
        let questions = data["questions"].as_array().cloned().unwrap_or_default();
        let unfinished = strs(&data["unfinished"]);
        if !questions.is_empty() || !unfinished.is_empty() {
            if attempt <= max_q {
                t["questions"] = if questions.is_empty() {
                    json!([{"to": pm, "question": format!("Bagian belum selesai: {}", unfinished.join(" | ")), "options": []}])
                } else {
                    json!(questions)
                };
            } else {
                t["status"] = json!("waiting");
                let mut reasons = unfinished.clone();
                reasons.extend(questions.iter().map(|q| s_of(q, "question")));
                t["waiting"] = json!(format!("Batas putaran tercapai. {}", reasons.join(" | ")));
            }
        } else {
            t["status"] = json!("done");
        }
        events::write_json(&self.run.repo_artifact("implement.json", &component), data)?;
        self.save()?;
        let file = self.path.file_name().map(|f| f.to_string_lossy().into_owned());
        self.run.ev(
            "handoff",
            json!({"frm": format!("{role} ({agent})"), "to": self.pm, "file": file, "note": data["summary"]}),
        )
    }

    async fn write_ready(&mut self, ready: &[String]) -> anyhow::Result<()> {
        let run = Arc::clone(self.run);
        let tasks = self.tasks();
        let mut batch: IndexMap<PathBuf, String> = IndexMap::new();
        for role in ready {
            let t = &tasks[role];
            if !t["thread"].is_object() && t["questions"].as_array().is_none_or(Vec::is_empty) {
                batch.entry(self.active[role].1.clone()).or_insert_with(|| role.clone());
            }
        }
        if batch.len() > 1 && !run.repos.is_empty() && self.sandbox.is_none() {
            let sandbox = runner::mount_sandbox().await;
            if sandbox.is_empty() {
                run.ev(
                    "info",
                    json!({"message": "Isolasi Bubblewrap tidak tersedia. Tugas repo dijalankan bergiliran."}),
                )?;
            }
            self.sandbox = Some(sandbox);
        }
        let sandbox = self.sandbox.clone().unwrap_or_default();
        if batch.len() <= 1 || sandbox.is_empty() {
            let w = self.prepare_write(&ready[0])?;
            let (data, agent) = run.call(&w.role, &w.tag, w.vars, w.opts).await?;
            return self.finish_write(&ready[0], &data, &agent);
        }
        let names: Vec<String> = batch.values().cloned().collect();
        run.ev(
            "info",
            json!({"message": format!("PM menjadwalkan tugas paralel: {}", names.join(", "))}),
        )?;
        let batch_id = run.get("steps").as_i64().unwrap_or(0) + 1;
        let parallel: Vec<PathBuf> = batch.keys().cloned().collect();
        // Siapkan semua tugas dulu: prepare_write menulis decisions.md, yang tidak boleh berubah saat penulis lain sudah jalan.
        let mut prepared = Vec::new();
        for (repo, role) in &batch {
            let w = self.prepare_write(role)?;
            let sandbox = run.writer_sandbox(&sandbox, repo)?;
            prepared.push((w, sandbox));
        }
        let mut handles = Vec::new();
        for (w, sandbox) in prepared {
            let opts = CallOpts {
                parallel: parallel.clone(),
                sandbox,
                batch_id: Some(batch_id),
                ..w.opts
            };
            let run = Arc::clone(&run);
            handles.push(tokio::spawn(async move {
                let r = run.call(&w.role, &w.tag, w.vars, opts).await;
                (w.role, r)
            }));
        }
        let mut results = Vec::new();
        let mut errors: Vec<anyhow::Error> = Vec::new();
        for h in handles {
            match h.await? {
                (role, Ok((data, agent))) => results.push((role, data, agent)),
                (_, Err(e)) => errors.push(e),
            }
        }
        for (role, data, agent) in results {
            self.finish_write(&role, &data, &agent)?;
        }
        if errors.is_empty() {
            return Ok(());
        }
        let aborted = errors.iter().position(|e| {
            e.downcast_ref::<crate::error::Stop>()
                .is_some_and(|s| s.status == crate::error::Status::Aborted)
        });
        Err(errors.swap_remove(aborted.unwrap_or(0)))
    }

    /// Kerjakan semua tugas ronde ini; kembalikan pertanyaan untuk Key kalau ada tugas yang menunggu.
    ///
    /// # Errors
    /// Penghentian dari panggilan peran.
    pub async fn work(mut self) -> anyhow::Result<Vec<Value>> {
        if self.board["rounds"].get(&self.rnd).is_none() {
            self.assign().await?;
        }
        self.recover_writes()?;
        let paused = s_of(&self.board, "awaiting");
        let note = s_of(&self.run.s(), "note");
        if !note.is_empty() && self.tasks().get(&paused).is_some_and(|t| t["status"] == "waiting") {
            let reason = s_of(&self.tasks()[&paused], "waiting");
            self.message(&paused, json!({"from": "pemilik", "to": paused, "action": "owner", "summary": note, "before": "", "after": note, "reason": reason}));
            let t = self.task(&paused);
            if let Some(m) = t.as_object_mut() {
                m.remove("waiting");
            }
            t["status"] = json!("ready");
            if let Some(m) = self.board.as_object_mut() {
                m.remove("awaiting");
            }
            self.save()?;
            self.notify(&paused)?;
            self.run.update(|s| {
                if let Some(m) = s.as_object_mut() {
                    m.remove("note");
                }
            })?;
        }
        loop {
            let tasks = self.tasks();
            let done: Vec<&String> = tasks
                .iter()
                .filter(|(_, t)| t["status"] == "done")
                .map(|(r, _)| r)
                .collect();
            let ready: Vec<String> = tasks
                .iter()
                .filter(|(_, t)| t["status"] == "ready" && strs(&t["depends_on"]).iter().all(|d| done.contains(&d)))
                .map(|(r, _)| r.clone())
                .collect();
            let Some(first) = ready.first().cloned() else { break };
            let t = &tasks[&first];
            if t["thread"].is_object() {
                self.discuss(&first).await?;
            } else if t["questions"].as_array().is_some_and(|q| !q.is_empty()) {
                self.start_thread(&first)?;
            } else {
                self.write_ready(&ready).await?;
            }
        }
        let tasks = self.tasks();
        if let Some((role, t)) = tasks.iter().find(|(_, t)| t["status"] == "waiting") {
            self.board["awaiting"] = json!(role);
            self.save()?;
            return Ok(vec![
                json!({"question": format!("{role}: {}", s_of(t, "waiting")), "options": []}),
            ]);
        }
        let mut reports = Map::new();
        let mut touched = strs(&self.run.get("implemented_repos"));
        for (name, (component, _)) in &self.active {
            let key = if component.is_empty() {
                name.clone()
            } else {
                component.clone()
            };
            reports.insert(key, tasks[name]["result"].clone());
            if !self.run.repos.is_empty() && !touched.contains(component) {
                touched.push(component.clone());
            }
        }
        if !self.run.repos.is_empty() {
            touched.sort();
            self.run.update(|s| s["implemented_repos"] = json!(touched))?;
        }
        for (name, (component, _)) in self.run.writers()? {
            if !self.active.contains_key(&name)
                && let Some(result) = events::read_json(&self.run.repo_artifact("implement.json", &component))
            {
                reports.insert(if component.is_empty() { name } else { component }, result);
            }
        }
        let summary = reports
            .iter()
            .map(|(n, d)| format!("{n}: {}", s_of(d, "summary")))
            .collect::<Vec<_>>()
            .join(" | ");
        let unfinished: Vec<Value> = reports
            .values()
            .flat_map(|d| d["unfinished"].as_array().cloned().unwrap_or_default())
            .collect();
        events::write_json(
            &self.run.path("implement.json"),
            &json!({"summary": summary, "unfinished": unfinished, "components": reports}),
        )?;
        Ok(Vec::new())
    }
}

/// Laporan PM (`pm-report.md`) dari hasil run; disimpan juga sebagai JSON supaya resume tidak memanggil PM lagi.
///
/// # Errors
/// Panggilan PM gagal atau berkas tidak bisa ditulis.
pub async fn write_report(run: &Arc<Run>, bullets: &[String]) -> anyhow::Result<Option<Value>> {
    let path = run.path("pm-report.md");
    let record = run.path("pm-report.json");
    let board = events::read_json(&run.path("team.json")).unwrap_or_default();
    let pm = s_of(&run.s(), "team_pm");
    let mut data = if run.pm_extras {
        events::read_json(&record)
    } else {
        None
    };
    if path.exists() && (data.is_some() || !run.pm_extras) {
        return Ok(data);
    }
    if data.is_none() {
        let mut vars = planning_vars(run, "");
        vars.insert("plan".into(), p(&run.path("plan.json")));
        vars.insert(
            "board".into(),
            if board.is_null() {
                json!("(belum ada)")
            } else {
                p(&run.path("team.json"))
            },
        );
        let artifacts: Vec<String> = ["implement.json", "qa.json", "verify.log", "review.json", "audit.json"]
            .iter()
            .filter(|n| run.path(n).exists())
            .map(|n| run.path(n).display().to_string())
            .collect();
        vars.insert("artifacts".into(), json!(artifacts.join(", ")));
        vars.insert("results".into(), json!(bullets.join("\n")));
        let opts = CallOpts {
            prompt_kind: Some("team_report".into()),
            schema_name: Some("team_report".into()),
            title: Some("PM menyampaikan hasil tim".into()),
            ..CallOpts::default()
        };
        let (d, _) = run.call(&pm, "report", vars, opts).await?;
        if run.pm_extras {
            events::write_json(&record, &d)?;
        }
        data = Some(d);
    }
    let data = data.unwrap_or_default();
    let changes: Vec<Value> = decisions(&board)
        .into_iter()
        .filter(|m| !s_of(m, "after").is_empty() && s_of(m, "after") != s_of(m, "before"))
        .collect();
    let outcome = run.get("outcome").as_str().unwrap_or("done").to_string();
    let status = match outcome.as_str() {
        "done" => "selesai",
        "blocked" => "terblokir",
        "needs_attention" => "perlu perhatian",
        other => other,
    };
    let mut lines = vec![
        "# Laporan PM".to_string(),
        String::new(),
        format!("Status run: {status}."),
        String::new(),
        s_of(&data, "summary"),
        String::new(),
        "## Hasil tim".into(),
        String::new(),
    ];
    lines.extend(strs(&data["results"]).into_iter().map(|i| format!("- {i}")));
    lines.extend([String::new(), "## Keputusan selama pengerjaan".into(), String::new()]);
    if changes.is_empty() {
        lines.push("- Tidak ada perubahan rencana yang dicatat dalam koordinasi.".into());
    }
    for item in &changes {
        lines.push(format!("- Yang disepakati: {}", s_of(item, "after")));
        if !s_of(item, "before").is_empty() {
            lines.push(format!("  - Rencana awal: {}", s_of(item, "before")));
        }
        lines.push(format!("  - Alasan: {}", s_of(item, "reason")));
    }
    let notes = strs(&data["notes"]);
    if !notes.is_empty() {
        lines.extend([String::new(), "## Untuk run berikutnya".into(), String::new()]);
        lines.extend(notes.into_iter().map(|i| format!("- {i}")));
    }
    let remaining = strs(&data["remaining"]);
    if !remaining.is_empty() {
        lines.extend([String::new(), "## Masih perlu perhatian".into(), String::new()]);
        lines.extend(remaining.into_iter().map(|i| format!("- {i}")));
    }
    std::fs::write(&path, format!("{}\n", lines.join("\n").trim_end()))?;
    Ok(Some(data))
}
