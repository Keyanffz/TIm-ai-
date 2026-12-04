import json
import os
import time
from pathlib import Path


def registry_path():
    base = Path(os.environ.get("TIM_AI_STATE") or "~/.local/state/tim-ai").expanduser()
    return base / "runs.jsonl"


def now():
    return time.strftime("%Y-%m-%dT%H:%M:%S%z")


def write_json(path, obj):
    path = Path(path)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def read_json(path, default=None):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return default


def emit(run_dir, kind, **data):
    with open(Path(run_dir) / "events.jsonl", "a", encoding="utf-8") as f:
        f.write(json.dumps({"ts": now(), "kind": kind, **data}, ensure_ascii=False) + "\n")


def register(run_id, repo, run_dir):
    p = registry_path()
    p.parent.mkdir(parents=True, exist_ok=True)
    with open(p, "a", encoding="utf-8") as f:
        f.write(json.dumps({"id": run_id, "repo": str(repo), "run_dir": str(run_dir), "ts": now()}) + "\n")


def registered():
    p = registry_path()
    if not p.exists():
        return []
    seen, out = set(), []
    for line in reversed(p.read_text(encoding="utf-8").splitlines()):
        try:
            r = json.loads(line)
        except json.JSONDecodeError:
            continue
        if r["id"] not in seen and Path(r["run_dir"]).is_dir():
            seen.add(r["id"])
            out.append(r)
    return out
