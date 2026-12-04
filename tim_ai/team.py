import json
from concurrent.futures import ThreadPoolExecutor, as_completed

from . import config, events, runner, skills


def decisions(board):
    for work in board.get("rounds", {}).values():
        for task in work["tasks"].values():
            for message in task["messages"]:
                if message["action"] in ("decide", "owner"):
                    yield message


class Team:
    def __init__(self, run, active, writers):
        self.run = run
        self.pm = run.s["team_pm"]
        self.rnd = str(run.s["round"])
        self.active = active
        self.repos = {self.pm: run.repo}
        for kind in ("architect", "designer", "qa", "tech_lead", *config.COMPONENTS):
            scopes = run.roles_of(kind)
            if scopes and (not run.repos or kind not in config.COMPONENTS or kind in run.repos):
                self.repos[scopes[0]] = run.repos.get(kind, run.repo)
        self.repos.update({role: repo for role, (_, repo) in writers.items()})
        self.path = run.path("team.json")
        self.board = events.read_json(self.path, {"pm": self.pm, "rounds": {}})
        self.sandbox = None

    def save(self):
        events.write_json(self.path, self.board)

    def call(self, role, tag, kind, title, validate=None, *, schema_name=None, repo=None, optional=False, **context):
        data, _ = self.run.call_role(
            role, tag, {**self.run.planning_vars(), **context, "repo": repo or self.repos[role],
                        "board": self.path if self.path.exists() else "(belum dibuat)"},
            prompt_kind=kind, schema_name=schema_name or kind, validate=validate, consultation=True, title=title, optional=optional,
        )
        return data

    def assign(self):
        def validate(data):
            tasks = {task["role"]: task for task in data["tasks"]}
            if len(tasks) != len(data["tasks"]) or set(tasks) != self.active.keys():
                return ["Tiap peran penulis aktif wajib muncul tepat sekali."]
            ready = set()
            while remaining := tasks.keys() - ready:
                unlocked = {r for r in remaining if set(tasks[r]["depends_on"]) <= ready}
                if not unlocked:
                    return ["Dependensi harus mengarah ke peran aktif dan tidak membentuk putaran."]
                ready.update(unlocked)
            return [problem for task in tasks.values()
                    for problem in skills.problems(task["skills"], self.run.skill_catalog)] if self.run.pm_extras else []

        skill_options = ""
        if self.run.pm_extras:
            skill_options = (
                "Isi skills untuk tiap tugas dengan id dan reason. Pilih sampai empat skill yang langsung membantu tugas itu. "
                "Kosongkan daftar bila tidak perlu.\nKatalog skill:\n" + skills.brief(self.run.skill_catalog)
            )
        data = self.call(
            self.pm, f"assign{self.rnd}", "team_plan", "PM membagi tugas", validate,
            schema_name="pm_team_plan" if self.run.pm_extras else None, skill_options=skill_options,
            plan=self.run.path("plan.json"), active="\n".join(f"- {r}: {p}" for r, (_, p) in self.active.items()),
            revision=self.run.revision_note("implementer"), review=self.run.path("review.json") if self.rnd != "0" else "(belum ada)",
            contract=self.run.path("contract.json") if self.run.path("contract.json").exists() else "(tidak diperlukan)",
        )
        self.board["rounds"][self.rnd] = {
            "summary": data["summary"],
            "tasks": {t["role"]: dict(t, status="ready", attempt=0, messages=[], questions=[]) for t in data["tasks"]},
        }
        self.save()
        for task in data["tasks"]:
            self.run.ev("team_message", frm=self.pm, to=task["role"], action="assign",
                        note=task["assignment"], file=self.path.name)

    def message(self, task, sender, recipient, action, summary, **details):
        task["messages"].append({"from": sender, "to": recipient, "action": action, "summary": summary, **details})

    def notify(self, task):
        message = task["messages"][-1]
        self.run.ev("team_message", frm=message["from"], to=message["to"], action=message["action"],
                    note=message["summary"], file=self.path.name)

    def discuss(self, task):
        role = task["role"]
        thread = task["thread"]
        recipient = thread["to"]
        limit = self.run.cfg["max_questions"]
        may_ask = thread["consultations"] + (recipient != self.pm) < limit
        may_add_skills = self.run.pm_extras and recipient == self.pm

        def validate(data):
            action = data["action"]
            if action == "ask":
                if not may_ask or data["to"] not in self.repos.keys() - {recipient, self.pm, *thread["return_to"]}:
                    return ["Pilih rekan aktif yang tersedia, atau jawab dari bukti yang ada."]
            elif recipient == self.pm:
                if action not in ("decide", "escalate") or not data["reason"].strip() or (action == "decide" and not data["after"].strip()):
                    return ["PM harus memilih decide dengan perubahan dan alasan, atau escalate dengan alasan."]
            elif action != "answer":
                return ["Rekan hanya bisa menjawab atau bertanya ke rekan lain. Sampaikan ketidakpastian dalam jawaban bila perlu."]
            if may_add_skills and data["skills"]:
                if action != "decide":
                    return ["Tambahkan skill hanya pada keputusan untuk tugas ini."]
                return skills.problems([*task.get("skills", []), *data["skills"]], self.run.skill_catalog)
            return []

        skill_options = ""
        if may_add_skills:
            skill_options = (
                "Jika permintaan tugas ini membutuhkan skill tambahan, pilih decide dan tulis hanya tambahan pada skills "
                "(id dan reason). Isi [] untuk keputusan biasa.\n"
                f"Skill tugas saat ini: {', '.join(p['id'] for p in task.get('skills', [])) or '-'}\n"
                f"Katalog skill:\n{skills.brief(self.run.skill_catalog)}"
            )
        data = self.call(
            recipient, f"team{self.rnd}-{role}-{len(task['messages'])}", "team_message",
            f"{recipient} menanggapi pertanyaan {role}", validate,
            schema_name="pm_team_message" if may_add_skills else None, skill_options=skill_options,
            pm=self.pm, requester=role, plan=self.run.path("plan.json"),
            people=", ".join(self.repos), transcript=json.dumps(task["messages"], ensure_ascii=False),
            ask="boleh" if may_ask else "batas tercapai", contract=self.run.contract_note(),
            task=task["assignment"],
            repo=self.active[role][1] if recipient in self.run.roles_of("qa") else None,
            optional=recipient != self.pm,
        )
        if data is None:
            data = {"action": "answer", "summary": "Rekan ini tidak bisa menjawab. Gunakan bukti yang tersedia atau konsultasikan ke rekan lain."}
        action = data["action"]
        if action == "ask":
            self.message(task, recipient, data["to"], "ask", data["summary"])
            thread["return_to"].append(recipient)
            thread["to"] = data["to"]
        elif action == "answer":
            thread["to"] = thread["return_to"].pop() if thread["return_to"] else self.pm
            self.message(task, recipient, thread["to"], "answer", data["summary"])
        else:
            self.message(task, self.pm, role, action, data["summary"], before=data["before"], after=data["after"], reason=data["reason"])
            if may_add_skills and data["skills"]:
                task.setdefault("skills", []).extend(data["skills"])
            del task["thread"]
            if action == "escalate":
                task["status"] = "waiting"
                task["waiting"] = f"{data['summary']} ({data['reason']})"
        if recipient != self.pm:
            thread["consultations"] += 1
        self.save()
        self.notify(task)

    def start_thread(self, task):
        question = task["questions"].pop(0)
        recipient = question["to"] or self.pm
        if self.run.cfg["max_questions"] == 0:
            recipient = self.pm
        self.message(task, task["role"], recipient, "ask", question["question"], options=question["options"])
        task["thread"] = {"to": recipient, "return_to": [], "consultations": 0}
        self.save()
        self.notify(task)

    def prepare_write(self, task):
        role = task["role"]
        component, repo = self.active[role]
        run = self.run
        revision = run.revision_note_round("implementer", run.s["round"])
        instruction = (
            f"Pembagian kerja PM: {task['assignment']}\nBaca papan kerja {self.path} dan keputusan PM sebelum melanjutkan. "
            f"Riwayat pesan untuk tugasmu: {json.dumps(task['messages'], ensure_ascii=False)}\n"
            f"Untuk setiap pertanyaan isi juga `to` dengan nama rekan yang bisa membantu ({', '.join(self.repos)}) "
            f"atau string kosong untuk PM. Pakai keputusan tercatat, jangan ajukan ulang pertanyaan yang sudah dijawab."
        )
        if task["attempt"]:
            instruction += "\nLanjutkan dari perubahan yang sudah ada di repo."
        if run.pm_extras:
            instruction += "\nKalau panduan tambahan bisa membantu, minta skill ke PM lewat questions. Sebutkan kebutuhanmu agar PM bisa memilih dari katalog."
        allowed = self.repos.keys() - {role}

        def validate(data):
            if any(q["to"] and q["to"] not in allowed for q in data["questions"]):
                return ["Pertanyaan harus ditujukan ke rekan aktif atau PM."]
            if len(data["questions"]) > max(1, run.cfg["max_questions"]):
                return ["Ringkas pertanyaan agar jumlahnya sesuai batas konsultasi."]
            return []

        return {
            "role": role, "rnd": self.write_tag(task),
            "vars": {**run.implement_vars(component, repo, revision), "team_instruction": instruction},
            "prompt_kind": "implementer", "schema_name": "team_implement", "validate": validate,
            "title": f"{role} mengerjakan tugas dari PM", "chosen_skills": task.get("skills"),
        }

    def write_tag(self, task):
        return f"{self.rnd}task{task['attempt']}"

    def recover_writes(self, tasks):
        accepted = self.run.s.get("parallel_results", {})
        for task in tasks.values():
            role, tag = task["role"], self.write_tag(task)
            agent = accepted.get(f"{role}-r{tag}") if task["status"] == "ready" else None
            if agent:
                data = events.read_json(self.run.path(self.run.output_file(role, tag, agent)))
                if data is not None:
                    self.finish_write(task, data, agent)

    def finish_write(self, task, data, agent):
        role = task["role"]
        component, _ = self.active[role]
        run = self.run
        task["attempt"] += 1
        task["result"] = data
        if data["questions"] or data["unfinished"]:
            if task["attempt"] <= max(1, run.cfg["max_questions"]):
                task["questions"] = data["questions"] or [{
                    "to": self.pm, "question": "Bagian belum selesai: " + " | ".join(data["unfinished"]), "options": [],
                }]
            else:
                task["status"] = "waiting"
                reasons = [*data["unfinished"], *(q["question"] for q in data["questions"])]
                task["waiting"] = "Batas putaran tercapai. " + " | ".join(reasons)
        else:
            task["status"] = "done"
        events.write_json(run.repo_artifact("implement.json", component), data)
        self.save()
        run.ev("handoff", frm=f"{role} ({agent})", to=self.pm, file=self.path.name, note=data["summary"])

    def write_ready(self, ready):
        run = self.run
        batch = {}
        for task in ready:
            if not task.get("thread") and not task["questions"]:
                _, repo = self.active[task["role"]]
                batch.setdefault(repo, task)
        if len(batch) > 1 and run.repos and self.sandbox is None:
            self.sandbox = runner.mount_sandbox()
            if not self.sandbox:
                run.ev("info", message="Isolasi Bubblewrap tidak tersedia. Tugas repo dijalankan bergiliran.")
        if len(batch) == 1 or not self.sandbox:
            task = ready[0]
            self.finish_write(task, *run.call_role(**self.prepare_write(task)))
            return
        calls = [(task, self.prepare_write(task), run.writer_sandbox(self.sandbox, repo)) for repo, task in batch.items()]
        run.ev("info", message="PM menjadwalkan tugas paralel: " + ", ".join(task["role"] for task in batch.values()))
        batch_id = run.s.get("steps", 0) + 1
        errors = []
        results = []
        with ThreadPoolExecutor(len(calls)) as pool:
            futures = {pool.submit(run.call_role, **call, parallel=batch.keys(), sandbox=sandbox, batch_id=batch_id): task
                       for task, call, sandbox in calls}
            for future in as_completed(futures):
                try:
                    results.append((futures[future], *future.result()))
                except Exception as error:
                    errors.append(error)
        for task, data, agent in results:
            self.finish_write(task, data, agent)
        if errors:
            raise next((e for e in errors if getattr(e, "status", None) == "aborted"), errors[0])

    def work(self):
        if self.rnd not in self.board["rounds"]:
            self.assign()
        tasks = self.board["rounds"][self.rnd]["tasks"]
        self.recover_writes(tasks)
        paused_role = self.board.get("awaiting")
        note = self.run.s.get("note")
        if note and paused_role in tasks and tasks[paused_role]["status"] == "waiting":
            task = tasks[paused_role]
            self.message(task, "pemilik", paused_role, "owner", note, before="", after=note, reason=task.pop("waiting"))
            task["status"] = "ready"
            del self.board["awaiting"]
            self.save()
            self.notify(task)
            self.run.s.pop("note")
            self.run.save()
        while True:
            done = {r for r, t in tasks.items() if t["status"] == "done"}
            ready = [t for t in tasks.values() if t["status"] == "ready" and set(t["depends_on"]) <= done]
            if not ready:
                break
            task = ready[0]
            if task.get("thread"):
                self.discuss(task)
            elif task["questions"]:
                self.start_thread(task)
            else:
                self.write_ready(ready)
        waiting = [t for t in tasks.values() if t["status"] == "waiting"]
        if waiting:
            self.board["awaiting"] = waiting[0]["role"]
            self.save()
            return [{"question": f"{waiting[0]['role']}: {waiting[0]['waiting']}", "options": []}]
        reports = {}
        touched = set(self.run.s.get("implemented_repos", []))
        for name, (component, _) in self.active.items():
            reports[component or name] = tasks[name]["result"]
            if self.run.repos:
                touched.add(component)
        if self.run.repos:
            self.run.s["implemented_repos"] = sorted(touched)
            self.run.save()
        for name, (component, _) in self.run.writers().items():
            if name not in self.active:
                result = events.read_json(self.run.repo_artifact("implement.json", component))
                if result:
                    reports[component or name] = result
        events.write_json(self.run.path("implement.json"), {
            "summary": " | ".join(f"{name}: {data['summary']}" for name, data in reports.items()),
            "unfinished": [note for data in reports.values() for note in data["unfinished"]],
            "components": reports,
        })
        return []


