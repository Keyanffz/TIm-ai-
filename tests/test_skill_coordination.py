import json
import os
import threading
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import urlopen
from unittest.mock import patch

from tim_ai import events, flow, skills, ui, vault
from tests.helpers import APPROVE, PLAN, WRITE, Base
from tests.test_coordination import REPORT, assignments, msg
from tests.test_team import PLANNERS, PRODUCT, roles


def pick(key, reason):
    return {"id": key, "reason": reason}


class SkillCoordinationTests(Base):
    def skill(self, key, body):
        path = self.tmp / "guides" / key / "SKILL.md"
        path.parent.mkdir(parents=True)
        path.write_text(f"---\nname: {key}\ndescription: >\n  Panduan uji\n  untuk {key}\n---\n\n{body}\n", encoding="utf-8")
        return path

    def test_pm_dispatches_skills_then_records_open_and_close_in_vault(self):
        initial = pick("layout", "Memeriksa susunan layar")
        extra = pick("copy", "Menulis label ketika data belum ada")
        assigned = assignments("web", "backend")
        assigned["json"]["tasks"][0]["skills"] = [initial]
        assigned["json"]["tasks"][1]["skills"] = []
        invalid = assignments("web", "backend")
        invalid["json"]["tasks"][0]["skills"] = [pick("unknown", "Panduan tidak terpasang")]
        invalid["json"]["tasks"][1]["skills"] = []
        product = dict(PRODUCT, components=["web", "backend"], ui=True, journal_open="Target awal PM adalah menampilkan daftar acara.",
                       role_skills=[{"role": "desainer", "skills": [initial]}])
        need = {"json": dict(WRITE["json"], files_changed=[], questions=[
            {"to": "", "question": "Perlu panduan menulis label kondisi kosong.", "options": []},
        ])}
        script = {
            "pm": [{"json": product}, invalid, assigned,
                   msg("decide", "Tambahkan panduan copy", before="Daftar kosong tanpa pesan",
                       after="Tampilkan pesan saat daftar kosong", reason="Pengguna perlu tahu langkah selanjutnya", skills=[extra]), REPORT],
            "arsitek": [{"json": PLAN}],
            "desainer": [{"json": PLAN}, {"json": APPROVE}],
            "web": [need, WRITE], "backend": [WRITE], "reviewer": [{"json": APPROVE}],
        }
        cfg = self.cfg(script, extra=PLANNERS + roles(web="web", backend="backend"))
        cfg.update(pm_coordination=True, pm_skills_and_journal=True, skills={
            key: str(self.skill(key, f"ISI_PANDUAN_{key.upper()}")) for key in ("layout", "copy", "unused")
        })
        run = self.start(cfg, auto=False)
        self.assertEqual(self.go(run), 10, run.s)
        main = vault.find_project(self.vault, self.repo)
        log = vault.log_path(main)
        started = log.read_text()
        self.assertIn("Target awal PM", started)
        self.assertNotIn("Fitur selesai", started)
        run = flow.load_run(cfg, run.s["id"], self.repo)
        run.s["approved"] = True
        self.assertEqual(self.go(run), 0, run.s)
        board = events.read_json(run.path("team.json"))
        self.assertEqual(board["rounds"]["0"]["tasks"]["web"]["skills"], [initial, extra])
        self.assertEqual(board["rounds"]["0"]["tasks"]["backend"]["skills"], [])
        for name, wanted in {
            "pm-r0.md": (), "pm-rassign0.md": (), "desainer-r0.md": ("LAYOUT",),
            "web-r0task0.md": ("LAYOUT",), "web-r0task1.md": ("LAYOUT", "COPY"), "backend-r0task0.md": (),
        }.items():
            with self.subTest(prompt=name):
                prompt = run.path(f"prompts/{name}").read_text()
                self.assertIn("Aturan yang berlaku untuk semua peran", prompt)
                for key in ("LAYOUT", "COPY", "UNUSED"):
                    self.assertEqual(f"ISI_PANDUAN_{key}" in prompt, key in wanted)
        self.assertIn("Panduan uji untuk unused", run.path("prompts/pm-rassign0.md").read_text())
        self.assertIn("Skill tidak tersedia: unknown", run.path("events.jsonl").read_text())
        loaded = [e for line in run.path("events.jsonl").read_text().splitlines()
                  if (e := json.loads(line))["kind"] == "skills_loaded"]
        self.assertEqual([[p["id"] for p in e["skills"]] for e in loaded if e["role"] == "web"], [["layout"], ["layout", "copy"]])
        finished = log.read_text()
        self.assertIn("Daftar acara diuji", finished)
        self.assertIn("Pengguna perlu tahu langkah selanjutnya", finished)
        self.assertEqual(finished.count("mulai (PM)"), 1)
        self.assertEqual(finished.count("selesai (PM)"), 1)
        self.assertIn("Fitur selesai", run.path("pm-report.md").read_text())
        self.assertEqual(vault.write_log(main, f"tim-ai {run.s['id']} selesai (PM)", ["abaikan"], unique=True), log)
        self.assertEqual(log.read_text(), finished)

    def test_log_failure_can_resume_without_recalling_pm_and_filters_credentials(self):
        script = {
            "pm": [{"json": dict(PRODUCT, journal_open="Siapkan daftar acara.", role_skills=[])},
                   {"json": {"summary": "PM membagi tugas", "tasks": [
                       {"role": "backend", "assignment": "Tangani daftar", "depends_on": [], "skills": []},
                   ]}},
                   {"json": {"summary": "Fitur siap", "results": ["Uji lulus.\n# catatan", "token = 'rahasia-panjang'"], "remaining": []}}],
            "backend": [WRITE], "reviewer": [{"json": APPROVE}],
        }
        cfg = self.cfg(script, extra=PLANNERS + roles(backend="backend"))
        cfg.update(pm_coordination=True, pm_skills_and_journal=True)
        run = self.start(cfg)
        write_log = vault.write_log

        def open_only(main, headline, bullets, **kwargs):
            if "selesai" in headline:
                raise PermissionError("simulasi izin log")
            return write_log(main, headline, bullets, **kwargs)

        with patch.object(vault, "write_log", side_effect=open_only):
            self.assertEqual(self.go(run), 4)
        self.assertEqual(run.s["stage"], "summary")
        self.assertEqual(len(self.calls_of("pm")), 3)
        resumed = flow.load_run(cfg, run.s["id"], self.repo)
        self.assertEqual(self.go(resumed), 0, resumed.s)
        self.assertEqual(len(self.calls_of("pm")), 3)
        log = Path(resumed.s["pm_journal"]["selesai"]).read_text()
        self.assertIn("Uji lulus. # catatan", log)
        self.assertNotIn("rahasia-panjang", log)
        self.assertEqual(log.count("mulai (PM)"), 1)

    def test_catalog_api_returns_metadata_and_opens_only_known_skill(self):
        guide = self.skill("contoh", "ISI_PANDUAN")
        missing = self.tmp / "missing" / "SKILL.md"
        self.cfg({})
        cfg_path = self.tmp / "config.toml"
        with cfg_path.open("a", encoding="utf-8") as file:
            file.write(f'\n[skills]\n"demo:contoh" = "{guide}"\nmissing = "{missing}"\n')
        with patch.dict(os.environ, {"TIM_AI_CONFIG": str(cfg_path)}), patch.object(Path, "home", return_value=self.tmp):
            srv = ui.make_server(0)
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            try:
                base = f"http://127.0.0.1:{srv.server_address[1]}"
                with patch.object(skills, "read", wraps=skills.read) as body_read:
                    with urlopen(base + "/api/skills", timeout=5) as response:
                        items = {item["id"]: item for item in json.load(response)}
                    self.assertEqual(items["demo:contoh"]["description"], "Panduan uji untuk contoh")
                    self.assertFalse(items["missing"]["available"])
                    body_read.assert_not_called()
                    with urlopen(base + "/api/skills/demo%3Acontoh", timeout=5) as response:
                        self.assertIn(b"ISI_PANDUAN", response.read())
                    body_read.assert_called_once()
                for key in ("missing", "fake", "..%2Fconfig.toml"):
                    with self.assertRaises(HTTPError) as error:
                        urlopen(base + f"/api/skills/{key}", timeout=5)
                    self.assertEqual(error.exception.code, 404)
                    error.exception.close()
            finally:
                srv.shutdown()
                srv.server_close()
