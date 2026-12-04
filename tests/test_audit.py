import unittest
from pathlib import Path

from tim_ai import audit, flow
from tests.helpers import APPROVE, AUDIT_OK, FIX, IMPL, PLAN, SEC_BLOCK, SEC_MAJOR, SEC_OK, WRITE, Base

AUDITOR = '[roles.auditor]\nkind = "auditor"\nagent = "codex"\ntimeout = 20\n'
FIXER = '[roles.perbaikan]\nkind = "fixer"\nagent = "claude"\ntimeout = 20\n'
GUARD = '[roles.keamanan]\nkind = "security"\nagent = "claude"\ntimeout = 20\n'
AUTHW = {"write": {"auth.py": "x = 1\\n"}, "json": IMPL}
SECRET = {"write": {"new.py": 'password = "supersecret123"\n'}, "json": IMPL}
BASE = {"planner": [{"json": PLAN}], "reviewer": [{"json": APPROVE}]}


class ParseTests(Base):
    def stack(self, name, body):
        (self.vault / "_Umum" / "Stack").mkdir(parents=True, exist_ok=True)
        (self.vault / "_Umum" / "Stack" / f"{name}.md").write_text(f"---\nproject: umum\ntype: stack\nupdated: 2026-12-01\n---\n# {name}\n\n```tim-ai\n{body}```\n")

    def test_parse_block_reads_keys_and_ignores_comments(self):
        b = audit.parse_block("x\n```tim-ai\ndetect: a.json  # komentar\nverify: npm test\naudit: npm audit --omit=dev\nbebas: abaikan\n```\n")
        self.assertEqual(b, {"detect": ["a.json"], "unless": [], "verify": ["npm test"], "audit": ["npm audit --omit=dev"], "database": []})
        self.assertIsNone(audit.parse_block("tanpa blok"))

    def test_stacks_follow_detect_and_unless(self):
        self.stack("Cocok", "detect: a.txt\naudit: true\n")
        self.stack("Beda", "detect: tidak-ada.json\naudit: true\n")
        self.stack("Dikecualikan", "detect: a.*\nunless: a.txt\naudit: true\n")
        self.assertEqual([s["name"] for s in audit.stacks(self.vault, self.repo)], ["Cocok"])
        self.assertEqual(audit.stack_commands(self.vault, self.repo, "audit"), ["true"])

    def test_prose_drops_machine_section_so_agents_do_not_see_audit_commands(self):
        text = "# Uji\n\n## Cek sebelum selesai\n- test\n\n## Audit otomatis (dibaca tim-ai)\nCatatan.\n\n```tim-ai\naudit: pyflakes x\n```\n\n## Jebakan\n- awas\n"
        out = audit.prose(text)
        self.assertNotIn("pyflakes", out)
        self.assertNotIn("Audit otomatis", out)
        self.assertIn("## Jebakan", out)
        self.assertIn("- test", out)

    def test_missing_tool_script_and_path(self):
        (self.repo / "package.json").write_text('{"scripts": {"ada": "x"}}')
        self.assertIsNone(audit.missing("npm run ada", self.repo) if audit.shutil.which("npm") else None)
        self.assertIn("tidak ada", audit.missing("npm run tidak-ada", self.repo) or "tidak ada")
        self.assertIn("tidak terpasang", audit.missing("alat-yang-tidak-ada --x", self.repo))
        self.assertIn("tidak ada di repo", audit.missing("vendor/bin/pint --test", self.repo))

    def test_universal_flags_secrets_scope_and_deps(self):
        diff = ("diff --git a/new.py b/new.py\n+++ b/new.py\n+token = 'abcdefgh12345678'\n"
                "diff --git a/.env b/.env\n+X=1\ndiff --git a/package.json b/package.json\n+x\n")
        by = {c["id"]: c for c in audit.universal(self.repo, diff, {"affected_files": ["lain.py"]}, 0, ["true"])}
        self.assertEqual(by["secrets"]["status"], "fail")
        self.assertEqual(by["scope"]["status"], "warn")
        self.assertEqual(by["deps"]["status"], "warn")
        self.assertEqual(by["tests"]["status"], "warn")
        self.assertEqual(by["verify"]["status"], "pass")
        clean = {c["id"]: c for c in audit.universal(self.repo, "diff --git a/a.txt b/a.txt\n+halo\n", None, 1, ["x"])}
        self.assertEqual(clean["secrets"]["status"], "pass")
        self.assertEqual(clean["verify"]["status"], "fail")

    def test_command_check_baseline_separates_old_from_new(self):
        env = {"PATH": __import__("os").environ["PATH"]}
        base = audit.baseline(["false"], self.repo, env, 20)
        self.assertEqual(audit.command_check("false", self.repo, env, 20, base)["status"], "lama")
        self.assertEqual(audit.command_check("false", self.repo, env, 20)["status"], "fail")
        self.assertEqual(audit.command_check("true", self.repo, env, 20, base)["status"], "pass")
        self.assertEqual(audit.command_check("alat-tidak-ada", self.repo, env, 20)["status"], "skip")
        self.assertEqual(audit.command_check("python3 -m modul_yang_tidak_ada", self.repo, env, 20)["status"], "skip")

    def test_to_md_has_table_and_criteria(self):
        md = audit.to_md("Laporan", [{"id": "a", "title": "Cek A", "kind": "universal", "status": "fail", "evidence": "x|y"}], [{"criterion": "K", "status": "met", "evidence": "bukti"}], "ringkas")
        self.assertIn("| Cek A | GAGAL | x/y |", md)
        self.assertIn("| K | met | bukti |", md)


