import fcntl
import json

from tim_ai import events, flow, migrations
from tests.helpers import APPROVE, PLAN, REVISE, WRITE, Base, git


def roles(**kinds):
    return "".join(f'[roles.{name}]\nkind = "{kind}"\nagent = "codex"\ntimeout = 20\n' for name, kind in kinds.items())


PRODUCT = {**PLAN, "features": [{"name": "fitur", "priority": "high", "done_criteria": ["kriteria PM"]}],
           "components": ["backend"], "api": False, "database": False, "ui": False}
PLANNERS = roles(pm="product", arsitek="architect", desainer="designer")
LEAD = roles(tech_lead="tech_lead")
FIELD = {"name": "id", "type": "integer", "required": True}
ENDPOINT = {"method": "GET", "path": "/api/items", "request": [], "response": [FIELD]}
BINDING = {"component": "backend", "source": "routes.py", "path_literal": "/api/items", "manifest": "contract-observed.json"}


class PlanningTests(Base):
    def test_planners_run_in_order_and_merge_their_results(self):
        db = dict(PLAN, affected_files=["db.py"])
        ui = dict(PLAN, affected_files=["screen.dart"])
        script = {"pm": [{"json": dict(PRODUCT, database=True, ui=True)}], "arsitek": [{"json": db}], "desainer": [{"json": ui}]}
        run = self.start(self.cfg(script, extra=PLANNERS), mode="plan")
        self.assertEqual(self.go(run), 0)
        self.assertEqual([c["role"] for c in self.calls()], ["pm", "arsitek", "desainer"])
        self.assertEqual(events.read_json(run.path("desain.json")), ui)
        self.assertEqual(events.read_json(run.path("arsitektur.json")), db)
        plan = events.read_json(run.path("plan.json"))
        self.assertEqual(plan["affected_files"], ["new.py", "db.py", "screen.dart"])
        self.assertIn("kriteria PM", plan["done_criteria"])

    def test_small_request_only_calls_product_manager(self):
        run = self.start(self.cfg({"pm": [{"json": PRODUCT}]}, extra=PLANNERS), mode="plan")
        self.assertEqual(self.go(run), 0)
        self.assertEqual([c["role"] for c in self.calls()], ["pm"])


class LeadTests(Base):
    def test_ui_review_reaches_lead_and_design_revision_goes_to_designer(self):
        script = {
            "pm": [{"json": dict(PRODUCT, ui=True)}],
            "desainer": [{"json": PLAN}, {"json": REVISE}, {"json": PLAN}, {"json": APPROVE}],
            "implementer": [WRITE],
            "tech_lead": [{"json": dict(REVISE, revision_target="desainer")}, {"json": dict(APPROVE, revision_target="")}],
        }
        run = self.start(self.cfg(script, extra=PLANNERS + LEAD))
        self.assertEqual(self.go(run), 0)
        self.assertEqual(len(self.calls_of("pm")), 1)
        self.assertEqual(len(self.calls_of("desainer")), 4)
        self.assertNotIn("reviewer", [c["role"] for c in self.calls()])
        self.assertIn("design-review-r0.json", run.path("prompts/tech_lead-r0.md").read_text())
        self.assertIn("review.json", run.path("prompts/desainer-rreview1.md").read_text())
        self.assertEqual(events.read_json(run.path("review-r0.json"))["revision_target"], "desainer")

    def test_lead_cannot_route_to_inactive_role(self):
        script = {"pm": [{"json": PRODUCT}], "implementer": [WRITE],
                  "tech_lead": [{"json": dict(REVISE, revision_target="desainer")}]}
        run = self.start(self.cfg(script, extra=PLANNERS + LEAD))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(len(self.calls_of("implementer")), 1)
        self.assertEqual(self.calls_of("desainer"), [])


