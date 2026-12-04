import fcntl
import os
import re
import stat
import tempfile
import time
from pathlib import Path

from . import audit

CONTEXT_CAP = 14000
ENTRY = re.compile(r"(?m)^(?=- \d{4}-\d{2}-\d{2})")


def find_project(vault, repo):
    root = Path(vault) / "Projects"
    wanted = {f"  - {repo}", f"- {repo}"}
    for note in sorted(root.glob("*/*.md")):
        if note.stem != note.parent.name:
            continue
        if wanted & set(note.read_text(encoding="utf-8").splitlines()):
            return note
    return None


def _cap(text, n=CONTEXT_CAP):
    return text if len(text) <= n else text[:n] + "\n[dipotong]\n"


def guide_section(vault, title):
    """Isi satu bagian `# <title>` di AGENT-GUIDE.md sampai heading `# ` berikutnya; kosong kalau tidak ada."""
    path = Path(vault) / "AGENT-GUIDE.md"
    if not path.is_file():
        return ""
    m = re.search(rf"(?ms)^# {re.escape(title)}\n(.*?)(?=^# |\Z)", path.read_text(encoding="utf-8"))
    return m.group(1).strip() if m else ""


def log_path(main, month=None):
    return main.parent / "Log" / f"{main.stem} - Log {month or time.strftime('%Y-%m')}.md"


def _last_entries(path, n=3):
    if not path.exists():
        return ""
    parts = [p for p in ENTRY.split(path.read_text(encoding="utf-8")) if p.startswith("- 20")]
    return "".join(parts[-n:])


def build_context(vault, repo, feature):
    main = find_project(vault, repo)
    if main is None:
        return f"# Konteks\n\nFitur: {feature}\n\nRepo {repo} belum terdaftar di Second Brain (jalankan /brain-init).\n", None
    parts = [f"# Konteks\n\nFitur: {feature}\n\n## Catatan utama ({main.name})\n\n{_cap(main.read_text(encoding='utf-8'))}"]
    aturan = Path(vault) / "_Umum" / "Aturan Umum.md"
    if aturan.exists():
        parts.append(f"## Aturan Umum\n\n{_cap(aturan.read_text(encoding='utf-8'), 4000)}")
    door = guide_section(vault, "Pintu masuk")
    if door:
        parts.append(f"## Pintu masuk (dari AGENT-GUIDE)\n\n{_cap(door, 4000)}")
    skills = Path(vault) / "_Umum" / "Skills.md"
    if skills.exists():
        parts.append(f"## Skills\n\n{_cap(skills.read_text(encoding='utf-8'), 4000)}")
    related = [main.parent / f"{main.stem} - {s}.md" for s in ("Keputusan", "Arsitektur", "Masalah")]
    for note in [p for p in related if p.exists()][:2]:
        parts.append(f"## Catatan terkait ({note.name})\n\n{_cap(note.read_text(encoding='utf-8'), 6000)}")
    for stack in audit.stacks(vault, repo):
        parts.append(f"## Stack: {stack['name']}\n\n{_cap(stack['text'], 3000)}")
    tail = _last_entries(log_path(main))
    if tail:
        parts.append(f"## Log terbaru\n\n{tail if len(tail) <= 6000 else '[bagian awal dipotong]\n' + tail[-6000:]}")
    return "\n\n".join(parts) + "\n", main


def journal_line(text):
    if any(pattern.search(text) for _, pattern in audit.SECRETS):
        return "[detail disembunyikan karena menyerupai kredensial]"
    return " ".join(text.split())[:600]


def write_log(main, headline, bullets, *, unique=False):
    today = time.strftime("%Y-%m-%d")
    path = log_path(main, today[:7])
    path.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        if path.exists():
            text = path.read_text(encoding="utf-8")
            mode = stat.S_IMODE(path.stat().st_mode)
        else:
            text = f"---\nproject: {main.stem}\ntype: log\nupdated: {today}\n---\n\n# {main.stem} - Log {today[:7]}\n\n"
            mode = 0o600
        if unique and any(line == f"  - {headline}" or (ENTRY.match(line) and line.endswith(f": {headline}"))
                          for line in text.splitlines()):
            return path
        text = re.sub(r"(?m)^updated:.*$", f"updated: {today}", text, count=1)
        parts = ENTRY.split(text)
        idx = next((i for i, p in enumerate(parts) if p.startswith(f"- {today}:")), None)
        if idx is None:
            parts[-1] = parts[-1].rstrip("\n") + ("\n" if parts[-1].startswith("- ") else "\n\n")
            parts.append(f"- {today}: {headline}\n" + "".join(f"  - {b}\n" for b in bullets))
        else:
            parts[idx] = parts[idx].rstrip("\n") + f"\n  - {headline}\n" + "".join(f"    - {b}\n" for b in bullets)
        with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as temp:
            staged = Path(temp.name)
            try:
                os.fchmod(temp.fileno(), mode)
                temp.write("".join(parts))
                temp.close()
                staged.replace(path)
            finally:
                staged.unlink(missing_ok=True)
    finally:
        os.close(fd)
    return path