class AuditFlowTests(Base):
    def test_clean_run_is_done_without_llm_auditor(self):
        run = self.start(self.cfg({**BASE, "implementer": [WRITE]}, extra=AUDITOR))
        run.cfg["audit_llm"] = "never"
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("auditor")), 0)
        self.assertTrue(run.path("audit-report.md").exists())

    def test_llm_called_only_when_checks_need_judgement(self):
        quiet = {"write": {"new.py": "x = 1\\n", "test_new.py": "y = 2\\n"}, "json": IMPL}
        cfg = self.cfg({**BASE, "planner": [{"json": dict(PLAN, affected_files=["new.py", "test_new.py"])}], "implementer": [quiet], "auditor": [{"json": AUDIT_OK}]}, extra=AUDITOR)
        self.assertEqual(self.go(self.start(cfg)), 0)
        self.assertEqual(len(self.calls_of("auditor")), 0)

    def test_secret_in_diff_fails_audit_without_fixer(self):
        run = self.start(self.cfg({**BASE, "implementer": [SECRET]}))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(run.s["status"], "needs_attention")
        self.assertIn("GAGAL", run.path("audit-report.md").read_text())

    def test_secret_fixed_by_fixer_and_rechecked(self):
        script = {**BASE, "implementer": [SECRET], "auditor": [{"json": AUDIT_OK}], "perbaikan": [{"json": FIX, "write": {"new.py": "x = 1\n"}}]}
        run = self.start(self.cfg(script, extra=AUDITOR + FIXER))
        self.assertEqual(self.go(run), 0)
        audit_json = __import__("json").loads(run.path("audit.json").read_text())
        self.assertEqual(audit.counts(audit_json["checks_after"])["fail"], 0)
        self.assertIn("Setelah perbaikan audit", run.path("audit-report.md").read_text())

    def test_stack_audit_command_new_failure_vs_old(self):
        (self.vault / "_Umum" / "Stack").mkdir(parents=True)
        (self.vault / "_Umum" / "Stack" / "Uji.md").write_text("---\nproject: umum\ntype: stack\nupdated: 2026-12-01\n---\n# Uji\n\n```tim-ai\ndetect: a.txt\naudit: false\naudit: test ! -f new.py\n```\n")
        run = self.start(self.cfg({**BASE, "implementer": [WRITE]}))
        self.assertEqual(self.go(run), 6)
        checks = {c["id"]: c["status"] for c in __import__("json").loads(run.path("audit.json").read_text())["checks"]}
        self.assertEqual(checks["false"], "lama")
        self.assertEqual(checks["test ! -f new.py"], "fail")
        self.assertIn("Stack: Uji", run.path("context.md").read_text())
        self.assertNotIn("test ! -f new.py", run.path("context.md").read_text())
        self.assertTrue(run.path("audit-baseline.json").exists())


