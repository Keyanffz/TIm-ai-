import json
import re
import shutil
from contextlib import nullcontext
from pathlib import Path
from tempfile import TemporaryDirectory

from . import config, runner, schemas

# Log internal agy menyebut perintah yang ditinjau sebelum ditolak: "Step 36 runs ... (`npm run x`)" atau "Step 2 executes `npm run x`".
_STEP_COMMAND = re.compile(r"Step \d+ [^`\n]*`([^`\n]+)`")


# Nama model agy sudah memuat effort-nya (gemini-4-neon-high); menambah --effort membuat agy menolak ("conflicts with --effort").
_EFFORT_SUFFIX = re.compile(r"-(low|medium|high|xhigh|max)$")


def model_has_effort(model):
    return bool(model and _EFFORT_SUFFIX.search(model))


def denied_command(log_file):
    try:
        found = _STEP_COMMAND.findall(Path(log_file).read_text(encoding="utf-8", errors="replace"))
    except OSError:
        return None
    return found[-1] if found else None

SCHEMA_OF = {"planner": "plan", "implementer": "implement", "reviewer": "review"}


SCHEMA_OF.update(product="product", architect="plan", designer="plan", qa="qa", tech_lead="tech_lead", critic="critique", resolver="resolve",
                 auditor="audit", fixer="implement", security="review")
SCHEMA_OF.update(dict.fromkeys(config.COMPONENTS, "implement"))


def schema_of(cfg, role):
    return SCHEMA_OF[config.kind(cfg, role)]
DENY_GIT = ["Bash(git commit*)", "Bash(git push*)", "Bash(git checkout*)", "Bash(git reset*)", "Bash(git rebase*)", "Bash(git merge*)"]


READ_ONLY_COMMANDS = ["ls", "cat", "head", "tail", "wc", "grep", "pwd", "git status", "git diff", "git log", "git show", "git ls-files",
                      "git rev-parse", "git blame"]
AGY_SETTINGS = json.dumps({"permissions": {"allow": [f"command({c})" for c in READ_ONLY_COMMANDS]}})


def agy_write_settings(verify):
    return json.dumps({"permissions": {"allow": [f"command({c})" for c in [*READ_ONLY_COMMANDS, *verify]]}})


class AgentFailure(Exception):
    def __init__(self, kind, detail=""):
        super().__init__(f"{kind}: {detail}")
        self.kind = kind
        self.detail = detail


class InvalidOutput(Exception):
    pass


class Denied(InvalidOutput):
    pass


def build(cfg, agent, role, repo, prompt_text, out_file, verify, timeout, model=None, dirs=(), schema_name=None, read_only=None):
    r = cfg["roles"][role]
    model = model or r["models"].get(agent)
    base = config.command(cfg, agent)
    schema = schemas.path_of(schema_name or schema_of(cfg, role))
    if read_only is None:
        read_only = config.read_only(cfg, role)
    if agent == "claude":
        argv = base + ["-p", "--output-format", "json", "--json-schema", schema.read_text(encoding="utf-8"),
                       "--no-session-persistence", "--setting-sources", "project,local", "--strict-mcp-config", "--permission-prompts", "none"]
        if read_only:
            argv += ["--tools", "Read,Grep,Glob", "--allowedTools", "Read", "Grep", "Glob"]
        else:
            vault = cfg["vault"]
            allow = ["Read", "Edit", "Write", "Glob", "Grep", "Bash(git diff *)", "Bash(git status *)", *[f"Bash({c}*)" for c in verify]]
            deny = [*DENY_GIT, f"Edit(/{vault}/**)", f"Write(/{vault}/**)"]
            argv += ["--permission-mode", "acceptEdits", "--tools", "Read,Edit,Write,Glob,Grep,Bash",
                     "--allowedTools", *allow, "--disallowedTools", *deny]
        if model:
            argv += ["--model", model]
        if r["efforts"].get(agent):
            argv += ["--effort", r["efforts"][agent]]
        return argv, prompt_text
    if agent == "codex":
        argv = base + ["exec", "-C", str(repo), "-s", "read-only" if read_only else "workspace-write", "--ephemeral",
                       "--ignore-user-config", "--skip-git-repo-check", "--output-schema", str(schema), "-o", str(out_file)]
        if model:
            argv += ["-m", model]
        if r["efforts"].get(agent):
            argv += ["-c", f'model_reasoning_effort="{r["efforts"][agent]}"']
        return argv + ["-"], prompt_text
    if agent == "agy":
        argv = base + ["-p", prompt_text, "--output-format", "json", "--json-schema", str(schema), "--mode", "plan" if read_only else "accept-edits",
                       "--sandbox", "--print-timeout", f"{timeout}s", "--settings", AGY_SETTINGS if read_only else agy_write_settings(verify),
                       "--log-file", f"{out_file}.agy.log"]
        for d in dirs:
            argv += ["--add-dir", str(d)]
        if model:
            argv += ["--model", model]
        if r["efforts"].get(agent) and not model_has_effort(model):
            argv += ["--effort", r["efforts"][agent]]
        return argv, None
    raise ValueError(f"agen tidak bisa dijalankan otomatis: {agent}")


def denied_message(actions, read_only, command=None):
    seen = command or json.dumps(actions, ensure_ascii=False)[:200]
    if read_only:
        return f"tidak ada keluaran karena perintah yang bukan baca-saja ditolak ({seen}). Jangan menjalankan kode atau tes, cukup baca file dan jawab dengan JSON"
    return (f"tidak ada keluaran karena perintah di luar daftar izin ditolak ({seen}). Jangan ulangi perintah itu: hanya perintah verifikasi proyek dan git baca-saja yang boleh. "
            "Cek git status dan git diff, lanjutkan pekerjaanmu tanpa menghapus yang sudah ada, lalu jawab dengan JSON")


