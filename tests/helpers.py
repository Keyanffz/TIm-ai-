import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
from tim_ai import config, flow  # noqa: E402

FAKE = ROOT / "tests" / "fake_agent.py"
PLAN = {"summary": "tambah fungsi", "steps": [{"title": "tulis", "detail": "buat new.py"}], "affected_files": ["new.py"], "done_criteria": ["file ada"], "risks": []}
IMPL = {"summary": "new.py dibuat", "files_changed": ["new.py"], "unfinished": [], "questions": []}
ASK = {"summary": "berhenti bertanya", "files_changed": [], "unfinished": [], "questions": [{"question": "nama fungsi A atau B?", "options": ["A", "B"]}]}
ANSWER = {"summary": "dijawab", "answers": [{"question": "nama fungsi A atau B?", "decision": "answered", "answer": "A", "basis": "langkah 1 rencana"}]}
ESCALATE = {"summary": "tidak diputuskan", "answers": [{"question": "nama fungsi A atau B?", "decision": "escalate", "answer": "", "basis": "menyangkut desain API"}]}
FIX = {"summary": "temuan audit diperbaiki", "files_changed": ["new.py"], "unfinished": [], "questions": []}
AUDIT_OK = {"verdict": "approve", "summary": "layak", "criteria": [{"criterion": "file ada", "status": "met", "evidence": "new.py di diff"}], "findings": []}
AUDIT_REVISE = {"verdict": "revise", "summary": "ada yang kurang", "criteria": [{"criterion": "file ada", "status": "unclear", "evidence": ""}], "findings": [{"severity": "major", "file": "new.py", "line": 1, "reason": "belum aman", "suggestion": "perbaiki"}]}
APPROVE = {"verdict": "approve", "summary": "bagus", "findings": []}
REVISE = {"verdict": "revise", "summary": "perlu perbaikan", "findings": [{"severity": "major", "file": "new.py", "line": 1, "reason": "kurang", "evidence": "", "suggestion": "tambah"}]}
WRITE = {"write": {"new.py": "x = 1\n"}, "json": IMPL}


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), "-c", "user.email=t@t", "-c", "user.name=t", *args], check=True, capture_output=True)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q")
        (self.repo / "a.txt").write_text("a\n")
        git(self.repo, "add", ".")
        git(self.repo, "commit", "-q", "-m", "awal")
        self.vault = self.tmp / "vault"
        (self.vault / "Projects" / "Demo").mkdir(parents=True)
        (self.vault / "Projects" / "Demo" / "Demo.md").write_text(f"---\nname: Demo\ncode_paths:\n  - {self.repo}\n---\n\n## Tujuan\nUji.\n")
        os.environ["TIM_AI_STATE"] = str(self.tmp / "state")
        os.environ["FAKE_STATE"] = str(self.tmp / "fake")
        self._saved = {k: os.environ.get(k) for k in ("ANTHROPIC_API_KEY", "CLAUDE_CODE_FOO")}

    def tearDown(self):
        for k, v in self._saved.items():
            os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)

    def cfg(self, script, planner="agy", planner_fb=("claude", "manual"), reviewer="codex", reviewer_fb=("agy", "claude", "manual"), implementer="claude", rounds=2, extra=""):
        sf = self.tmp / "script.json"
        sf.write_text(json.dumps(script))
        os.environ["FAKE_SCRIPT"] = str(sf)
        py = sys.executable
        fb = lambda xs: "[" + ", ".join(f'"{x}"' for x in xs) + "]"
        toml = f'''vault = "{self.vault}"
max_rounds = {rounds}
verify_timeout = 30
[roles.planner]
agent = "{planner}"
fallback = {fb(planner_fb)}
timeout = 20
[roles.implementer]
agent = "{implementer}"
fallback = []
timeout = 20
[roles.reviewer]
agent = "{reviewer}"
fallback = {fb(reviewer_fb)}
timeout = 20
{extra}
[agents]
claude = ["{py}", "{FAKE}", "claude"]
codex = ["{py}", "{FAKE}", "codex"]
agy = ["{py}", "{FAKE}", "agy"]
[env]
remove = ["ANTHROPIC_API_KEY", "GEMINI_API_KEY"]
remove_prefixes = ["CLAUDE_CODE_"]
'''
        p = self.tmp / "config.toml"
        p.write_text(toml)
        return config.load(p)

    def start(self, cfg, mode="run", auto=True, verify=("true",), feature="tambah fitur"):
        return flow.new_run(cfg, self.repo, feature, mode, auto=auto, verify=list(verify))

    def go(self, run):
        with contextlib.redirect_stdout(io.StringIO()):
            return flow.execute(run)

    def calls(self):
        p = self.tmp / "fake" / "calls.jsonl"
        return [json.loads(x) for x in p.read_text().splitlines()] if p.exists() else []

    def calls_of(self, role):
        return [c for c in self.calls() if c["role"] == role]

SEC_OK = {"verdict": "approve", "summary": "tidak ada celah", "findings": []}
SEC_BLOCK = {"verdict": "revise", "summary": "ada celah akses", "findings": [{"severity": "blocker", "file": "auth.py", "line": 1, "reason": "data orang lain bisa dibuka lewat id", "evidence": "", "suggestion": "cek pemilik"}]}
SEC_MAJOR = {"verdict": "revise", "summary": "ada celah", "findings": [{"severity": "major", "file": "auth.py", "line": 1, "reason": "password tertulis", "evidence": "", "suggestion": "ambil dari env"}]}