class QATests(Base):
    def test_failed_test_reaches_lead_and_routes_back_to_qa(self):
        test = {"summary": "test fitur", "files_changed": ["tests/test_new.py"],
                "tests": [{"command": "true", "status": "fail", "details": "fixture salah"}]}
        passed = {**test, "tests": [dict(test["tests"][0], status="pass", details="berhasil")]}
        script = {
            "planner": [{"json": PLAN}], "implementer": [WRITE],
            "qa": [{"json": test, "write": {"tests/test_new.py": "assert False\n"}},
                   {"json": passed, "write": {"tests/test_new.py": "assert True\n"}}],
            "tech_lead": [{"json": dict(REVISE, revision_target="qa")}, {"json": dict(APPROVE, revision_target="")}],
        }
        run = self.start(self.cfg(script, extra=LEAD + roles(qa="qa")), verify=("python tests/test_new.py",))
        self.assertEqual(self.go(run), 0)
        self.assertEqual([c["role"] for c in self.calls()], ["planner", "implementer", "qa", "tech_lead", "qa", "tech_lead"])
        self.assertIn("exit 1", run.path("verify-r0.log").read_text())
        self.assertIn("exit 0", run.path("verify-r1.log").read_text())
        self.assertIn("qa.json", run.path("prompts/tech_lead-r0.md").read_text())
        self.assertEqual(events.read_json(run.path("qa.json")), passed)

    def test_approval_cannot_hide_failing_qa(self):
        script = {"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}],
                  "qa": [{"json": {"summary": "gagal", "files_changed": [],
                                   "tests": [{"command": "true", "status": "fail", "details": "gagal"}]}}]}
        run = self.start(self.cfg(script, extra=roles(qa="qa")))
        self.assertEqual(self.go(run), 6)
        self.assertEqual(events.read_json(run.path("review.json"))["verdict"], "blocked")


class ContractTests(Base):
    def run_contract(self, field):
        endpoint = {**ENDPOINT, "bindings": [BINDING]}
        manifest = {**ENDPOINT, "response": [field]}
        impl = {**WRITE, "write": {**WRITE["write"], "routes.py": 'router.get("/api/items")\n',
                                  BINDING["manifest"]: json.dumps({"endpoints": [manifest]})}}
        script = {"pm": [{"json": dict(PRODUCT, api=True)}],
                  "arsitek": [{"json": dict(PLAN, contract=[endpoint])}],
                  "implementer": [impl], "reviewer": [{"json": APPROVE}]}
        run = self.start(self.cfg(script, extra=PLANNERS))
        result = self.go(run)
        self.assertEqual(events.read_json(run.path("contract.json")), {"endpoints": [endpoint]})
        self.assertIn(str(run.path("contract.json")), run.path("prompts/implementer-r0.md").read_text())
        return run, result

    def test_matching_contract_reaches_review(self):
        run, result = self.run_contract(FIELD)
        self.assertEqual(result, 0)
        self.assertEqual(events.read_json(run.path("contract-check.json"))[0]["status"], "pass")

    def test_wrong_response_type_blocks_approval(self):
        run, result = self.run_contract(dict(FIELD, type="string"))
        self.assertEqual(result, 6)
        self.assertIn("skema response berbeda", run.path("verify.log").read_text())

    def test_database_stack_runs_before_review(self):
        stack = self.vault / "_Umum" / "Stack"
        stack.mkdir(parents=True)
        (stack / "Laravel.md").write_text(" ```tim-ai\n detect: a.txt\n database: false\n```\n")
        run = self.start(self.cfg({"planner": [{"json": PLAN}], "implementer": [WRITE], "reviewer": [{"json": APPROVE}]}))
        self.assertEqual(self.go(run), 6)
        self.assertIn("exit 1", run.path("database.log").read_text())

    def test_checks_duplicate_columns_and_keys_and_missing_foreign_key(self):
        source = """function up() {
          Schema::create('items', function ($table) {
            $table->string('slug')->unique();
            $table->string('slug');
            $table->unique('slug');
            $table->foreignId('owner_id');
            $table->foreignId('group_id')->constrained();
            $table->index('unknown');
          });
        }
        function down() { Schema::dropIfExists('items'); }"""
        self.assertEqual(set(migrations.errors(source)), {
            "items: kolom ganda slug", "items: unique ganda untuk slug",
            "items: foreignId owner_id tanpa foreign key",
            "items: index menunjuk kolom yang tidak dideklarasikan: unknown",
        })


