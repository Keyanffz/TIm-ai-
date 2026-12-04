import json
import os
import re
import sys
import time
from pathlib import Path

kind, args = sys.argv[1], sys.argv[2:]
if kind == "agy" and args == ["models"]:
    print("Fetching available models...\ngem-a\tGem A\ngem-b\tGem B")
    sys.exit(0)
if kind == "codex" and args == ["debug", "models"]:
    print(json.dumps({"models": [{"slug": "gpt-x", "display_name": "GPT X", "visibility": "list", "priority": 1, "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}]}, {"slug": "gpt-hidden", "visibility": "hide"}]}))
    sys.exit(0)
script = json.loads(Path(os.environ["FAKE_SCRIPT"]).read_text(encoding="utf-8"))
state = Path(os.environ["FAKE_STATE"])
state.mkdir(exist_ok=True)
prompt = args[args.index("-p") + 1] if kind == "agy" else sys.stdin.read()
role = re.search(r"\[tim-ai:role=(\w+)\]", prompt).group(1)
counter = state / f"{kind}-{role}.n"
n = int(counter.read_text()) if counter.exists() else 0
counter.write_text(str(n + 1))
with open(state / "calls.jsonl", "a", encoding="utf-8") as f:
    f.write(json.dumps({"kind": kind, "role": role, "cwd": os.getcwd(), "argv": args, "env": {k: v for k, v in os.environ.items() if k in ("TIM_AI_RUN", "PYTHONDONTWRITEBYTECODE", "ANTHROPIC_API_KEY", "CLAUDE_CODE_FOO", "GEMINI_API_KEY")}}) + "\n")
actions = script.get(f"{kind}:{role}") or script.get(role) or [{"json": {}}]
act = actions[min(n, len(actions) - 1)]
if act.get("sleep"):
    time.sleep(act["sleep"])
for rel, content in (act.get("write") or {}).items():
    try:
        Path(rel).parent.mkdir(parents=True, exist_ok=True)
        Path(rel).write_text(content, encoding="utf-8")
    except OSError as error:
        sys.exit(str(error))
if peer := act.get("wait_for"):
    deadline = time.monotonic() + 6
    while not Path(peer).exists():
        if time.monotonic() >= deadline:
            sys.exit("peran lain belum mulai")
        time.sleep(.02)
if act.get("fail"):
    msgs = {
        "limit": {"claude": ("", "usage limit reached"), "codex": ("", "You've hit your usage limit"), "agy": ("", "quota exceeded RESOURCE_EXHAUSTED")},
        "auth": {"claude": ("", "Not logged in. Please run /login"), "codex": ("", "not logged in"), "agy": ("", "Authentication required. Please visit the URL")},
    }[act["fail"]][kind]
    if kind == "codex":
        print(json.dumps({"type": "thread.started", "thread_id": "t"}))
        print(json.dumps({"type": "error", "message": msgs[1]}))
    sys.stderr.write(msgs[1])
    sys.exit(1)
if act.get("denied"):
    print(json.dumps({"status": "SUCCESS", "response": "", "denied_actions": [{"action": "command"}]}))
    sys.exit(0)
if "raw" in act:
    out = act["raw"]
    if kind == "codex":
        Path(args[args.index("-o") + 1]).write_text(out, encoding="utf-8")
    else:
        print(out)
    sys.exit(0)
obj = act.get("json", {})
if kind == "claude":
    print(json.dumps({"type": "result", "is_error": False, "structured_output": obj, "result": json.dumps(obj), "usage": {"input_tokens": 100, "cache_read_input_tokens": 900, "output_tokens": 50}, "total_cost_usd": 0.01}))
elif kind == "codex":
    Path(args[args.index("-o") + 1]).write_text(json.dumps(obj), encoding="utf-8")
    print(json.dumps({"type": "thread.started", "thread_id": "t"}))
    print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 2000, "cached_input_tokens": 1500, "output_tokens": 40, "reasoning_output_tokens": 0}}))
else:
    print(json.dumps({"status": "SUCCESS", "response": json.dumps(obj), "structured_output": obj, "usage": {"input_tokens": 70, "output_tokens": 20, "thinking_tokens": 10}}))
