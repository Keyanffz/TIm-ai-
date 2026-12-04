import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest.mock import patch

from tim_ai import agents, audit, config, events, flow, gitutil, schemas, ui, vault
from tests.helpers import APPROVE, IMPL, PLAN, WRITE, Base, git


class FindingTests(unittest.TestCase):
    def f(self, **k):
        return {"severity": "major", "file": "a.py", "line": 3, "reason": "r1", "evidence": "", "suggestion": "s1", **k}

    def test_same_file_and_line_merge_with_heaviest_severity(self):
        acc = [self.f()]
        flow.add_finding(acc, self.f(severity="blocker", reason="[keamanan] r2", suggestion="s2"))
        self.assertEqual(len(acc), 1)
        self.assertEqual(acc[0]["severity"], "blocker")
        self.assertIn("r1", acc[0]["reason"])
        self.assertIn("r2", acc[0]["reason"])

    def test_line_zero_and_other_lines_stay_separate(self):
        acc = [self.f(line=0)]
        flow.add_finding(acc, self.f(line=0, reason="lain"))
        flow.add_finding(acc, self.f(line=4))
        self.assertEqual(len(acc), 3)

    def test_unmatched_quote_is_marked_but_severity_kept(self):
        repo = Path(tempfile.mkdtemp())
        (repo / "a.py").write_text("x = 1\ny  =  2\n")
        ok, bad, none, minor = self.f(evidence="y = 2"), self.f(evidence="z = 9"), self.f(), self.f(severity="minor", evidence="z = 9")
        self.assertEqual(flow.check_quotes(repo, [ok, bad, none, minor], ""), 2)
        self.assertEqual(ok["reason"], "r1")
        self.assertEqual(minor["reason"], "r1")
        self.assertTrue(bad["reason"].startswith("[kutipan tidak ditemukan]"))
        self.assertTrue(none["reason"].startswith("[tanpa kutipan]"))
        self.assertEqual(bad["severity"], "major")

    def test_quote_in_diff_counts_and_files_outside_repo_do_not(self):
        tmp = Path(tempfile.mkdtemp())
        repo = tmp / "repo"
        repo.mkdir()
        (tmp / "luar.txt").write_text("rahasia = 1\n")
        in_diff = self.f(file="hilang.py", evidence="return eval(x)")
        outside = self.f(file="../luar.txt", evidence="rahasia = 1")
        self.assertEqual(flow.check_quotes(repo, [in_diff, outside], "-    return eval(x)"), 1)
        self.assertTrue(outside["reason"].startswith("[kutipan tidak ditemukan]"))


class OutsidePlanTests(unittest.TestCase):
    def test_lists_files_not_in_plan_and_skips_tests(self):
        diff = "".join(f"diff --git a/{f} b/{f}\n" for f in ("new.py", "lain.py", "tests/test_new.py", ".tim-ai/x.json"))
        self.assertEqual(audit.outside_plan({"affected_files": ["new.py"]}, diff), ["lain.py"])
        self.assertEqual(audit.outside_plan({}, diff), [])
        self.assertEqual(audit.outside_plan(None, diff), [])


class SchemaTests(unittest.TestCase):
    def test_valid_documents(self):
        self.assertEqual(schemas.errors(PLAN, schemas.load("plan")), [])
        self.assertEqual(schemas.errors(IMPL, schemas.load("implement")), [])
        self.assertEqual(schemas.errors(APPROVE, schemas.load("review")), [])

    def test_rejects_bad_documents(self):
        s = schemas.load("review")
        self.assertTrue(schemas.errors({"verdict": "maybe", "summary": "x", "findings": []}, s))
        self.assertTrue(schemas.errors({"verdict": "approve", "summary": "x"}, s))
        self.assertTrue(schemas.errors({"verdict": "approve", "summary": "x", "findings": [], "extra": 1}, s))
        bad = {"verdict": "revise", "summary": "x", "findings": [{"severity": "major", "file": "a", "line": "1", "reason": "r", "suggestion": ""}]}
        self.assertTrue(any("line" in e for e in schemas.errors(bad, s)))
        self.assertTrue(schemas.errors({"summary": "x", "steps": [], "affected_files": [], "done_criteria": ["a"], "risks": []}, schemas.load("plan")))
        self.assertTrue(schemas.errors(True, {"type": "integer"}))


