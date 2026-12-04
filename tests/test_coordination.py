import json
from unittest.mock import patch

from tim_ai import events, flow, runner, team
from tests.helpers import APPROVE, PLAN, WRITE, Base, git
from tests.test_team import BINDING, ENDPOINT, PLANNERS, PRODUCT, roles


def msg(action, summary, **fields):
    return {"json": {"action": action, "summary": summary, "to": "", "before": "", "after": "", "reason": "", **fields}}


def assignments(*names):
    return {"json": {"summary": "PM membagi tugas", "tasks": [
        {"role": name, "assignment": f"Tangani komponen {name}", "depends_on": []} for name in names
    ]}}


def question(to):
    return {"json": dict(WRITE["json"], questions=[{"to": to, "question": "Kalau lokasi kosong, apa yang ditampilkan?", "options": []}])}


REPORT = {"json": {"summary": "Fitur selesai", "results": ["Daftar acara diuji"], "remaining": []}}


class CoordinationTests(Base):
    def start_team(self, script, auto=None):
        specialists = {"backend": "backend", "mobile": "mobile"}
        if "qa" in script:
            specialists["qa"] = "qa"
        cfg = self.cfg(script, extra=PLANNERS + roles(**specialists))
        cfg["pm_coordination"] = True
        return self.start(cfg, auto=auto), cfg

    def test_writer_consults_peers_before_qa_and_pm_records_why(self):
        script = {
            "pm": [{"json": dict(PRODUCT, components=["backend", "mobile"], ui=True)}, assignments("mobile", "backend"),
                   msg("decide", "Sepakat pakai label sementara", before="Alamat selalu ditampilkan",
                       after="Tampilkan lokasi menyusul kalau kosong", reason="Acara boleh dibuat sebelum ruang ditentukan"), REPORT],
            "arsitek": [{"json": PLAN}],
            "desainer": [{"json": PLAN}, msg("answer", "Pakai label lokasi menyusul"), {"json": APPROVE}],
            "backend": [msg("ask", "Desainer, apakah ada teks cadangan?", to="desainer"),
                        msg("answer", "Kolom bisa kosong dan teks dikelola Mobile"), WRITE],
            "mobile": [question("backend"), WRITE],
            "qa": [{"json": {"summary": "QA selesai", "files_changed": [],
                              "tests": [{"command": "true", "status": "pass", "details": "lulus"}]}}],
            "reviewer": [{"json": APPROVE}],
        }
        run, _ = self.start_team(script)
        self.assertTrue(run.s["auto"])
        self.assertEqual(self.go(run), 0, run.s)
        calls = [c["role"] for c in self.calls()]
        self.assertEqual(calls[:10], ["pm", "arsitek", "desainer", "pm", "mobile", "backend", "desainer", "backend", "pm", "mobile"])
        for call in self.calls_of("backend")[:2]:
            self.assertIn("read-only", call["argv"])
        messages = events.read_json(run.path("team.json"))["rounds"]["0"]["tasks"]["mobile"]["messages"]
        self.assertEqual([m["action"] for m in messages], ["ask", "ask", "answer", "answer", "decide"])
        self.assertIn("lokasi menyusul", run.path("prompts/mobile-r0task1.md").read_text())
        self.assertIn("Acara boleh dibuat sebelum ruang ditentukan", run.path("pm-report.md").read_text())
        self.assertIn("Daftar acara diuji", run.path("pm-report.md").read_text())
        log = [json.loads(line) for line in run.path("events.jsonl").read_text().splitlines()]
        transfers = [(e["frm"], e["to"], e["action"]) for e in log if e["kind"] == "team_message"]
        self.assertIn(("pm", "mobile", "assign"), transfers)
        self.assertIn(("mobile", "backend", "ask"), transfers)
        self.assertEqual([edge[:2] for edge in transfers if edge[2] == "validate"],
                         [("qa", "@verify"), ("@verify", "reviewer"), ("desainer", "reviewer"), ("reviewer", "@audit")])

    def test_waiting_for_owner_does_not_hold_independent_writer_and_resumes_without_replay(self):
        script = {
            "pm": [{"json": dict(PRODUCT, components=["backend", "mobile"])}, assignments("mobile", "backend"),
                   msg("escalate", "Pilih kebijakan lokasi", reason="Keputusan produk belum tersedia"), REPORT],
            "arsitek": [{"json": PLAN}], "mobile": [question(""), WRITE], "backend": [WRITE],
            "reviewer": [{"json": APPROVE}],
        }
        run, cfg = self.start_team(script)
        self.assertEqual(self.go(run), 4, run.s)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertEqual(len(self.calls_of("reviewer")), 0)
        resumed = flow.load_run(cfg, run.s["id"], self.repo)
        resumed.add_note("Pakai lokasi menyusul")
        self.assertEqual(self.go(resumed), 0, resumed.s)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertIn("Pakai lokasi menyusul", resumed.path("pm-report.md").read_text())

    def test_dependency_cycle_retried_and_explicit_approval_still_works(self):
        invalid = assignments("backend")
        invalid["json"]["tasks"][0]["depends_on"] = ["backend"]
        script = {"pm": [{"json": PRODUCT}, invalid, assignments("backend"), REPORT],
                  "backend": [WRITE], "reviewer": [{"json": APPROVE}]}
        run, _ = self.start_team(script, auto=False)
        self.assertEqual(self.go(run), 10)
        self.assertFalse(self.calls_of("backend"))
        run.s["approved"] = True
        self.assertEqual(self.go(run), 0, run.s)
        self.assertEqual(len(self.calls_of("pm")), 4)

    def test_consult_can_reach_colleague_without_assigning_them_code(self):
        script = {
            "pm": [{"json": dict(PRODUCT, components=["mobile"])}, assignments("mobile"),
                   msg("decide", "Pakai teks cadangan", after="Tampilkan lokasi menyusul", reason="Lokasi opsional"), REPORT],
            "mobile": [question("backend"), WRITE],
            "backend": [msg("answer", "Lokasi memang boleh kosong")],
            "reviewer": [{"json": APPROVE}],
        }
        run, _ = self.start_team(script)
        self.assertEqual(self.go(run), 0, run.s)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertIn("read-only", self.calls_of("backend")[0]["argv"])
        tasks = events.read_json(run.path("team.json"))["rounds"]["0"]["tasks"]
        self.assertEqual(set(tasks), {"mobile"})

    def test_peer_limit_returns_question_to_pm(self):
        script = {
            "pm": [{"json": dict(PRODUCT, components=["mobile"])}, assignments("mobile"),
                   msg("decide", "Pakai teks cadangan", after="Lokasi menyusul", reason="Sesuai rencana API"), REPORT],
            "mobile": [question("backend"), WRITE], "backend": [{"fail": "limit"}],
            "reviewer": [{"json": APPROVE}],
        }
        cfg = self.cfg(script, extra=PLANNERS + roles(backend="backend", mobile="mobile"))
        cfg["pm_coordination"] = True
        cfg["roles"]["backend"]["agent"] = "claude"
        run = self.start(cfg, auto=None)
        self.assertEqual(self.go(run), 0, run.s)
        messages = events.read_json(run.path("team.json"))["rounds"]["0"]["tasks"]["mobile"]["messages"]
        self.assertIn("tidak bisa menjawab", messages[1]["summary"])
        self.assertEqual(messages[-1]["action"], "decide")


