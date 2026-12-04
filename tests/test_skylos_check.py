import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "bin" / "skylos-check"
FAIL = {"id": "test_tampering", "mode": "block", "status": "fail", "evidence": {"summary": "1 tes dilemahkan"},
        "findings": [{"rule": "SKY-A111", "file": "tests/a.py", "line": 7, "message": "tes di-skip"}]}
ADVISE = {"id": "branch_orphans", "mode": "advise", "status": "fail", "evidence": {"summary": "kode tanpa pemanggil"}, "findings": []}


def run_with(checks, on_path=True):
    tmp = Path(tempfile.mkdtemp())
    if on_path:
        shim = tmp / "skylos"
        shim.write_text(f"#!{sys.executable}\nimport json\nprint(json.dumps({{'checks': {checks!r}}}))\n")
        shim.chmod(0o755)
    return subprocess.run([sys.executable, str(SCRIPT)], capture_output=True, text=True, env={**os.environ, "PATH": str(tmp)})


class SkylosCheckTest(unittest.TestCase):
    def test_blocking_failure_exits_1_with_location(self):
        r = run_with([FAIL])
        self.assertEqual(r.returncode, 1)
        self.assertIn("test_tampering", r.stdout)
        self.assertIn("tests/a.py:7", r.stdout)

    def test_advisory_failure_does_not_block(self):
        self.assertEqual(run_with([ADVISE]).returncode, 0)

    def test_missing_skylos_exits_127(self):
        self.assertEqual(run_with([], on_path=False).returncode, 127)


if __name__ == "__main__":
    unittest.main()
