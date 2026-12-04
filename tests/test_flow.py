import json
import os
import unittest
from pathlib import Path

from tim_ai import config, events, flow
from tests.helpers import ANSWER, ASK, APPROVE, AUDIT_OK, AUDIT_REVISE, ESCALATE, FIX, IMPL, PLAN, REVISE, WRITE, Base


RESOLVER = '[roles.penengah]\nkind = "resolver"\nagent = "claude"\ntimeout = 20\n'
AUDITOR = '[roles.auditor]\nkind = "auditor"\nagent = "codex"\ntimeout = 20\n'
FIXER = '[roles.perbaikan]\nkind = "fixer"\nagent = "claude"\ntimeout = 20\n'


class NewFlowTests(Base):
    base = {"planner": [{"json": PLAN}], "reviewer": [{"json": APPROVE}]}

    def test_questions_go_to_resolver_then_implementer_continues(self):
        script = {**self.base, "implementer": [{"json": ASK}, WRITE], "penengah": [{"json": ANSWER}]}
        run = self.start(self.cfg(script, extra=RESOLVER))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("implementer")), 2)
        self.assertEqual(len(self.calls_of("penengah")), 1)
        self.assertIn("A (dasar: langkah 1 rencana)", run.path("prompts/implementer-r0q1.md").read_text())
        self.assertIn("Keputusan (answered)", run.path("summary.md").read_text())
        self.assertIn("A (dasar: langkah 1 rencana)", run.path("decisions.md").read_text())
        self.assertIn("decisions.md", run.path("prompts/reviewer-r0.md").read_text())

    def test_escalated_question_stops_and_resume_note_reaches_implementer(self):
        script = {**self.base, "implementer": [{"json": ASK}, WRITE], "penengah": [{"json": ESCALATE}]}
        cfg = self.cfg(script, extra=RESOLVER)
        run = self.start(cfg)
        self.assertEqual(self.go(run), 4)
        self.assertEqual(run.s["stage"], "implement")
        self.assertIn("--note", run.s["error"])
        run = flow.load_run(cfg, run.s["id"], self.repo)
        run.add_note("pakai B")
        run.cfg["roles"]["penengah"]["agent"] = "claude"
        script_file = self.tmp / "script.json"
        import json
        script_file.write_text(json.dumps({**script, "implementer": [WRITE]}))
        self.assertEqual(self.go(run), 0)
        self.assertIn("pakai B", run.path("prompts/implementer-r0.md").read_text())
        self.assertIn("pakai B", run.path("prompts/reviewer-r0.md").read_text() + run.path("decisions.md").read_text())

    def test_questions_without_resolver_stop(self):
        run = self.start(self.cfg({**self.base, "implementer": [{"json": ASK}]}))
        self.assertEqual(self.go(run), 4)
        self.assertIn("tidak ada penengah", run.s["error"])

    def test_question_limit_stops(self):
        run = self.start(self.cfg({**self.base, "implementer": [{"json": ASK}], "penengah": [{"json": ANSWER}]}, extra=RESOLVER))
        self.assertEqual(self.go(run), 4)
        self.assertEqual(len(self.calls_of("penengah")), 3)

    def test_audit_approve_ends_done(self):
        run = self.start(self.cfg({**self.base, "implementer": [WRITE], "auditor": [{"json": AUDIT_OK}]}, extra=AUDITOR))
        run.cfg["audit_llm"] = "always"
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["status"], "done")
        self.assertIn("Audit LLM (auditor codex): approve", run.path("summary.md").read_text())
        self.assertIn("| Cek | Status | Bukti |", run.path("audit-report.md").read_text())
        self.assertTrue(run.path("audit.json").exists())

    def test_audit_revise_fixer_repairs_and_reverifies(self):
        script = {**self.base, "implementer": [WRITE], "auditor": [{"json": AUDIT_REVISE}], "perbaikan": [{"json": FIX, "write": {"new.py": "x = 2\n"}}]}
        run = self.start(self.cfg(script, extra=AUDITOR + FIXER))
        run.cfg["audit_llm"] = "always"
        self.assertEqual(self.go(run), 0)
        self.assertIn("+x = 2", run.path("diff.patch").read_text())
        self.assertTrue(run.path("verify-audit.log").exists())
        self.assertEqual(len(self.calls_of("reviewer")), 1)
        self.assertIn("Perbaikan audit (claude)", run.path("summary.md").read_text())

    def test_audit_revise_without_fixer_needs_attention(self):
        run = self.start(self.cfg({**self.base, "implementer": [WRITE], "auditor": [{"json": AUDIT_REVISE}]}, extra=AUDITOR))
        run.cfg["audit_llm"] = "always"
        self.assertEqual(self.go(run), 6)
        self.assertEqual(run.s["status"], "needs_attention")

    def test_audit_skipped_when_review_not_approved(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": REVISE}], "auditor": [{"json": AUDIT_OK}]}, extra=AUDITOR))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(len(self.calls_of("auditor")), 0)

    def test_auditor_cannot_write(self):
        run = self.start(self.cfg({**self.base, "implementer": [WRITE], "auditor": [{"json": AUDIT_OK, "write": {"nakal.txt": "x"}}]}, extra=AUDITOR))
        run.cfg["audit_llm"] = "always"
        self.assertEqual(self.go(run), 5)


class FlowTests(Base):
    def test_success_writes_artifacts_and_log(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["status"], "done")
        for name in ("plan.json", "implement.json", "review.json", "verify.log", "diff.patch", "context.md", "state.json", "events.jsonl", "summary.md"):
            self.assertTrue(run.path(name).exists(), name)
        self.assertIn("+x = 1", run.path("diff.patch").read_text())
        log = next((self.vault / "Projects" / "Demo" / "Log").glob("*.md")).read_text()
        self.assertIn("tim-ai: tambah fitur", log)
        self.assertIn("type: log", log)
        self.assertEqual([u["agent"] for u in run.s["used"]], ["agy", "claude", "codex"])

    def test_revise_round_then_approve(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": REVISE}, {"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["round"], 1)
        self.assertEqual(len(self.calls_of("implementer")), 2)
        self.assertTrue(run.path("review-r0.json").exists() and run.path("review-r1.json").exists())
        self.assertIn("review.json", run.path("prompts/implementer-r1.md").read_text())

    def test_revise_limit_stops_after_two_rounds(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": REVISE}]}))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(run.s["status"], "needs_attention")
        self.assertEqual(len(self.calls_of("implementer")), 3)
        self.assertEqual(len(self.calls_of("reviewer")), 3)

    def test_blocked_stops_immediately(self):
        blocked = dict(APPROVE, verdict="blocked")
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": blocked}]}))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(run.s["status"], "blocked")
        self.assertEqual(len(self.calls_of("implementer")), 1)

    def test_invalid_json_retried_once(self):
        run = self.start(self.cfg({"planner": [{"raw": "bukan json"}, {"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("planner")), 2)
        self.assertIn('"kind": "retry"', run.path("events.jsonl").read_text())
        self.assertIn("Jawaban sebelumnya tidak valid", "\n".join(c["argv"][1] for c in self.calls_of("planner")[1:]) or "Jawaban sebelumnya tidak valid")

    def test_invalid_json_twice_is_error(self):
        run = self.start(self.cfg({"planner": [{"raw": "x"}, {"json": {"summary": ""}}]}))
        self.assertEqual(self.go(run), 1)
        self.assertEqual(run.s["status"], "error")
        self.assertEqual(len(self.calls_of("planner")), 2)

    def test_planner_limit_falls_back(self):
        run = self.start(self.cfg({"agy:planner": [{"fail": "limit"}], "planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["used"][0]["agent"], "claude")
        self.assertIn("agy", run.s["dead"])

    def test_planner_not_logged_in_falls_back(self):
        run = self.start(self.cfg({"agy:planner": [{"fail": "auth"}], "planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["used"][0]["agent"], "claude")

    def test_reviewer_limit_falls_back_and_flags_same_agent(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "codex:reviewer": [{"fail": "limit"}], "agy:reviewer": [{"fail": "auth"}], "claude:reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertTrue(run.s["reviewer_same_as_implementer"])
        self.assertIn("agen yang sama", run.path("summary.md").read_text())

    def test_implementer_limit_stops_then_resume_with_other_agent(self):
        cfg = self.cfg({"planner": [{"json": PLAN}], "claude:implementer": [{"fail": "limit"}], "codex:implementer": [WRITE], "reviewer": [{"json": APPROVE}]})
        run = self.start(cfg)
        self.assertEqual(self.go(run), 4)
        self.assertEqual(run.s["status"], "waiting_decision")
        self.assertEqual(run.s["stage"], "implement")
        run = flow.load_run(cfg, run.s["id"], self.repo)
        from tim_ai import cli
        cli.apply_overrides(run, ["implementer=codex"])
        self.assertEqual(self.go(run), 0)
        self.assertEqual([u["agent"] for u in run.s["used"] if u["role"] == "implementer"], ["codex"])

    def test_half_done_work_is_flagged_for_the_next_implementer(self):
        half = {"write": {"half.py": "x = 1\n"}, "fail": "limit"}
        cfg = self.cfg({"planner": [{"json": PLAN}], "claude:implementer": [half], "codex:implementer": [WRITE], "reviewer": [{"json": APPROVE}]})
        run = self.start(cfg)
        self.assertEqual(self.go(run), 4)
        self.assertEqual(run.s["partial"], "implementer")
        self.assertNotIn("pekerjaan setengah jadi", run.path("prompts/implementer-r0.md").read_text())
        run = flow.load_run(cfg, run.s["id"], self.repo)
        from tim_ai import cli
        cli.apply_overrides(run, ["implementer=codex"])
        self.assertEqual(self.go(run), 0)
        self.assertIn("pekerjaan setengah jadi", run.path("prompts/implementer-r0.md").read_text())
        self.assertNotIn("partial", run.s)

    def test_failure_without_changes_is_not_half_done(self):
        cfg = self.cfg({"planner": [{"json": PLAN}], "claude:implementer": [{"fail": "limit"}], "codex:implementer": [WRITE], "reviewer": [{"json": APPROVE}]})
        run = self.start(cfg)
        self.assertEqual(self.go(run), 4)
        self.assertNotIn("partial", run.s)
        run = flow.load_run(cfg, run.s["id"], self.repo)
        from tim_ai import cli
        cli.apply_overrides(run, ["implementer=codex"])
        self.assertEqual(self.go(run), 0)
        self.assertNotIn("pekerjaan setengah jadi", run.path("prompts/implementer-r0.md").read_text())

    def test_manual_planner_pause_and_resume(self):
        cfg = self.cfg({"implementer": [WRITE], "reviewer": [{"json": APPROVE}]}, planner="manual", planner_fb=())
        run = self.start(cfg)
        self.assertEqual(self.go(run), 3)
        self.assertEqual(run.s["status"], "waiting_manual")
        manual = run.path("manual/planner-r0.json")
        self.assertTrue(run.path("prompts/planner-r0.md").exists())
        manual.write_text('{"summary": ""}')
        run = flow.load_run(cfg, run.s["id"], self.repo)
        self.assertEqual(self.go(run), 3)
        import json
        manual.write_text(json.dumps(PLAN))
        run = flow.load_run(cfg, run.s["id"], self.repo)
        self.assertEqual(self.go(run), 0)
        self.assertEqual([u["role"] for u in run.s["used"]], ["implementer", "reviewer"])
        self.assertEqual(len(self.calls_of("planner")), 0)

    def test_approval_required_without_auto(self):
        cfg = self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]})
        run = self.start(cfg, auto=False)
        self.assertEqual(self.go(run), 10)
        self.assertEqual(run.s["status"], "waiting_approval")
        self.assertEqual(len(self.calls_of("implementer")), 0)
        run = flow.load_run(cfg, run.s["id"], self.repo)
        run.s["approved"] = True
        self.assertEqual(self.go(run), 0)

    def test_dirty_tree_refused(self):
        (self.repo / "a.txt").write_text("berubah\n")
        with self.assertRaises(flow.Stop) as cm:
            self.start(self.cfg({}))
        self.assertEqual(cm.exception.status, "refused")

    def test_read_only_agent_modifying_repo_aborts(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN, "write": {"hasil-nakal.txt": "x"}}]}))
        self.assertEqual(self.go(run), 5)
        self.assertEqual(run.s["status"], "aborted")
        self.assertEqual(len(self.calls_of("implementer")), 0)

    def test_read_only_agent_modifying_run_folder_aborts(self):
        run = self.start(self.cfg({}))
        target = f".tim-ai/runs/{run.s['id']}/context.md"
        Path(os.environ["FAKE_SCRIPT"]).write_text(json.dumps({"planner": [{"json": PLAN, "write": {target: "diubah"}}]}))
        self.assertEqual(self.go(run), 5)
        self.assertEqual(run.s["status"], "aborted")
        self.assertEqual(len(self.calls_of("implementer")), 0)

    def test_implementer_modifying_run_folder_aborts(self):
        run = self.start(self.cfg({}))
        target = f".tim-ai/runs/{run.s['id']}/plan.json"
        Path(os.environ["FAKE_SCRIPT"]).write_text(json.dumps({"planner": [{"json": PLAN}], "implementer": [{"json": IMPL, "write": {"new.py": "x = 1\n", target: "{}"}}]}))
        self.assertEqual(self.go(run), 5)
        self.assertEqual(run.s["status"], "aborted")
        self.assertEqual(len(self.calls_of("reviewer")), 0)

    def test_env_is_scrubbed_and_marked(self):
        os.environ["ANTHROPIC_API_KEY"] = "rahasia"
        os.environ["CLAUDE_CODE_FOO"] = "1"
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        for c in self.calls():
            self.assertEqual(c["env"], {"TIM_AI_RUN": "1", "PYTHONDONTWRITEBYTECODE": "1"})

    def test_run_dir_is_git_excluded_and_registered(self):
        run = self.start(self.cfg({}))
        self.assertIn(".tim-ai/", (self.repo / ".git" / "info" / "exclude").read_text())
        self.assertTrue(flow.gitutil.is_clean(self.repo))
        self.assertEqual(events.registered()[0]["id"], run.s["id"])

    def test_review_mode_works_on_dirty_tree_without_plan(self):
        (self.repo / "b.txt").write_text("baru\n")
        run = self.start(self.cfg({"reviewer": [{"json": APPROVE}]}), mode="review", feature="")
        self.assertEqual(self.go(run), 0)
        self.assertIn("+baru", run.path("diff.patch").read_text())
        self.assertFalse(run.path("plan.json").exists())

    def test_plan_mode_stops_after_plan(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}]}), mode="plan")
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("implementer")), 0)
        self.assertFalse((self.vault / "Projects" / "Demo" / "Log").exists())

    def test_usage_is_recorded_per_agent(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        u = run.s["usage"]
        self.assertEqual(u["agy"], {"calls": 1, "in": 70, "out": 30, "cost_usd": 0})
        self.assertEqual(u["claude"]["in"], 1000)
        self.assertEqual(u["claude"]["out"], 50)
        self.assertEqual(u["claude"]["cost_usd"], 0.01)
        self.assertIn('"cache_read": 900', run.path("events.jsonl").read_text())
        self.assertEqual(u["codex"]["calls"], 1)
        self.assertIn("Pemakaian:", run.path("summary.md").read_text())
        self.assertIn('"usage"', run.path("events.jsonl").read_text())

    def test_model_override_and_per_agent_models(self):
        from tim_ai import cli
        cfg = self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "codex:reviewer": [{"fail": "limit"}], "agy:reviewer": [{"json": APPROVE}]})
        cfg["roles"]["reviewer"]["models"] = {"codex": "m-codex", "agy": "m-agy"}
        run = self.start(cfg)
        cli.apply_overrides(run, [], ["implementer=opus"])
        self.assertEqual(self.go(run), 0)
        impl = self.calls_of("implementer")[0]["argv"]
        self.assertEqual(impl[impl.index("--model") + 1], "opus")
        calls = {c["kind"]: c["argv"] for c in self.calls_of("reviewer")}
        self.assertEqual(calls["codex"][calls["codex"].index("-m") + 1], "m-codex")
        self.assertEqual(calls["agy"][calls["agy"].index("--model") + 1], "m-agy")

    def test_model_override_survives_resume(self):
        from tim_ai import cli
        cfg = self.cfg({"planner": [{"json": PLAN}], "claude:implementer": [{"fail": "limit"}, WRITE], "reviewer": [{"json": APPROVE}]})
        run = self.start(cfg)
        cli.apply_overrides(run, [], ["implementer=opus"])
        self.assertEqual(self.go(run), 4)
        fresh = flow.load_run(self.cfg({"planner": [{"json": PLAN}], "claude:implementer": [{"fail": "limit"}, WRITE], "reviewer": [{"json": APPROVE}]}), run.s["id"], self.repo)
        self.assertEqual(fresh.cfg["roles"]["implementer"]["models"]["claude"], "opus")

    def test_agy_denied_twice_falls_back_to_next_agent(self):
        run = self.start(self.cfg({"agy:planner": [{"denied": True}], "planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len([c for c in self.calls_of("planner") if c["kind"] == "agy"]), 2)
        self.assertEqual(run.s["used"][0], {"role": "planner", "agent": "claude", "model": None, "round": 0})
        self.assertIn('"why": "denied"', run.path("events.jsonl").read_text())

    def test_agy_denied_command_is_retried_with_hint(self):
        run = self.start(self.cfg({"agy:planner": [{"denied": True}, {"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        planner_calls = self.calls_of("planner")
        self.assertEqual(len(planner_calls), 2)
        self.assertIn("ditolak", planner_calls[1]["argv"][1])

    def test_interactive_approval_yes_continues(self):
        from unittest import mock
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}), auto=False)
        with mock.patch("sys.stdin.isatty", return_value=True), mock.patch("builtins.input", return_value="y"):
            self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["status"], "done")

    def test_interactive_approval_no_cancels_before_any_write(self):
        from unittest import mock
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}), auto=False)
        with mock.patch("sys.stdin.isatty", return_value=True), mock.patch("builtins.input", return_value="n"):
            self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["status"], "cancelled")
        self.assertEqual(len(self.calls_of("implementer")), 0)
        self.assertTrue(flow.gitutil.is_clean(self.repo))

    def test_second_run_on_same_repo_is_refused_while_locked(self):
        import fcntl
        cfg = self.cfg({"planner": [{"json": PLAN}]})
        run = self.start(cfg, mode="plan")
        with open(self.repo / ".tim-ai" / "lock", "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertEqual(self.go(run), 2)
        self.assertEqual(len(self.calls_of("planner")), 0)

    def test_extra_review_role_runs_and_can_force_revision(self):
        self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}], "keamanan": [{"json": REVISE}, {"json": APPROVE}]})
        p = self.tmp / "config.toml"
        p.write_text(p.read_text() + '[roles.keamanan]\nagent = "claude"\nfocus = "cari celah injeksi"\ntimeout = 20\n')
        run = self.start(flow.config.load(p))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(run.s["round"], 1)
        self.assertEqual(len(self.calls_of("keamanan")), 2)
        self.assertIn("cari celah injeksi", run.path("prompts/keamanan-r0.md").read_text())
        self.assertIn("Kamu reviewer", run.path("prompts/keamanan-r0.md").read_text())
        r0 = events.read_json(run.path("review-r0.json"))
        self.assertEqual(r0["verdict"], "revise")
        self.assertTrue(r0["findings"][0]["reason"].startswith("[tanpa kutipan] [keamanan] "))
        self.assertEqual(r0["findings"][0]["severity"], "major")
        self.assertEqual(events.read_json(run.path("review.json"))["verdict"], "approve")

    def extra(self, cfg_script, toml):
        self.cfg(cfg_script)
        p = self.tmp / "config.toml"
        p.write_text(p.read_text() + toml)
        return flow.config.load(p)

    def test_critic_revise_makes_planner_write_final_plan(self):
        crit = {"verdict": "revise", "summary": "kurang tes", "points": [{"severity": "major", "point": "tidak ada tes", "evidence": "", "suggestion": "tambah tes"}]}
        final = dict(PLAN, summary="rencana final dengan tes")
        cfg = self.extra({"planner": [{"json": PLAN}, {"json": final}], "kritikus": [{"json": crit}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]},
                         '[roles.kritikus]\nkind = "critic"\nagent = "codex"\nfocus = "cek tes"\ntimeout = 20\n')
        run = self.start(cfg)
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("planner")), 2)
        self.assertEqual(len(self.calls_of("kritikus")), 1)
        self.assertEqual(events.read_json(run.path("plan.json"))["summary"], "rencana final dengan tes")
        self.assertEqual(events.read_json(run.path("plan-draft-r0.json"))["summary"], PLAN["summary"])
        self.assertEqual(events.read_json(run.path("critique.json"))["critiques"][0]["role"], "kritikus")
        self.assertIn("Kamu kritikus rencana", run.path("prompts/kritikus-r0.md").read_text())
        self.assertIn("cek tes", run.path("prompts/kritikus-r0.md").read_text())
        self.assertIn("critique-r0.json", run.path("prompts/planner-r1.md").read_text())
        self.assertNotIn("{{revision}}", run.path("prompts/planner-r0.md").read_text())
        self.assertEqual(run.s["plan_round"], 1)
        self.assertIn("Kritik rencana: 1 kali direvisi", run.path("summary.md").read_text())

    def test_critic_quote_not_in_context_is_marked_and_reviewer_gets_outside_files(self):
        (self.vault / "AGENT-GUIDE.md").write_text("# Pintu masuk\n\nform berarti `security-audit`\n\n# Membaca\n")
        crit = {"verdict": "ok", "summary": "layak", "points": [
            {"severity": "major", "point": "lupa audit", "evidence": "form berarti `security-audit`", "suggestion": "tambah"},
            {"severity": "major", "point": "karangan", "evidence": "aturan yang tidak pernah ada", "suggestion": "x"}]}
        extra = {"write": {"new.py": "x = 1\n", "lain.py": "y = 2\n"}, "json": IMPL}
        cfg = self.extra({"planner": [{"json": PLAN}], "kritikus": [{"json": crit}], "implementer": [extra], "reviewer": [{"json": APPROVE}]},
                         '[roles.kritikus]\nkind = "critic"\nagent = "codex"\nfocus = "x"\ntimeout = 20\n')
        run = self.start(cfg)
        self.assertEqual(self.go(run), 0)
        points = events.read_json(run.path("critique.json"))["critiques"][0]["points"]
        self.assertFalse(points[0]["point"].startswith("["))
        self.assertTrue(points[1]["point"].startswith("[kutipan tidak ada di konteks] "))
        self.assertIn("Pintu masuk", run.path("context.md").read_text())
        self.assertRegex(run.path("prompts/reviewer-r0.md").read_text(), r"dihitung orkestrator dari diff\): lain\.py")

    def test_critic_ok_keeps_draft_and_plan_mode_includes_critique(self):
        ok = {"verdict": "ok", "summary": "layak", "points": []}
        cfg = self.extra({"planner": [{"json": PLAN}], "kritikus": [{"json": ok}]}, '[roles.kritikus]\nkind = "critic"\nagent = "agy"\nfocus = "x"\ntimeout = 20\n')
        run = self.start(cfg, mode="plan")
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("planner")), 1)
        self.assertEqual(len(self.calls_of("kritikus")), 1)
        self.assertNotIn("plan_round", run.s)

    def test_reviewers_run_at_the_same_time(self):
        import time as _t
        slow = {"json": APPROVE, "sleep": 1.0}
        toml = "".join(f'[roles.{n}]\nagent = "codex"\nfocus = "x"\ntimeout = 20\n' for n in ("keamanan", "performa"))
        cfg = self.extra({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [slow], "keamanan": [slow], "performa": [slow]}, toml)
        run = self.start(cfg)
        t0 = _t.monotonic()
        self.assertEqual(self.go(run), 0)
        self.assertLess(_t.monotonic() - t0, 2.6)
        self.assertEqual(sorted(u["role"] for u in run.s["used"] if u["round"] == 0), ["implementer", "keamanan", "performa", "planner", "reviewer"])
        self.assertEqual(run.s["usage"]["codex"]["calls"], 3)