class ConfigAdapterTests(Base):
    def test_implementer_rejects_manual_but_accepts_agy(self):
        self.cfg({}, implementer="agy")
        with self.assertRaises(ValueError):
            self.cfg({}, implementer="manual")

    def test_new_kinds_validated_and_writer_kinds(self):
        cfg = self.cfg({}, extra='[roles.penengah]\nkind = "resolver"\nagent = "claude"\n[roles.perbaikan]\nkind = "fixer"\nagent = "claude"\n')
        self.assertTrue(config.read_only(cfg, "penengah"))
        self.assertFalse(config.read_only(cfg, "perbaikan"))
        self.assertFalse(config.read_only(cfg, "implementer"))
        with self.assertRaises(ValueError):
            self.cfg({}, extra='[roles.perbaikan]\nkind = "fixer"\nagent = "manual"\n')
        with self.assertRaises(ValueError):
            self.cfg({}, extra='[roles.bebas]\nkind = "bebas"\nagent = "claude"\n')

    def argv(self, agent, role):
        cfg = self.cfg({})
        cfg["agents"] = {"claude": ["claude"], "codex": ["codex"], "agy": ["agy"]}
        return agents.build(cfg, agent, role, self.repo, "PROMPT", self.tmp / "o.json", ["npm run lint"], 60)[0]

    def test_claude_implementer_is_narrow_and_blocks_vault_and_commit(self):
        a = self.argv("claude", "implementer")
        self.assertIn("--permission-prompts", a)
        self.assertIn("none", a)
        self.assertIn("project,local", a)
        self.assertIn("Bash(npm run lint*)", a)
        self.assertIn("Bash(git commit*)", a)
        self.assertIn(f"Edit(/{self.vault}/**)", a)
        self.assertNotIn("--dangerously-skip-permissions", a)

    def test_claude_skips_user_mcp_servers(self):
        for role in ("planner", "implementer"):
            self.assertIn("--strict-mcp-config", self.argv("claude", role))

    def test_agy_implementer_can_edit_and_run_verify_only(self):
        a = self.argv("agy", "implementer")
        self.assertEqual(a[a.index("--mode") + 1], "accept-edits")
        self.assertIn("--sandbox", a)
        allow = json.loads(a[a.index("--settings") + 1])["permissions"]["allow"]
        self.assertIn("command(npm run lint)", allow)
        for danger in ("git commit", "git push", "git checkout", "rm"):
            self.assertFalse(any(danger in rule for rule in allow), danger)

    def test_claude_read_only_has_no_write_tools(self):
        a = self.argv("claude", "reviewer")
        self.assertEqual(a[a.index("--tools") + 1], "Read,Grep,Glob")

    def test_codex_sandbox_by_role(self):
        self.assertEqual(self.argv("codex", "reviewer")[self.argv("codex", "reviewer").index("-s") + 1], "read-only")
        self.assertEqual(self.argv("codex", "implementer")[self.argv("codex", "implementer").index("-s") + 1], "workspace-write")
        self.assertNotIn("danger-full-access", self.argv("codex", "implementer"))

    def test_agy_settings_allow_only_read_commands(self):
        a = self.argv("agy", "planner")
        allow = json.loads(a[a.index("--settings") + 1])["permissions"]["allow"]
        self.assertIn("command(ls)", allow)
        for danger in ("python", "rm", "sed", "git commit", "git checkout", "find", "npm"):
            self.assertFalse(any(danger in rule for rule in allow), danger)

    def test_agy_is_plan_mode_and_sandboxed(self):
        a = self.argv("agy", "planner")
        self.assertEqual(a[a.index("--mode") + 1], "plan")
        self.assertIn("--sandbox", a)
        self.assertNotIn("--dangerously-skip-permissions", a)


