import errno
import json
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlparse

from . import agents, config, events, flow, gitutil, skills

PAGE = Path(__file__).with_name("ui.html")
ARTIFACTS = ["product.json", "arsitektur.json", "desain.json", "plan.json", "contract.json", "contract-check.json",
             "database.log", "critique.json", "implement.json", "qa.json", "verify.log", "design-review.json",
             "review.json", "audit.json", "audit-fix.json", "decisions.md", "team.json", "pm-report.md", "diff.patch", "context.md", "summary.md"]
SUBDIRS = ["prompts", "agents", "manual"]
CAP = 60000


def _text(path):
    try:
        return Path(path).read_text(encoding="utf-8", errors="replace")[:CAP]
    except OSError:
        return None


def _runs():
    out = []
    for r in events.registered()[:30]:
        s = events.read_json(Path(r["run_dir"]) / "state.json", {})
        out.append({"id": r["id"], "repo": r["repo"], "feature": s.get("feature", ""), "status": s.get("status", "?"), "stage": s.get("stage", "?"), "round": s.get("round", 0), "mode": s.get("mode", "")})
    return out


def _rev(d):
    """Sidik jari murah isi folder run: dashboard hanya minta data penuh kalau ini berubah."""
    paths = [d / n for n in ("state.json", "events.jsonl", *ARTIFACTS, *SUBDIRS)]
    paths.append(config.path())
    out = []
    for path in paths:
        try:
            st = path.stat()
            out.append(f"{st.st_mtime_ns}:{st.st_size}")
        except OSError:
            out.append("-")
    return ".".join(out)


def _office_roles(state):
    roles = state.get("roles", {})
    missing = set(config.COMPONENTS) - {info.get("kind", role) for role, info in roles.items()}
    if not missing:
        return []
    try:
        cfg = config.load()
    except (OSError, KeyError, TypeError, ValueError):
        return []
    return [{"name": name, "kind": config.kind(cfg, name), "label": info.get("label", "")}
            for name, info in cfg["roles"].items() if name not in roles and config.kind(cfg, name) in missing]


def _run(run_id, rev=""):
    rec = next((r for r in events.registered() if r["id"] == run_id), None)
    if rec is None:
        return None
    d = Path(rec["run_dir"])
    now = _rev(d)
    state = events.read_json(d / "state.json", {})
    locked = any(flow.busy(p) for p in {rec["repo"], *state.get("repos", {}).values()})
    if rev == now:
        return {"same": True, "rev": now, "busy": locked}
    evs = []
    try:
        for line in (d / "events.jsonl").read_text(encoding="utf-8").splitlines()[-600:]:
            try:
                evs.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    except OSError:
        pass
    files = {sub: sorted(p.name for p in (d / sub).glob("*")) if (d / sub).is_dir() else [] for sub in SUBDIRS}
    files["root"] = sorted(p.name for pattern in ("resolve-r*.json", "diff-*.patch", "verify-*.log", "audit-*.json", "qa-*.json", "implement-*.json")
                           for p in d.glob(pattern) if p.is_file())
    return {"state": state, "busy": locked, "events": evs, "artifacts": {n: _text(d / n) for n in ARTIFACTS},
            "files": files, "dir": str(d), "rev": now, "office_roles": _office_roles(state)}


def _file(run_id, name):
    rec = next((r for r in events.registered() if r["id"] == run_id), None)
    if rec is None:
        return None
    base = Path(rec["run_dir"]).resolve()
    target = (base / name).resolve()
    if base not in target.parents or not target.is_file():
        return None
    return _text(target)


def _roles():
    cfg = config.load()
    out = []
    for name in config.role_names(cfg):
        r = cfg["roles"][name]
        out.append({"name": name, "core": name in config.ROLES, "kind": config.kind(cfg, name), "label": r.get("label", ""), "focus": r.get("focus", ""),
                    "chain": config.rows(cfg, name), "timeout": r["timeout"]})
    return {"roles": out, "max_rounds": cfg["max_rounds"], "plan_rounds": cfg["plan_rounds"], "max_questions": cfg["max_questions"], "pm_coordination": cfg["pm_coordination"] and any(r["kind"] == "product" for r in out), "agents": list(config.AGENTS), "writer_only": cfg["writer_only"], "writer_kinds": list(config.WRITER_KINDS), "implementer_agents": list(config.IMPLEMENTER_AGENTS), "path": str(config.path())}


