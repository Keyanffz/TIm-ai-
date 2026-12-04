"""Audit deterministik: cek universal + cek per stack dari catatan Second Brain, tanpa LLM.

Catatan stack di `<vault>/_Umum/Stack/*.md` boleh memuat satu blok:

    ```tim-ai
    detect: composer.json        # glob di root repo, salah satu cukup
    unless: next.config.*        # glob; kalau ada, catatan tidak berlaku
    verify: php artisan test     # verifikasi bawaan kalau config.toml tidak punya
    audit: composer audit --locked
    database: tim-ai db-check
    ```
"""
import json
import re
import shlex
import shutil
import subprocess
import time
from pathlib import Path

BLOCK = re.compile(r"```tim-ai\n(.*?)```", re.S)
KEYS = ("detect", "unless", "verify", "audit", "database")
SECRETS = [
    ("kunci privat", re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH |DSA )?PRIVATE KEY-----")),
    ("AWS access key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("token GitHub", re.compile(r"\b(?:ghp|gho|ghs|github_pat)_[A-Za-z0-9_]{20,}")),
    ("kunci API (sk-)", re.compile(r"\bsk-[A-Za-z0-9_-]{20,}")),
    ("token Slack", re.compile(r"\bxox[abprs]-[A-Za-z0-9-]{10,}")),
    ("password di kode", re.compile(r"""(?i)\b(?:password|passwd|secret|api_?key|token)\b\s*[:=]\s*['"][^'"\s]{8,}['"]""")),
]
DEPS = {"package.json", "package-lock.json", "composer.json", "composer.lock", "requirements.txt", "pyproject.toml", "go.mod", "go.sum", "Gemfile", "Gemfile.lock"}
TESTISH = re.compile(r"(?i)(^|/)(tests?|__tests__|spec)/|\.(test|spec)\.[a-z]+$|_test\.(go|py)$|(^|/)test_[^/]+\.py$|Test\.php$")


SECTION = re.compile(r"(?ms)^## Audit otomatis.*?(?=^## |\Z)")


def prose(text):
    """Isi catatan tanpa bagian mesin (blok tim-ai), supaya agen tidak mengira cek audit itu tugasnya."""
    return BLOCK.sub("", SECTION.sub("", text)).strip() + "\n"


def parse_block(text):
    m = BLOCK.search(text)
    if not m:
        return None
    out = {k: [] for k in KEYS}
    for line in m.group(1).splitlines():
        k, _, v = line.partition(":")
        k, v = k.strip(), v.split("#", 1)[0].strip() if k.strip() in ("detect", "unless") else v.strip()
        if k in out and v:
            out[k].append(v)
    return out


def _has(repo, patterns):
    return any(any(Path(repo).glob(p)) for p in patterns)


def stacks(vault, repo):
    """Catatan stack yang berlaku untuk repo ini (punya blok tim-ai, `detect` cocok, `unless` tidak)."""
    found = []
    for note in sorted((Path(vault) / "_Umum" / "Stack").glob("*.md")):
        text = note.read_text(encoding="utf-8")
        block = parse_block(text)
        if block and block["detect"] and _has(repo, block["detect"]) and not _has(repo, block["unless"]):
            found.append({"name": note.stem, "text": prose(text), **block})
    return found


def _scripts(repo, file):
    try:
        return json.loads((Path(repo) / file).read_text(encoding="utf-8")).get("scripts") or {}
    except (OSError, ValueError):
        return {}


def missing(cmd, repo):
    """Alasan perintah tidak bisa dijalankan di repo ini (alat tidak ada, script tidak ada), atau None."""
    try:
        parts = shlex.split(cmd)
    except ValueError:
        return "perintah tidak terbaca"
    if not parts:
        return "perintah kosong"
    exe = parts[0]
    if "/" in exe:
        return None if (Path(repo) / exe).exists() else f"{exe} tidak ada di repo"
    if not shutil.which(exe):
        return f"{exe} tidak terpasang"
    if exe == "npm" and parts[1:2] == ["run"] and len(parts) > 2 and parts[2] not in _scripts(repo, "package.json"):
        return f"script npm '{parts[2]}' tidak ada"
    if exe == "composer" and parts[1:2] in (["run-script"], ["run"]) and len(parts) > 2 and parts[2] not in _scripts(repo, "composer.json"):
        return f"script composer '{parts[2]}' tidak ada"
    return None


def stack_commands(vault, repo, kind):
    return [c for s in stacks(vault, repo) for c in s[kind]]


def run_cmd(cmd, repo, env, timeout):
    start = time.monotonic()
    try:
        p = subprocess.run(cmd, shell=True, cwd=repo, env=env, capture_output=True, text=True, timeout=timeout)
        code, out = p.returncode, (p.stdout or "") + (p.stderr or "")
    except subprocess.TimeoutExpired:
        code, out = 124, "timeout"
    return {"code": code, "out": out[-20000:], "seconds": round(time.monotonic() - start, 1)}


def baseline(cmds, repo, env, timeout):
    """Hasil tiap perintah audit sebelum ada perubahan, untuk membedakan masalah lama dari yang baru."""
    return {c: run_cmd(c, repo, env, timeout) for c in cmds if not missing(c, repo)}


def _lines(out):
    return {l.strip() for l in out.splitlines() if l.strip()}


def _tail(out, n=12):
    lines = [l for l in out.strip().splitlines() if l.strip()]
    return "\n".join(lines[:n]) + (f"\n... (+{len(lines) - n} baris)" if len(lines) > n else "")


def command_check(cmd, repo, env, timeout, base=None):
    why = missing(cmd, repo)
    if why:
        return {"id": cmd, "title": cmd, "kind": "stack", "status": "skip", "evidence": why}
    res = run_cmd(cmd, repo, env, timeout)
    if res["code"] == 0:
        return {"id": cmd, "title": cmd, "kind": "stack", "status": "pass", "evidence": f"exit 0, {res['seconds']} dtk"}
    if res["code"] == 127 or "No module named" in res["out"]:
        return {"id": cmd, "title": cmd, "kind": "stack", "status": "skip", "evidence": "alat tidak terpasang: " + (_tail(res["out"], 1) or "perintah tidak ditemukan")}
    before = (base or {}).get(cmd)
    if before and before["code"] != 0:
        new = _lines(res["out"]) - _lines(before["out"])
        if not new:
            return {"id": cmd, "title": cmd, "kind": "stack", "status": "lama", "evidence": f"exit {res['code']}, sama seperti sebelum perubahan (masalah lama)"}
        return {"id": cmd, "title": cmd, "kind": "stack", "status": "fail", "evidence": f"exit {res['code']}, {len(new)} baris keluaran baru:\n{_tail(chr(10).join(sorted(new)))}"}
    return {"id": cmd, "title": cmd, "kind": "stack", "status": "fail", "evidence": f"exit {res['code']}:\n{_tail(res['out'])}"}


def changed_files(diff):
    return sorted({m.group(2) for m in re.finditer(r"(?m)^diff --git a/(.+?) b/(.+)$", diff)} - {""})


def outside_plan(plan, diff):
    """Berkas diff yang tidak ada di `affected_files` rencana (berkas tes dikecualikan). Kosong kalau rencana tidak punya daftar itu."""
    if not plan or plan.get("affected_files") is None:
        return []
    planned = set(plan["affected_files"])
    return [f for f in changed_files(diff) if not f.startswith(".tim-ai/") and f not in planned and not TESTISH.search(f)]


def universal(repo, diff, plan=None, verify_failed=0, verify_cmds=()):
    files = [f for f in changed_files(diff) if not f.startswith(".tim-ai/")]
    out = []

    def add(cid, title, status, evidence):
        out.append({"id": cid, "title": title, "kind": "universal", "status": status, "evidence": evidence})

    if not verify_cmds:
        add("verify", "Verifikasi proyek lulus", "skip", "tidak ada perintah verifikasi yang dikonfigurasi")
    else:
        add("verify", "Verifikasi proyek lulus", "fail" if verify_failed else "pass", f"{verify_failed} dari {len(verify_cmds)} perintah gagal" if verify_failed else f"{len(verify_cmds)} perintah lulus")
    if plan and plan.get("affected_files") is not None:
        extra = outside_plan(plan, diff)
        add("scope", "Perubahan sesuai cakupan rencana", "warn" if extra else "pass", ("di luar rencana: " + ", ".join(extra[:8])) if extra else f"{len(files)} berkas, semua ada di rencana atau berupa tes")
    src = [f for f in files if not TESTISH.search(f) and Path(f).suffix in (".py", ".php", ".ts", ".tsx", ".js", ".jsx", ".go", ".rb", ".java")]
    tests = [f for f in files if TESTISH.search(f)]
    if src:
        add("tests", "Perubahan kode disertai tes", "pass" if tests else "warn", f"{len(tests)} berkas tes diubah" if tests else "kode berubah tapi tidak ada berkas tes yang ikut berubah")
    added = [l[1:] for l in diff.splitlines() if l.startswith("+") and not l.startswith("+++")]
    hits = [f"{name}: {line.strip()[:60]}" for line in added for name, rx in SECRETS if rx.search(line)]
    envs = [f for f in files if re.search(r"(^|/)\.env(\.[^/]*)?$", f) and not f.endswith((".example", ".sample"))]
    bad = hits + [f"berkas rahasia ikut berubah: {f}" for f in envs]
    add("secrets", "Tidak ada secret di perubahan", "fail" if bad else "pass", "\n".join(bad[:6]) if bad else "tidak ada pola secret di baris yang ditambah")
    deps = [f for f in files if Path(f).name in DEPS]
    add("deps", "Dependency tidak berubah tanpa disengaja", "warn" if deps else "pass", ("berubah: " + ", ".join(deps)) if deps else "tidak ada manifest atau lockfile yang berubah")
    n = len(diff.splitlines())
    add("size", "Ukuran perubahan wajar", "warn" if n > 600 else "pass", f"{n} baris diff")
    return out


SENSITIVE_TOKENS = {"auth", "login", "logout", "signin", "signup", "register", "session", "sessions", "password", "token", "tokens", "jwt", "oauth", "middleware",
                    "policy", "policies", "guard", "guards", "permission", "permissions", "role", "roles", "acl", "route", "routes", "controller", "controllers", "api",
                    "upload", "uploads", "storage", "form", "forms", "migration", "migrations", "database", "schema", "model", "models", "query", "sql", "config",
                    "docker", "dockerfile", "nginx", "deploy", "cors", "cookie", "cookies", "webhook", "admin", "env"}
SENSITIVE_CODE = [
    ("query SQL mentah", re.compile(r"DB::raw|whereRaw|selectRaw|orderByRaw|->query\(|\.execute\(|\.raw\(|cursor\(")),
    ("HTML mentah", re.compile(r"innerHTML|dangerouslySetInnerHTML|v-html|\{!!")),
    ("eksekusi perintah/kode", re.compile(r"\beval\(|\bexec\(|shell_exec|\bsystem\(|subprocess|os\.system|child_process")),
    ("upload atau penyimpanan berkas", re.compile(r"move_uploaded_file|->store\(|->storeAs\(|multer|FormData|createWriteStream")),
    ("redirect atau URL dari input", re.compile(r"redirect\(|res\.redirect|header\(['\"]Location")),
    ("input pengguna langsung", re.compile(r"\$_(GET|POST|REQUEST)|request\(\)->|req\.(query|body|params)")),
    ("kata sandi, token, cookie", re.compile(r"Hash::|bcrypt|password_hash|\bjwt\b|setcookie|cookie\(|Set-Cookie")),
]


def sensitive(diff):
    """Alasan perubahan ini menyentuh area keamanan (kosong = tidak sensitif). Heuristik nama berkas dan pola kode."""
    reasons = []
    for f in changed_files(diff):
        if f.startswith(".tim-ai/") or TESTISH.search(f):
            continue
        tokens = set(re.split(r"[^a-z0-9]+", re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", f).lower()))
        hit = sorted(tokens & SENSITIVE_TOKENS)
        if hit or re.search(r"(^|/)\.env", f):
            reasons.append(f"berkas {f} ({', '.join(hit) or 'env'})")
    added = "\n".join(l[1:] for l in diff.splitlines() if l.startswith("+") and not l.startswith("+++"))
    reasons += [f"kode: {name}" for name, rx in SENSITIVE_CODE if rx.search(added)]
    return reasons


def counts(checks):
    c = {k: 0 for k in ("pass", "fail", "warn", "lama", "skip")}
    for x in checks:
        c[x["status"]] += 1
    return c


def to_findings(checks):
    return [{"severity": "major", "file": "(audit)", "line": 0, "reason": f"Cek gagal: {c['title']}. {c['evidence']}"[:900], "suggestion": "Perbaiki penyebabnya, lalu cek ini harus lulus."}
            for c in checks if c["status"] == "fail"]


MARK = {"pass": "lulus", "fail": "GAGAL", "warn": "perlu dilihat", "lama": "masalah lama", "skip": "dilewati"}


def to_md(title, checks, criteria=(), summary=""):
    c = counts(checks)
    lines = [f"# {title}", "", f"Lulus {c['pass']}, gagal {c['fail']}, perlu dilihat {c['warn']}, masalah lama {c['lama']}, dilewati {c['skip']}.", ""]
    if summary:
        lines += [summary, ""]
    lines += ["| Cek | Status | Bukti |", "|---|---|---|"]
    for x in checks:
        ev = x["evidence"].replace("|", "/").replace("\n", " ; ")[:240]
        lines.append(f"| {x['title']} | {MARK[x['status']]} | {ev} |")
    if criteria:
        lines += ["", "| Kriteria selesai dari rencana | Status | Bukti |", "|---|---|---|"]
        lines += [f"| {k['criterion']} | {k['status']} | {k['evidence'].replace('|', '/')[:240]} |" for k in criteria]
    return "\n".join(lines) + "\n"