def write_report(run, bullets):
    path = run.path("pm-report.md")
    record = run.path("pm-report.json")
    board = events.read_json(run.path("team.json"), {})
    pm = run.s["team_pm"]
    data = events.read_json(record) if run.pm_extras else None
    if path.exists() and (data is not None or not run.pm_extras):
        return data
    if data is None:
        data, _ = run.call_role(
            pm, "report", {**run.planning_vars(), "plan": run.path("plan.json"),
                           "board": run.path("team.json") if board else "(belum ada)",
                           "artifacts": ", ".join(str(run.path(n)) for n in
                                                  ("implement.json", "qa.json", "verify.log", "review.json", "audit.json")
                                                  if run.path(n).exists()), "results": "\n".join(bullets)},
            prompt_kind="team_report", schema_name="team_report", title="PM menyampaikan hasil tim",
        )
        if run.pm_extras:
            events.write_json(record, data)
    changes = [m for m in decisions(board) if m["after"] and m["after"] != m["before"]]
    statuses = {"done": "selesai", "blocked": "terblokir", "needs_attention": "perlu perhatian"}
    outcome = run.s.get("outcome") or "done"
    lines = ["# Laporan PM", "", f"Status run: {statuses.get(outcome, outcome)}.", "", data["summary"], "", "## Hasil tim", "",
             *(f"- {item}" for item in data["results"]), "", "## Keputusan selama pengerjaan", ""]
    if changes:
        for item in changes:
            lines.append(f"- Yang disepakati: {item['after']}")
            if item["before"]:
                lines.append(f"  - Rencana awal: {item['before']}")
            lines.append(f"  - Alasan: {item['reason']}")
    else:
        lines.append("- Tidak ada perubahan rencana yang dicatat dalam koordinasi.")
    if data["remaining"]:
        lines += ["", "## Masih perlu perhatian", "", *(f"- {item}" for item in data["remaining"])]
    path.write_text("\n".join(lines).rstrip() + "\n", encoding="utf-8")
    return data