def _skills():
    cfg = config.load()
    repos = {config.ROOT, *(Path(path) for path in cfg["projects"]), *(Path(path) for path in cfg["repos"]),
             *(Path(path) for group in cfg["repos"].values() for path in group.values()),
             *(Path(entry["repo"]) for entry in events.registered())}
    return skills.inventory(cfg, sorted(repos))


_catalog = {}


def _models(refresh=False):
    if refresh or not _catalog:
        cfg = config.load()
        with ThreadPoolExecutor(3) as pool:
            found = dict(zip(("claude", "codex", "agy"), pool.map(lambda a: agents.catalog_of(cfg, a), ("claude", "codex", "agy"))))
        _catalog.clear()
        _catalog.update(found)
    return _catalog


def _check_against_catalog(role, old):
    old_slots = [old.get("agent"), *old.get("fallback", [])]
    for slot in [role["agent"], *role["fallback"]]:
        agent, explicit = config.split(slot)
        known = {m["id"]: m for m in _catalog.get(agent, {}).get("models", [])}
        model, effort = explicit or role.get("models", {}).get(agent), role.get("efforts", {}).get(agent)
        if not known or model is None:
            continue
        if model not in known and model != old.get("models", {}).get(agent) and not (explicit and slot in old_slots):
            raise ValueError(f"model '{model}' tidak ada di daftar {agent}")
        if effort and model in known and effort not in known[model]["efforts"]:
            raise ValueError(f"effort '{effort}' tidak didukung {agent} {model}")


def _role_from(name, body, old):
    rows = body["chain"]
    if not isinstance(rows, list) or not rows:
        raise ValueError("urutan agen tidak boleh kosong")
    models, efforts, slots = dict(old.get("models", {})), dict(old.get("efforts", {})), []
    for row in rows:
        agent = str(row["agent"])
        model, effort = (str(row.get(k) or "").strip() if agent != "manual" else "" for k in ("model", "effort"))
        if agent in [config.split(s)[0] for s in slots]:
            slots.append(f"{agent}:{model}" if model else agent)
            continue
        slots.append(agent)
        for value, store in ((model, models), (effort, efforts)):
            store.pop(agent, None) if not value else store.__setitem__(agent, value)
    role = {"agent": slots[0], "fallback": slots[1:], "timeout": int(body.get("timeout") or 900)}
    label = str(body.get("label") or "").strip()
    if label:
        role["label"] = label
    if name not in config.ROLES:
        role["focus"] = str(body.get("focus") or "").strip()
        role["kind"] = str(body.get("kind") or "reviewer")
    if models:
        role["models"] = models
    if efforts:
        role["efforts"] = efforts
    return role


def _repos():
    cfg = config.load()
    paths = list(cfg["projects"]) + list(cfg["repos"]) + [r["repo"] for r in events.registered()]
    out = []
    for p in dict.fromkeys(paths):
        if Path(p).is_dir():
            out.append({"path": p, "name": Path(p).name, "verify": config.verify_commands(cfg, p)})
    return out


_children = []