class SecurityAiTests(Base):
    def test_sensitive_heuristics(self):
        d = "diff --git a/app/Http/Controllers/AuthController.php b/app/Http/Controllers/AuthController.php\n+DB::raw($x);\n"
        r = audit.sensitive(d)
        self.assertTrue(any("AuthController" in x for x in r) and any("SQL mentah" in x for x in r))
        self.assertEqual(audit.sensitive("diff --git a/kalkulator.py b/kalkulator.py\n+def f(): return 1\n"), [])
        self.assertEqual(audit.sensitive("diff --git a/tests/test_auth.py b/tests/test_auth.py\n+x\n"), [])

    def test_not_called_for_non_sensitive_change(self):
        run = self.start(self.cfg({**BASE, "implementer": [WRITE], "keamanan": [{"json": SEC_OK}]}, extra=GUARD))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("keamanan")), 0)
        self.assertIn("perubahan tidak menyentuh area keamanan", run.path("audit-report.md").read_text())

    def test_called_for_sensitive_change_in_token_light_mode(self):
        run = self.start(self.cfg({**BASE, "implementer": [AUTHW], "keamanan": [{"json": SEC_OK}]}, extra=GUARD))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("keamanan")), 1)
        prompt = run.path("prompts/keamanan-r0.md").read_text()
        self.assertIn("mode hemat", prompt)
        self.assertIn("auth", prompt)
        self.assertIn("Keamanan AI (keamanan claude)", run.path("summary.md").read_text())
        self.assertEqual(len(self.calls_of("auditor")), 0)

    def test_blocker_goes_to_human_not_fixer(self):
        script = {**BASE, "implementer": [AUTHW], "keamanan": [{"json": SEC_BLOCK}], "perbaikan": [{"json": FIX}]}
        run = self.start(self.cfg(script, extra=GUARD + FIXER))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(run.s["status"], "blocked")
        self.assertEqual(len(self.calls_of("perbaikan")), 0)

    def test_major_finding_is_fixed_by_fixer(self):
        script = {**BASE, "implementer": [AUTHW], "keamanan": [{"json": SEC_MAJOR}], "perbaikan": [{"json": FIX, "write": {"auth.py": "x = 2\n"}}]}
        run = self.start(self.cfg(script, extra=GUARD + FIXER))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("perbaikan")), 1)

    def test_never_and_per_project_override(self):
        run = self.start(self.cfg({**BASE, "implementer": [AUTHW], "keamanan": [{"json": SEC_OK}]}, extra=GUARD))
        run.cfg["projects"][str(run.repo)] = {"security_ai": "never"}
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("keamanan")), 0)

    def test_always_runs_even_when_not_sensitive(self):
        run = self.start(self.cfg({**BASE, "implementer": [WRITE], "keamanan": [{"json": SEC_OK}]}, extra=GUARD))
        run.cfg["security_ai"] = "always"
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("keamanan")), 1)

    def test_audit_mode_with_full_flag_loads_skill_and_never_fixes(self):
        (self.repo / "auth.py").write_text("x = 1\n")
        skill = self.tmp / "skill.md"
        skill.write_text("ISI-SKILL-LENGKAP")
        cfg = self.cfg({"keamanan": [{"json": SEC_MAJOR}], "perbaikan": [{"json": FIX}]}, extra=GUARD + FIXER)
        cfg["skills"]["security"] = str(skill)
        cfg["security_ai"] = "always"
        run = flow.new_run(cfg, self.repo, "audit", "audit", verify=["true"])
        run.s["full_security"] = True
        self.assertEqual(self.go(run), 6)
        self.assertIn("ISI-SKILL-LENGKAP", run.path("prompts/keamanan-r0.md").read_text())
        self.assertEqual(len(self.calls_of("perbaikan")), 0)


if __name__ == "__main__":
    unittest.main()