class MultiRepoTests(Base):
    def group(self):
        repos = {"backend": self.repo}
        for component in ("mobile", "web"):
            repo = repos[component] = self.tmp / component
            repo.mkdir()
            git(repo, "init", "-q")
            (repo / "a.txt").write_text(component)
            git(repo, "add", ".")
            git(repo, "commit", "-qm", "awal")
        return repos

    def test_targets_only_active_repos_and_revises_one_component(self):
        repos = self.group()
        mobile = dict(BINDING, component="mobile", source="client.dart")
        api = {"endpoints": [ENDPOINT]}
        backend_write = {**WRITE, "write": {"routes.py": 'router.get("/api/items")\n', BINDING["manifest"]: json.dumps(api)}}
        mobile_write = {**WRITE, "write": {"client.dart": 'client.get("/api/items");\n', BINDING["manifest"]: json.dumps(api)}}
        finding = dict(REVISE["findings"][0], file="mobile/client.dart", evidence='client.get("/api/items");')
        script = {
            "pm": [{"json": dict(PRODUCT, api=True, components=["backend", "mobile"], affected_files=["backend/routes.py", "mobile/client.dart"])}],
            "arsitek": [{"json": dict(PLAN, contract=[{**ENDPOINT, "bindings": [BINDING, mobile]}])}],
            "backend": [backend_write], "mobile": [mobile_write],
            "qa": [{"json": {"summary": "lulus", "files_changed": [],
                             "tests": [{"command": "test", "status": "pass", "details": "lulus"}]}}],
            "tech_lead": [{"json": dict(REVISE, findings=[finding], revision_target="mobile")},
                          {"json": dict(APPROVE, revision_target="")}],
        }
        cfg = self.cfg(script, extra=PLANNERS + LEAD + roles(backend="backend", mobile="mobile", web="web", qa="qa"))
        cfg["repos"][str(self.repo)] = {c: str(p) for c, p in repos.items()}
        cfg["projects"] = {
            str(repos["backend"]): {"verify": ["test -f routes.py", "echo build-backend"]},
            str(repos["mobile"]): {"verify": ["test -f client.dart", "echo build-mobile"]},
            str(repos["web"]): {"verify": ["false"]},
        }
        run = self.start(cfg, verify=())
        self.assertEqual(self.go(run), 0, run.s)
        self.assertEqual([c["cwd"] for c in self.calls_of("mobile")], [str(repos["mobile"])] * 2)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertEqual([c["cwd"] for c in self.calls_of("qa")], [str(repos["backend"]), str(repos["mobile"])] * 2)
        self.assertFalse(self.calls_of("web"))
        self.assertEqual(events.read_json(run.path("review-r0.json"))["findings"][0]["reason"], finding["reason"])
        self.assertIn("build-mobile", run.path("verify-mobile.log").read_text())
        self.assertIn("build-backend", run.path("verify-backend.log").read_text())
        self.assertNotIn("false", run.path("verify.log").read_text())
        self.assertTrue(run.path("diff-mobile.patch").exists())
        self.assertTrue(run.path("audit-mobile.json").exists())
        self.assertTrue(run.path("qa-mobile.json").exists())
        self.assertFalse(run.path("diff-web.patch").exists())
        self.assertEqual([item["status"] for item in events.read_json(run.path("contract-check.json"))], ["pass", "pass"])

    def test_failed_writer_cannot_modify_other_repo(self):
        repos = self.group()
        script = {"pm": [{"json": PRODUCT}],
                  "backend": [{"write": {str(repos["mobile"] / "a.txt"): "ubah"}, "fail": "limit"}]}
        cfg = self.cfg(script, extra=PLANNERS + roles(backend="backend"))
        cfg["repos"][str(self.repo)] = {c: str(p) for c, p in repos.items()}
        run = self.start(cfg)
        self.assertEqual(self.go(run), 5)
        self.assertIn("di luar tanggung jawab peran", run.s["error"])

    def test_secondary_lock_refuses_the_group_and_releases_anchor_lock(self):
        repos = self.group()
        cfg = self.cfg({"pm": [{"json": PRODUCT}]}, extra=PLANNERS)
        cfg["repos"][str(self.repo)] = {c: str(p) for c, p in repos.items()}
        run = self.start(cfg, mode="plan")
        with (repos["mobile"] / ".tim-ai" / "lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertEqual(self.go(run), 2)
            self.assertFalse(flow.busy(self.repo))
            self.assertEqual(self.calls(), [])
        self.assertEqual(self.go(run), 0)

    def test_resume_keeps_repo_locations_and_completed_writers(self):
        repos = self.group()
        script = {"pm": [{"json": dict(PRODUCT, components=["backend", "mobile"])}], "arsitek": [{"json": PLAN}],
                  "backend": [WRITE], "codex:mobile": [{"fail": "limit"}], "claude:mobile": [WRITE],
                  "reviewer": [{"json": APPROVE}]}
        cfg = self.cfg(script, extra=PLANNERS + roles(backend="backend", mobile="mobile"))
        cfg["repos"][str(self.repo)] = {c: str(p) for c, p in repos.items()}
        run = self.start(cfg)
        self.assertEqual(self.go(run), 4)
        cfg["repos"].clear()
        resumed = flow.load_run(cfg, run.s["id"], self.repo)
        resumed.s["roles"]["mobile"]["chain"] = ["claude"]
        self.assertEqual(self.go(resumed), 0)
        self.assertEqual(len(self.calls_of("backend")), 1)
        self.assertEqual([c["cwd"] for c in self.calls_of("mobile")], [str(repos["mobile"])] * 2)