class GitTests(Base):
    def test_diff_includes_untracked_and_fingerprint_changes(self):
        before = gitutil.fingerprint(self.repo)
        (self.repo / "new.txt").write_text("halo\n")
        (self.repo / "a.txt").write_text("a2\n")
        d = gitutil.diff_all(self.repo)
        self.assertIn("+halo", d)
        self.assertIn("+a2", d)
        self.assertNotEqual(before, gitutil.fingerprint(self.repo))

    def test_exclude_is_idempotent(self):
        gitutil.ensure_excluded(self.repo)
        gitutil.ensure_excluded(self.repo)
        self.assertEqual((self.repo / ".git" / "info" / "exclude").read_text().count(".tim-ai/"), 1)


class VaultTests(Base):
    def test_find_project_and_context(self):
        main = vault.find_project(self.vault, self.repo)
        self.assertEqual(main.name, "Demo.md")
        ctx, _ = vault.build_context(self.vault, self.repo, "fitur x")
        self.assertIn("Uji.", ctx)
        self.assertIsNone(vault.find_project(self.vault, "/tidak/ada"))

    def test_context_has_front_door_skills_and_newest_log(self):
        (self.vault / "AGENT-GUIDE.md").write_text("# Pintu masuk\n\n| form | `security-audit` |\n\n# Membaca\n\nbukan ini\n")
        (self.vault / "_Umum").mkdir()
        (self.vault / "_Umum" / "Skills.md").write_text("# Skills\n- `/start`: muat konteks\n")
        main = vault.find_project(self.vault, self.repo)
        log = vault.log_path(main)
        log.parent.mkdir(parents=True)
        log.write_text("- 2026-12-01: lama\n  - " + "x" * 9000 + "\n- 2026-12-02: paling baru\n  - catatan akhir\n")
        ctx, _ = vault.build_context(self.vault, self.repo, "fitur x")
        self.assertIn("`security-audit`", ctx)
        self.assertNotIn("bukan ini", ctx)
        self.assertIn("muat konteks", ctx)
        self.assertIn("catatan akhir", ctx)
        self.assertEqual(vault.guide_section(self.vault, "Tidak ada"), "")

    def test_write_log_merges_into_todays_entry(self):
        main = vault.find_project(self.vault, self.repo)
        p = vault.write_log(main, "tim-ai: a", ["satu"])
        text = p.read_text()
        today = time.strftime("%Y-%m-%d")
        self.assertIn(f"- {today}: tim-ai: a\n  - satu", text)
        vault.write_log(main, "tim-ai: b", ["dua"])
        text = p.read_text()
        self.assertEqual(text.count(f"- {today}:"), 1)
        self.assertIn("  - tim-ai: b\n    - dua", text)
        self.assertIn(f"updated: {today}", text)


