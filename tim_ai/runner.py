import os
import shutil
import signal
import subprocess
import time
from dataclasses import dataclass

LIMIT = ("usage limit", "rate limit", "rate_limit", "quota", "too many requests", "limit reached", "resource_exhausted", "overloaded", "hit your limit")
AUTH = ("not logged in", "please sign in", "sign in to", "authentication required", "login required", "unauthorized", "please log in", "run /login", "invalid api key", "no credentials")


@dataclass
class Result:
    code: int
    out: str
    err: str
    timed_out: bool
    seconds: float

    @property
    def text(self):
        return f"{self.out}\n{self.err}"


def clean_env(cfg):
    drop = set(cfg.get("env", {}).get("remove", []))
    prefixes = tuple(cfg.get("env", {}).get("remove_prefixes", []))
    env = {k: v for k, v in os.environ.items() if k not in drop and not k.startswith(prefixes)}
    env["TIM_AI_RUN"] = "1"
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env


def mount_sandbox():
    bwrap = shutil.which("bwrap")
    if bwrap:
        prefix = [bwrap, "--die-with-parent", "--unshare-pid", "--bind", "/", "/", "--proc", "/proc"]
        checked = run([*prefix, "--", shutil.which("true") or "/usr/bin/true"], "/", os.environ, 5)
        if checked.code == 0:
            return prefix
    return []


def run(argv, cwd, env, timeout, stdin=None):
    start = time.monotonic()
    try:
        p = subprocess.Popen(
            argv, cwd=cwd, env=env, text=True, start_new_session=True,
            stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
    except FileNotFoundError:
        return Result(127, "", f"perintah tidak ditemukan: {argv[0]}", False, 0.0)
    timed_out = False
    try:
        out, err = p.communicate(stdin, timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        out, err = p.communicate()
        timed_out = True
    return Result(p.returncode, out or "", err or "", timed_out, round(time.monotonic() - start, 1))


def kind_of(text):
    low = text.lower()
    if any(w in low for w in AUTH):
        return "auth"
    if any(w in low for w in LIMIT):
        return "limit"
    return "error"


def classify(res):
    if res.timed_out:
        return "timeout"
    if res.code == 127:
        return "missing"
    if res.code != 0:
        return kind_of(res.text)
    return "ok"
