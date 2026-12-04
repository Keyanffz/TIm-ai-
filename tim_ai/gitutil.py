import hashlib
import os
import subprocess
from pathlib import Path

EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"


def git(repo, *args, ok=(0,)):
    p = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True)
    if p.returncode not in ok:
        raise RuntimeError(f"git {' '.join(args)}: {p.stderr.strip()}")
    return p.stdout


def toplevel(path):
    p = subprocess.run(["git", "-C", str(path), "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    return Path(p.stdout.strip()) if p.returncode == 0 else None


def is_clean(repo):
    return not git(repo, "status", "--porcelain").strip()


def metadata_dirs(repo):
    return {Path(p).resolve() for p in git(repo, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir").splitlines()}


def ensure_excluded(repo):
    path = Path(git(repo, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude").strip())
    path.parent.mkdir(parents=True, exist_ok=True)
    text = path.read_text(encoding="utf-8") if path.exists() else ""
    if ".tim-ai/" not in text.splitlines():
        path.write_text(text + ("" if text.endswith("\n") or not text else "\n") + ".tim-ai/\n", encoding="utf-8")


def base(repo):
    p = subprocess.run(["git", "-C", str(repo), "rev-parse", "--verify", "-q", "HEAD"], capture_output=True)
    return "HEAD" if p.returncode == 0 else EMPTY_TREE


def untracked(repo):
    return [f for f in git(repo, "ls-files", "-o", "--exclude-standard", "-z").split("\0") if f]


def diff_all(repo):
    out = git(repo, "diff", base(repo), "--no-color")
    for f in untracked(repo):
        out += git(repo, "diff", "--no-index", "--no-color", "--", "/dev/null", f, ok=(0, 1))
    return out


RUN_SKIP = {"state.json", "events.jsonl"}


def run_hash(run_dir):
    """Sidik jari artefak di folder run (rencana, review, keputusan, dan seterusnya). `.tim-ai/` di-exclude git, jadi `fingerprint` tidak melihatnya."""
    h = hashlib.sha256()
    for f in sorted(Path(run_dir).iterdir()):
        if f.is_file() and f.name not in RUN_SKIP:
            h.update(f.name.encode())
            h.update(f.read_bytes())
    return h.hexdigest()


def revision(repo):
    return (git(repo, "rev-parse", "--verify", "HEAD", ok=(0, 128))
            + git(repo, "symbolic-ref", "-q", "HEAD", ok=(0, 1)))


def fingerprint(repo):
    h = hashlib.sha256(revision(repo).encode())
    h.update(git(repo, "status", "--porcelain").encode())
    h.update(git(repo, "diff", base(repo), "--no-color").encode())
    for f in untracked(repo):
        h.update(f.encode())
        p = Path(repo) / f
        h.update(os.fsencode(os.readlink(p)) if p.is_symlink() else p.read_bytes())
    return h.hexdigest()