class UiTests(Base):
    def test_office_lists_current_specialists_separately_from_legacy_history(self):
        run = self.start(self.cfg({}))
        current = self.tmp / "config.toml"
        current.write_text(current.read_text() + """
[roles.backend]
kind = "backend"
agent = "codex"
[roles.web]
kind = "web"
label = "Web"
agent = "codex"
[roles.mobile]
kind = "mobile"
agent = "codex"
""")
        with patch.dict(os.environ, {"TIM_AI_CONFIG": str(current)}):
            saved = ui._run(run.s["id"])
            self.assertEqual({r["kind"] for r in saved["office_roles"]}, {"backend", "web", "mobile"})
            self.assertNotIn("web", saved["state"]["roles"])
            new_run = self.start(config.load())
            self.assertEqual(ui._run(new_run.s["id"])["office_roles"], [])
            current.write_text(current.read_text().replace('label = "Web"', 'label = "Situs kampus"'))
            changed = ui._run(run.s["id"], saved["rev"])
            self.assertIn({"name": "web", "kind": "web", "label": "Situs kampus"}, changed["office_roles"])

    def test_api_and_path_traversal(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.go(run)
        srv = ui.make_server(0)
        port = srv.server_address[1]
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            get = lambda p: urllib.request.urlopen(f"http://127.0.0.1:{port}{p}", timeout=5)
            self.assertIn("tim-ai", get("/").read().decode())
            runs = json.loads(get("/api/runs").read())
            self.assertEqual(runs[0]["status"], "done")
            detail = json.loads(get(f"/api/run/{run.s['id']}").read())
            self.assertEqual(detail["state"]["status"], "done")
            self.assertIn("planner-r0.md", detail["files"]["prompts"])
            self.assertEqual(json.loads(detail["artifacts"]["review.json"])["verdict"], "approve")
            self.assertTrue(any(e["kind"] == "handoff" for e in detail["events"]))
            same = json.loads(get(f"/api/run/{run.s['id']}?rev={detail['rev']}").read())
            self.assertEqual((same["same"], same["busy"], "events" in same), (True, False, False))
            stale = json.loads(get(f"/api/run/{run.s['id']}?rev=lama").read())
            self.assertIn("events", stale)
            self.assertIn("role=planner", get(f"/api/run/{run.s['id']}/file?name=prompts/planner-r0.md").read().decode())
            with self.assertRaises(urllib.error.HTTPError) as cm:
                get(f"/api/run/{run.s['id']}/file?name=../../../../a.txt")
            self.assertEqual(cm.exception.code, 404)
            cm.exception.close()
            req = urllib.request.Request(f"http://127.0.0.1:{port}/api/runs", headers={"Host": "evil.example"})
            with self.assertRaises(urllib.error.HTTPError) as cm:
                urllib.request.urlopen(req, timeout=5)
            self.assertEqual(cm.exception.code, 403)
            cm.exception.close()
        finally:
            srv.shutdown()
            srv.server_close()


class RoleConfigTests(Base):
    def test_dumps_round_trips_real_config(self):
        import tomllib
        raw = tomllib.loads(config.path().read_text())
        self.assertEqual(tomllib.loads(config.dumps(raw)), raw)

    def test_role_api_create_update_delete(self):
        self.cfg({})
        p = self.tmp / "config.toml"
        os.environ["TIM_AI_CONFIG"] = str(p)
        self.addCleanup(os.environ.pop, "TIM_AI_CONFIG", None)
        srv = ui.make_server(0)
        port = srv.server_address[1]
        threading.Thread(target=srv.serve_forever, daemon=True).start()

        def call(method, path, body=None, headers=None):
            h = {"Content-Type": "application/json", **(headers or {})}
            req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=None if body is None else json.dumps(body).encode(), method=method, headers=h)
            try:
                with urllib.request.urlopen(req, timeout=5) as r:
                    return r.status, json.loads(r.read())
            except urllib.error.HTTPError as e:
                with e:
                    return e.code, json.loads(e.read())
        try:
            sec = {"create": True, "label": "Keamanan", "focus": "cari injeksi", "timeout": 600, "chain": [{"agent": "codex", "model": "gpt-x", "effort": "high"}, {"agent": "manual"}]}
            code, data = call("POST", "/api/roles/keamanan", sec)
            self.assertEqual(code, 200, data)
            cfg = config.load(p)
            self.assertEqual(config.chain(cfg, "keamanan"), ["codex", "manual"])
            self.assertEqual(cfg["roles"]["keamanan"]["models"], {"codex": "gpt-x"})
            self.assertEqual(cfg["roles"]["keamanan"]["focus"], "cari injeksi")
            self.assertIn("keamanan", [r["name"] for r in data["roles"]])
            self.assertEqual(call("POST", "/api/roles/keamanan", sec)[0], 409)
            self.assertEqual(call("POST", "/api/roles/implementer", {"chain": [{"agent": "manual"}], "timeout": 60})[0], 400)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "codex", "model": 'x" -c evil'}], "timeout": 60})[0], 400)
            self.assertEqual(call("POST", "/api/roles/Bad-Name", {"create": True, "chain": [{"agent": "codex"}]})[0], 400)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "claude", "model": "opus"}], "timeout": 60}, {"Origin": "http://evil.example"})[0], 403)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "claude"}]}, {"Content-Type": "text/plain"})[0], 403)
            self.assertEqual(config.chain(config.load(p), "reviewer"), ["codex", "agy", "claude", "manual"])
            code, _ = call("POST", "/api/roles/reviewer", {"chain": [{"agent": "claude", "model": "opus"}, {"agent": "codex"}], "timeout": 60})
            self.assertEqual(code, 200)
            self.assertEqual(config.chain(config.load(p), "reviewer"), ["claude", "codex"])
            self.assertEqual(call("DELETE", "/api/roles/reviewer")[0], 400)
            self.assertEqual(call("DELETE", "/api/roles/keamanan")[0], 200)
            self.assertNotIn("keamanan", config.load(p)["roles"])
            self.assertEqual(call("DELETE", "/api/roles/keamanan")[0], 404)
            code, data = call("POST", "/api/settings", {"plan_rounds": 2, "max_rounds": 3})
            self.assertEqual(code, 200, data)
            self.assertEqual((data["plan_rounds"], data["max_rounds"]), (2, 3))
            self.assertEqual(config.load(p)["plan_rounds"], 2)
            self.assertEqual(call("POST", "/api/settings", {"plan_rounds": 9, "max_rounds": 3})[0], 400)
            critic = {"create": True, "kind": "critic", "focus": "cek rencana", "timeout": 300, "chain": [{"agent": "agy"}]}
            self.assertEqual(call("POST", "/api/roles/kritikus", critic)[0], 200)
            self.assertEqual(config.kind(config.load(p), "kritikus"), "critic")
            self.assertEqual(call("POST", "/api/roles/aneh", {**critic, "kind": "penulis"})[0], 400)
            ui._catalog.clear()
            self.addCleanup(ui._catalog.clear)
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/models", timeout=20) as r:
                cat = json.loads(r.read())
            self.assertEqual([m["id"] for m in cat["agy"]["models"]], ["gem-a", "gem-b"])
            self.assertEqual([m["id"] for m in cat["codex"]["models"]], ["gpt-x"])
            self.assertEqual(cat["codex"]["models"][0]["efforts"], ["low", "high"])
            self.assertIn("sonnet", [m["id"] for m in cat["claude"]["models"]])
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "codex", "model": "gpt-hidden"}], "timeout": 60})[0], 400)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "claude", "model": "gem-a"}], "timeout": 60})[0], 400)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "codex", "model": "gpt-x", "effort": "max"}], "timeout": 60})[0], 400)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "codex", "model": "gpt-x", "effort": "high"}, {"agent": "claude", "model": "opus"}], "timeout": 60})[0], 200)
            self.assertEqual(call("POST", "/api/roles/reviewer", {"chain": [{"agent": "codex", "model": "gpt-x"}, {"agent": "claude", "model": "opus"}], "timeout": 90})[0], 200)
        finally:
            srv.shutdown()
            srv.server_close()