def _spawn(args):
    _children[:] = [p for p in _children if p.poll() is None]
    log_path = events.registry_path().parent / "ui-launch.log"
    log_path.parent.mkdir(parents=True, exist_ok=True)
    start = log_path.stat().st_size if log_path.exists() else 0
    with open(log_path, "a", encoding="utf-8") as log:
        proc = subprocess.Popen([sys.executable, "-B", "-m", "tim_ai.cli", *args], cwd=config.ROOT, stdin=subprocess.DEVNULL,
                                stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    _children.append(proc)
    return proc, log_path, start


def _output_since(log_path, start):
    with open(log_path, encoding="utf-8", errors="replace") as f:
        f.seek(start)
        return f.read()[-1500:].strip()


def _start_run(body):
    mode = body.get("mode")
    if mode not in ("run", "plan", "review"):
        raise ValueError("mode harus run, plan, atau review")
    repo = gitutil.toplevel(Path(str(body.get("repo") or "")).expanduser())
    if repo is None:
        raise ValueError("folder itu bukan repo git")
    feature = str(body.get("feature") or "").strip()
    if not feature and mode != "review":
        raise ValueError("tulis dulu tugasnya")
    group = config.load()["repos"].get(str(repo), {})
    if any(flow.busy(p) for p in {repo, *group.values()}):
        raise ValueError("masih ada run yang berjalan di repo ini")
    if mode == "run" and not gitutil.is_clean(repo):
        raise ValueError("repo masih punya perubahan yang belum di-commit. Commit atau stash dulu, lalu ulangi")
    verify = [str(c).strip() for c in body.get("verify") or [] if str(c).strip()]
    args = [mode, "--repo", str(repo), "--auto" if body.get("auto") else "--approve-plan"]
    for c in verify:
        args += ["--verify", c]
    if feature:
        args += ["--", feature]
    known = {r["id"] for r in events.registered()}
    proc, log_path, start = _spawn(args)
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        new = [r for r in events.registered() if r["id"] not in known and Path(r["repo"]) == repo]
        if new:
            return new[0]["id"]
        if proc.poll() is not None:
            break
        time.sleep(0.2)
    raise ValueError(_output_since(log_path, start) or "run tidak mulai dalam 15 detik")


def _run_action(run_id, action, note=""):
    rec = next((r for r in events.registered() if r["id"] == run_id), None)
    if rec is None:
        raise KeyError(run_id)
    run = flow.load_run(config.load(), run_id, rec["repo"])
    if action == "cancel":
        return flow.cancel(run)
    if any(flow.busy(repo) for repo in run.roots()):
        raise ValueError("run masih berjalan")
    if run.s["stage"] == "done":
        raise ValueError("run sudah selesai")
    if action == "approve" and run.s["stage"] != "approve":
        raise ValueError("run ini tidak sedang menunggu persetujuan")
    _spawn(["resume", run_id, "--repo", rec["repo"], *(["--note", note] if note else [])])


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body, ctype):
        data = body.encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def local(self):
        return self.headers.get("Host", "").split(":")[0] in ("127.0.0.1", "localhost")

    def same_origin(self):
        origin = self.headers.get("Origin")
        return self.local() and (origin is None or urlparse(origin).netloc == self.headers.get("Host"))

    def role_target(self):
        parts = [p for p in urlparse(self.path).path.split("/") if p]
        return parts[2] if len(parts) == 3 and parts[:2] == ["api", "roles"] else None

    def do_GET(self):
        if not self.local():
            return self.send(403, "forbidden", "text/plain")
        u = urlparse(self.path)
        parts = [p for p in u.path.split("/") if p]
        if not parts:
            return self.send(200, PAGE.read_text(encoding="utf-8"), "text/html; charset=utf-8")
        if parts == ["api", "roles"]:
            try:
                return self.send(200, json.dumps(_roles()), "application/json")
            except (OSError, ValueError, KeyError) as e:
                return self.send(500, json.dumps({"error": f"config.toml tidak bisa dibaca: {e}"}), "application/json")
        if parts == ["api", "models"]:
            try:
                return self.send(200, json.dumps(_models(refresh="refresh" in parse_qs(u.query))), "application/json")
            except (OSError, ValueError, KeyError) as e:
                return self.send(500, json.dumps({"error": f"daftar model gagal diambil: {e}"}), "application/json")
        if parts == ["api", "skills"] or (len(parts) == 3 and parts[:2] == ["api", "skills"]):
            try:
                catalog = _skills()
                if len(parts) == 2:
                    return self.send(200, json.dumps(list(catalog.values())), "application/json")
                item = catalog.get(unquote(parts[2]), {})
                body = skills.read(item["path"], CAP) if item.get("available") else ""
                if body.strip():
                    return self.send(200, body, "text/plain; charset=utf-8")
                return self.send(404, json.dumps({"error": "Berkas skill tidak tersedia."}), "application/json")
            except (OSError, ValueError, KeyError) as e:
                return self.send(500, json.dumps({"error": f"Katalog skill gagal dimuat. {e}"}), "application/json")
        if parts == ["api", "runs"]:
            return self.send(200, json.dumps(_runs()), "application/json")
        if parts == ["api", "repos"]:
            return self.send(200, json.dumps(_repos()), "application/json")
        if len(parts) == 3 and parts[:2] == ["api", "run"]:
            data = _run(parts[2], parse_qs(u.query).get("rev", [""])[0])
            return self.send(200 if data else 404, json.dumps(data or {"error": "tidak ditemukan"}), "application/json")
        if len(parts) == 4 and parts[:2] == ["api", "run"] and parts[3] == "file":
            text = _file(parts[2], parse_qs(u.query).get("name", [""])[0])
            return self.send(200 if text is not None else 404, text or "tidak ditemukan", "text/plain; charset=utf-8")
        self.send(404, "tidak ditemukan", "text/plain")

    def do_POST(self):
        if not self.same_origin() or self.headers.get("Content-Type", "").split(";")[0] != "application/json":
            return self.send(403, json.dumps({"error": "ditolak"}), "application/json")
        size = int(self.headers.get("Content-Length") or 0)
        if not 0 <= size <= 65536:
            return self.send(413, json.dumps({"error": "terlalu besar"}), "application/json")
        parts = [p for p in urlparse(self.path).path.split("/") if p]
        try:
            body = json.loads(self.rfile.read(size) or b"{}")
            if not isinstance(body, dict):
                raise ValueError("body harus objek JSON")
            if parts == ["api", "runs"]:
                return self.send(200, json.dumps({"id": _start_run(body)}), "application/json")
            if parts == ["api", "settings"]:
                rounds = {k: int(body.get(k, -1)) for k in ("max_rounds", "plan_rounds", "max_questions") if k in body or k != "max_questions"}
                config.update(lambda raw: raw.update(rounds))
                return self.send(200, json.dumps(_roles()), "application/json")
            if len(parts) == 4 and parts[:2] == ["api", "run"] and parts[3] in ("approve", "resume", "cancel"):
                _run_action(parts[2], parts[3], str(body.get("note") or "").strip()[:2000])
                return self.send(200, json.dumps({"ok": True}), "application/json")
        except KeyError:
            return self.send(404, json.dumps({"error": "run tidak ditemukan"}), "application/json")
        except flow.Stop as e:
            return self.send(400, json.dumps({"error": e.message}), "application/json")
        except (ValueError, TypeError, OSError) as e:
            return self.send(400, json.dumps({"error": str(e)}), "application/json")
        name = self.role_target()
        if name is None:
            return self.send(404, json.dumps({"error": "tidak ditemukan"}), "application/json")
        try:
            current = config.load()["roles"]
            if body.get("create") and name in current:
                return self.send(409, json.dumps({"error": f"peran '{name}' sudah ada"}), "application/json")
            role = _role_from(name, body, current.get(name, {}))
            _check_against_catalog(role, current.get(name, {}))
            config.save_role(name, role)
        except (ValueError, KeyError, TypeError, AttributeError) as e:
            return self.send(400, json.dumps({"error": str(e)}), "application/json")
        self.send(200, json.dumps(_roles()), "application/json")

    def do_DELETE(self):
        name = self.role_target()
        if not self.same_origin():
            return self.send(403, json.dumps({"error": "ditolak"}), "application/json")
        try:
            config.save_role(name, None)
        except KeyError:
            return self.send(404, json.dumps({"error": "peran tidak ditemukan"}), "application/json")
        except ValueError as e:
            return self.send(400, json.dumps({"error": str(e)}), "application/json")
        self.send(200, json.dumps(_roles()), "application/json")


def make_server(port):
    return ThreadingHTTPServer(("127.0.0.1", port), Handler)


def serve(port):
    try:
        srv = make_server(port)
    except OSError as e:
        if e.errno != errno.EADDRINUSE:
            raise
        print(f"Port {port} sudah dipakai, kemungkinan dashboard tim-ai lain masih jalan.\n"
              f"Buka http://127.0.0.1:{port}, atau matikan yang lama (Ctrl+C di terminalnya), atau pakai port lain: tim-ai ui --port {port + 1}")
        return 1
    print(f"Dashboard tim-ai: http://127.0.0.1:{srv.server_address[1]}  (Ctrl+C untuk berhenti)", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        srv.server_close()
    return 0