class ParallelCoordinationTests(Base):
    def run_group(self, script, product=None):
        roots = {"backend": self.repo}
        for component in ("mobile", "web"):
            repo = roots[component] = self.tmp / component
            repo.mkdir()
            git(repo, "init", "-q")
            (repo / "a.txt").write_text(component)
            git(repo, "add", ".")
            git(repo, "commit", "-qm", "awal")
        version = product or dict(PRODUCT, components=["backend", "mobile"])
        cfg = self.cfg({"reviewer": [{"json": APPROVE}], "arsitek": [{"json": PLAN}], **script},
                       extra=PLANNERS + roles(backend="backend", mobile="mobile", web="web"))
        cfg["pm_coordination"] = True
        cfg["repos"][str(self.repo)] = {part: str(path) for part, path in roots.items()}
        cfg["roles"]["pm"]["fallback"] = []
        data = json.loads((self.tmp / "script.json").read_text())
        data["pm"] = [{"json": version}, *script["pm"], REPORT]
        (self.tmp / "script.json").write_text(json.dumps(data))
        return flow.new_run(cfg, self.repo, "Tambah fitur", "run", verify=["true"]), cfg, roots

    def require_isolation(self):
        if not runner.mount_sandbox():
            self.skipTest("mount namespace Bubblewrap tidak tersedia")

    def test_independent_repos_overlap_after_contract_and_dependency_waits(self):
        self.require_isolation()
        assign = assignments("backend", "mobile", "web")
        assign["json"]["tasks"][2]["depends_on"] = ["backend"]
        mobile_binding = dict(BINDING, component="mobile", source="client.dart")
        shared = json.dumps({"endpoints": [ENDPOINT]})
        script = {
            "pm": [assign],
            "arsitek": [{"json": dict(PLAN, contract=[dict(ENDPOINT, bindings=[BINDING, mobile_binding])])}],
            "backend": [dict(WRITE, write={"routes.py": 'router.get("/api/items")\n', BINDING["manifest"]: shared},
                             wait_for=str(self.tmp / "mobile" / "client.dart"))],
            "mobile": [dict(WRITE, write={"client.dart": 'client.get("/api/items");\n', BINDING["manifest"]: shared},
                            wait_for=str(self.repo / "routes.py"))],
            "web": [WRITE],
        }
        run, _, _ = self.run_group(script, dict(PRODUCT, api=True, components=["backend", "mobile", "web"]))
        self.assertEqual(self.go(run), 0, run.s)
        event_log = [json.loads(line) for line in run.path("events.jsonl").read_text().splitlines()]
        pairs = [(e["kind"], e.get("role")) for e in event_log]
        self.assertLess(pairs.index(("agent_start", "mobile")), pairs.index(("result", "backend")))
        self.assertLess(pairs.index(("agent_start", "backend")), pairs.index(("result", "mobile")))
        self.assertLess(pairs.index(("result", "backend")), pairs.index(("agent_start", "web")))
        self.assertIn("contract.json", run.path("prompts/mobile-r0task0.md").read_text())
        self.assertEqual(run.s["contract_failed"], 0)

    def test_worker_cannot_write_other_active_repo_and_sibling_is_saved(self):
        self.require_isolation()
        script = {"pm": [assignments("backend", "mobile")], "mobile": [WRITE],
                  "backend": [dict(WRITE, write={str(self.tmp / "mobile" / "a.txt"): "ubah"})]}
        run, _, roots = self.run_group(script)
        self.assertEqual(self.go(run), 4, run.s)
        self.assertEqual((roots["mobile"] / "a.txt").read_text(), "mobile")
        self.assertTrue((roots["mobile"] / "new.py").exists())
        tasks = events.read_json(run.path("team.json"))["rounds"]["0"]["tasks"]
        self.assertEqual(tasks["mobile"]["status"], "done")
        self.assertIn("Read-only file system", run.path("events.jsonl").read_text())

    def test_serial_fallback_without_mount_namespace(self):
        script = {"pm": [assignments("backend", "mobile")], "backend": [WRITE], "mobile": [WRITE]}
        run, _, _ = self.run_group(script)
        with patch.object(runner, "mount_sandbox", return_value=[]):
            self.assertEqual(self.go(run), 0, run.s)
        pairs = [(e["kind"], e.get("role")) for e in map(json.loads, run.path("events.jsonl").read_text().splitlines())]
        self.assertLess(pairs.index(("result", "backend")), pairs.index(("agent_start", "mobile")))
        self.assertIn("dijalankan bergiliran", run.path("events.jsonl").read_text())

    def test_resume_recovers_accepted_results_before_task_board_was_saved(self):
        self.require_isolation()
        script = {"pm": [assignments("backend", "mobile")], "backend": [WRITE], "mobile": [WRITE]}
        run, cfg, _ = self.run_group(script)
        with patch.object(team.Team, "finish_write", side_effect=flow.Stop("waiting_decision", "simulasi proses berhenti")):
            self.assertEqual(self.go(run), 4, run.s)
        restarted = flow.load_run(cfg, run.s["id"], self.repo)
        self.assertEqual(self.go(restarted), 0, restarted.s)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertEqual(len(self.calls_of("mobile")), 1)