class RunApiTests(Base):
    def test_start_approve_cancel_from_dashboard(self):
        self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]})
        os.environ["TIM_AI_CONFIG"] = str(self.tmp / "config.toml")
        self.addCleanup(os.environ.pop, "TIM_AI_CONFIG", None)
        srv = ui.make_server(0)
        port = srv.server_address[1]
        threading.Thread(target=srv.serve_forever, daemon=True).start()

        def post(path, body=None):
            req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=json.dumps(body or {}).encode(), method="POST", headers={"Content-Type": "application/json"})
            try:
                with urllib.request.urlopen(req, timeout=30) as r:
                    return r.status, json.loads(r.read())
            except urllib.error.HTTPError as e:
                with e:
                    return e.code, json.loads(e.read())

        def state(run_id, until):
            deadline = time.time() + 30
            while time.time() < deadline:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/run/{run_id}", timeout=5) as r:
                    d = json.loads(r.read())
                if d["state"]["status"] == until and not d["busy"]:
                    return d
                time.sleep(0.2)
            self.fail(f"status {until} tidak tercapai: {d['state']['status']}")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/repos", timeout=5) as r:
                self.assertEqual(json.loads(r.read()), [])
            self.assertEqual(post("/api/runs", {"repo": str(self.repo), "mode": "run", "feature": ""})[0], 400)
            self.assertEqual(post("/api/runs", {"repo": str(self.tmp), "mode": "run", "feature": "x"})[0], 400)
            code, data = post("/api/runs", {"repo": str(self.repo), "mode": "run", "feature": "--tambah fitur", "verify": ["true"]})
            self.assertEqual(code, 200, data)
            run_id = data["id"]
            d = state(run_id, "waiting_approval")
            self.assertEqual(d["state"]["feature"], "--tambah fitur")
            self.assertEqual(d["state"]["verify"], ["true"])
            self.assertEqual(post(f"/api/run/{run_id}/resume")[0], 200)
            state(run_id, "done")
            self.assertTrue((self.repo / "new.py").exists())
            self.assertEqual(post(f"/api/run/{run_id}/cancel")[0], 400)
            self.assertEqual(post("/api/runs", {"repo": str(self.repo), "mode": "run", "feature": "lagi"})[0], 400)
            git(self.repo, "add", ".")
            git(self.repo, "commit", "-q", "-m", "hasil")
            run2 = post("/api/runs", {"repo": str(self.repo), "mode": "run", "feature": "kedua", "verify": ["true"]})[1]["id"]
            state(run2, "waiting_approval")
            self.assertEqual(post(f"/api/run/{run2}/cancel")[0], 200)
            d = state(run2, "cancelled")
            self.assertEqual(d["state"]["stage"], "done")
            self.assertEqual(post(f"/api/run/{run2}/approve")[0], 400)
            self.assertEqual(post("/api/run/tidak-ada/resume")[0], 404)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_writer_only_agent_rejected_outside_implementer(self):
        p = self.tmp / "config.toml"
        self.cfg({})
        p.write_text(p.read_text().replace("max_rounds", 'writer_only = ["claude"]\nmax_rounds'))
        with self.assertRaises(ValueError):
            config.load(p)
        p.write_text(p.read_text().replace('fallback = ["agy", "claude", "manual"]', 'fallback = ["agy", "manual"]').replace('fallback = ["claude", "manual"]', 'fallback = ["codex", "manual"]'))
        self.assertEqual(config.load(p)["writer_only"], ["claude"])