def parse(agent, res, out_file, read_only=True):
    try:
        if agent == "codex":
            return json.loads(Path(out_file).read_text(encoding="utf-8"))
        env = json.loads(res.out)
        if agent == "claude":
            if env.get("is_error"):
                raise AgentFailure(runner.kind_of(str(env.get("result", ""))), str(env.get("result", ""))[:300])
            data = env.get("structured_output")
            return data if data is not None else json.loads(env["result"])
        if env.get("status") != "SUCCESS":
            detail = str(env.get("error") or env.get("status"))
            raise AgentFailure(runner.kind_of(detail), detail[:300])
        data = env.get("structured_output")
        if data is None and not env.get("response") and env.get("denied_actions"):
            cmd = denied_command(f"{out_file}.agy.log") if agent == "agy" and out_file else None
            raise Denied(denied_message(env["denied_actions"], read_only, cmd))
        return data if data is not None else json.loads(env["response"])
    except (json.JSONDecodeError, KeyError, OSError, TypeError) as e:
        raise InvalidOutput(f"keluaran bukan JSON yang bisa dibaca: {e}")


def usage_of(agent, res):
    try:
        env = json.loads(res.out)
        u = env.get("usage") or {}
        if agent == "claude":
            tokens_in = sum(u.get(k, 0) for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"))
            return {"in": tokens_in, "out": u.get("output_tokens", 0), "cost_usd": round(env.get("total_cost_usd") or 0, 4), "turns": env.get("num_turns"), "cache_read": u.get("cache_read_input_tokens", 0)}
        if agent == "agy":
            return {"in": u.get("input_tokens", 0), "out": u.get("output_tokens", 0) + u.get("thinking_tokens", 0)}
    except (ValueError, AttributeError, TypeError):
        pass
    return {}


def invoke(cfg, agent, role, repo, prompt_text, out_file, verify, env, model=None, dirs=(), schema_name=None, read_only=None, sandbox=()):
    timeout = cfg["roles"][role]["timeout"]
    schema_name = schema_name or schema_of(cfg, role)
    with TemporaryDirectory(prefix="tim-ai-output-", dir="/tmp") if sandbox else nullcontext() as output_dir:
        output = Path(output_dir) / Path(out_file).name if output_dir else out_file
        argv, stdin = build(cfg, agent, role, repo, prompt_text, output, verify, timeout, model, dirs, schema_name, read_only)
        res = runner.run([*sandbox, "--", *argv] if sandbox else argv, repo, env, timeout + 30, stdin=stdin)
        log = Path(f"{output}.agy.log")
        if output_dir and agent == "agy" and not log.is_symlink() and log.is_file():
            shutil.copyfile(log, f"{out_file}.agy.log")
        kind = runner.classify(res)
        if kind != "ok":
            raise AgentFailure(kind, res.text.strip().splitlines()[0][:300] if res.text.strip() else f"exit {res.code}")
        if output_dir and Path(output).is_symlink():
            raise InvalidOutput("keluaran agen harus berupa berkas biasa")
        data = parse(agent, res, output, config.read_only(cfg, role) if read_only is None else read_only)
    problems = schemas.errors(data, schemas.load(schema_name))
    if problems:
        raise InvalidOutput("; ".join(problems[:6]))
    return data, res, usage_of(agent, res)


EFFORTS = ["low", "medium", "high", "xhigh", "max"]
CLAUDE_ALIASES = [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]


def _model(mid, name, efforts=None):
    return {"id": mid, "name": name, "efforts": efforts or EFFORTS}


def catalog_of(cfg, agent):
    """Daftar model yang diterima CLI agen: {"models": [...], "source": str, "error": str|None}."""
    if agent == "claude":
        return {"models": [_model(a, f"{n} (versi terbaru)") for a, n in CLAUDE_ALIASES], "source": "alias dari claude --help (CLI tidak punya perintah daftar model)", "error": None}
    if agent == "agy":
        res = runner.run(config.command(cfg, "agy") + ["models"], config.ROOT, runner.clean_env(cfg), 45)
        rows = [line.split("\t") for line in res.out.splitlines() if "\t" in line]
        models = [{**_model(r[0].strip(), r[1].strip()), "efforts": [] if model_has_effort(r[0].strip()) else EFFORTS} for r in rows if r[0].strip()]
        return {"models": models, "source": "agy models", "error": None if models else (res.text.strip().splitlines() or [f"exit {res.code}"])[-1][:200]}
    if agent == "codex":
        res = runner.run(config.command(cfg, "codex") + ["debug", "models"], config.ROOT, runner.clean_env(cfg), 45)
        try:
            items = json.loads(res.out)["models"]
            models = [_model(m["slug"], m.get("display_name") or m["slug"], [e["effort"] for e in m.get("supported_reasoning_levels", [])])
                      for m in sorted(items, key=lambda m: m.get("priority", 999)) if m.get("visibility", "list") == "list"]
            return {"models": models, "source": "codex debug models", "error": None if models else "daftar kosong"}
        except (ValueError, KeyError, TypeError):
            return {"models": [], "source": "codex debug models", "error": (res.text.strip().splitlines() or [f"exit {res.code}"])[-1][:200]}
    return {"models": [], "source": "", "error": None}