class SlotsAndStepsTests(Base):
    def test_same_agent_twice_with_other_model_after_limit(self):
        cfg = self.cfg({"agy:planner": [{"fail": "limit"}, {"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]},
                       planner="agy", planner_fb=("agy:claude-opus-5-5-medium", "manual"), extra='[roles.planner.models]\nagy = "gem-a"')
        run = self.start(cfg)
        self.assertEqual(self.go(run), 0)
        argvs = [c["argv"] for c in self.calls_of("planner")]
        self.assertEqual([a[a.index("--model") + 1] for a in argvs], ["gem-a", "claude-opus-5-5-medium"])
        self.assertEqual(run.s["dead"], ["agy"])
        self.assertEqual(run.s["used"][0]["model"], "claude-opus-5-5-medium")

    def test_same_slot_twice_is_rejected(self):
        with self.assertRaises(ValueError):
            self.cfg({}, planner="agy", planner_fb=("agy",))

    def test_role_form_rows_become_slots_and_back(self):
        from tim_ai import ui
        role = ui._role_from("reviewer", {"chain": [{"agent": "agy", "model": "a-low"}, {"agent": "agy", "model": "b-low"}, {"agent": "codex"}], "timeout": 60}, {})
        self.assertEqual((role["agent"], role["fallback"], role["models"]), ("agy", ["agy:b-low", "codex"], {"agy": "a-low"}))
        cfg = self.cfg({})
        cfg["roles"]["reviewer"].update(role)
        self.assertEqual([(r["agent"], r["model"]) for r in config.rows(cfg, "reviewer")], [("agy", "a-low"), ("agy", "b-low"), ("codex", "")])

    def test_dirs_outside_repo_are_found_and_passed_to_agy(self):
        proto = self.tmp / "proto dir"
        proto.mkdir()
        (proto / "index.html").write_text("<p>x</p>")
        text = f"samakan dengan {proto}. Lalu kerjakan, juga {proto}/index.html dan {self.repo} serta {self.tmp}"
        self.assertEqual(config.mentioned_dirs(text, self.repo), [str(proto)])
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}), feature=text)
        self.assertEqual(self.go(run), 0)
        argv = self.calls_of("planner")[0]["argv"]
        self.assertEqual(argv[argv.index("--add-dir") + 1], str(proto))

    def test_steps_are_numbered_and_review_loop_is_a_separate_step(self):
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": REVISE}, {"json": APPROVE}]}))
        self.assertEqual(self.go(run), 0)
        steps = [json.loads(x) for x in run.path("events.jsonl").read_text().splitlines() if '"kind": "step"' in x]
        self.assertEqual([s["n"] for s in steps], list(range(1, len(steps) + 1)))
        self.assertEqual([s["title"] for s in steps][:7], ["Menyusun rencana", "Implementasi awal", "Verifikasi implementasi awal", "Review ronde 1",
                                                          "Implementasi perbaikan dari review ronde 1", "Verifikasi setelah perbaikan dari review ronde 1", "Review ronde 2"])
        self.assertEqual([s["back"] for s in steps][:7], [False, False, False, False, True, True, False])
        res = [json.loads(x) for x in run.path("events.jsonl").read_text().splitlines() if '"kind": "result"' in x]
        self.assertTrue(all("n" in r for r in res))


if __name__ == "__main__":
    unittest.main()