class AgyEffortTests(Base):
    def argv(self, model, effort):
        cfg = self.cfg({})
        cfg["agents"] = {"claude": ["claude"], "codex": ["codex"], "agy": ["agy"]}
        cfg["roles"]["implementer"]["models"]["agy"] = model
        cfg["roles"]["implementer"]["efforts"]["agy"] = effort
        return agents.build(cfg, "agy", "implementer", self.repo, "P", self.tmp / "o.json", ["npm run lint"], 60)[0]

    def test_model_name_that_carries_effort_gets_no_effort_flag(self):
        self.assertTrue(agents.model_has_effort("gemini-4-neon-high"))
        self.assertTrue(agents.model_has_effort("gemini-4-hydrogen-xhigh"))
        self.assertFalse(agents.model_has_effort("gemini-pro-orchestrator"))
        self.assertFalse(agents.model_has_effort(None))
        a = self.argv("gemini-4-neon-high", "medium")
        self.assertEqual(a[a.index("--model") + 1], "gemini-4-neon-high")
        self.assertNotIn("--effort", a)

    def test_model_without_effort_in_name_still_gets_effort_flag(self):
        a = self.argv("gemini-pro-orchestrator", "medium")
        self.assertEqual(a[a.index("--effort") + 1], "medium")


class DeniedCommandTests(unittest.TestCase):
    LOG = (
        'I1201 14:13:10.844266 runner.go:961] Monitor sir_flash_lite FINISHED: triggered=false, reason="Step 36 runs a routine '
        'local formatter check command (`npm run format:check`), which falls under the routine list"\n'
        'I1201 14:13:10.847841 tool_confirmation_manager.go:222] Print mode: soft-denying tool confirmation "Bash" at step 37\n'
    )

    def test_denied_command_is_read_from_agy_log(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "implementer-r1.out.json.agy.log"
            log.write_text(self.LOG, encoding="utf-8")
            self.assertEqual(agents.denied_command(log), "npm run format:check")
            self.assertIsNone(agents.denied_command(Path(d) / "tidak-ada.log"))
            log.write_text("tidak ada baris langkah\n", encoding="utf-8")
            self.assertIsNone(agents.denied_command(log))
            log.write_text('reason="Step 2 executes `npm run format:check`, which falls squarely under local builds."\n', encoding="utf-8")
            self.assertEqual(agents.denied_command(log), "npm run format:check")

    def test_known_command_replaces_raw_actions_in_message(self):
        msg = agents.denied_message([{"action": "command", "display_name": "Bash"}], False, "npm run format:check")
        self.assertIn("npm run format:check", msg)
        self.assertNotIn("display_name", msg)


class ExtraAllowTests(Base):
    def test_project_allow_commands_reach_the_agy_allowlist(self):
        cfg = self.cfg({})
        cfg["agents"] = {"claude": ["claude"], "codex": ["codex"], "agy": ["agy"]}
        cfg["projects"] = {str(self.repo): {"allow": ["npm run format:check"]}}
        extra = config.allow_commands(cfg, self.repo)
        self.assertEqual(extra, ["npm run format:check"])
        argv = agents.build(cfg, "agy", "implementer", self.repo, "P", self.tmp / "o.json", ["npm run lint"] + extra, 60)[0]
        allow = json.loads(argv[argv.index("--settings") + 1])["permissions"]["allow"]
        self.assertIn("command(npm run format:check)", allow)
        self.assertIn("command(npm run lint)", allow)
        self.assertEqual(argv[argv.index("--log-file") + 1], f"{self.tmp / 'o.json'}.agy.log")
        self.assertEqual(config.allow_commands(cfg, self.tmp / "lain"), [])


class DeniedMessageTests(unittest.TestCase):
    ENV = json.dumps({"status": "SUCCESS", "response": "", "denied_actions": [{"action": "command", "command": "npm run format:check"}]})

    def parse(self, read_only):
        from types import SimpleNamespace
        with self.assertRaises(agents.Denied) as cm:
            agents.parse("agy", SimpleNamespace(out=self.ENV), None, read_only)
        return str(cm.exception)

    def test_denied_message_names_the_refused_command(self):
        for read_only in (True, False):
            self.assertIn("npm run format:check", self.parse(read_only))

    def test_hint_differs_for_read_only_and_writer(self):
        self.assertIn("cukup baca file", self.parse(True))
        writer = self.parse(False)
        self.assertNotIn("cukup baca file", writer)
        self.assertIn("daftar izin", writer)
        self.assertIn("git status", writer)


class CompareUiTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node tidak terpasang")
    def test_logika_murni(self):
        r = subprocess.run(["node", "--test", str(Path(__file__).with_name("compare-ui.test.mjs"))], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
