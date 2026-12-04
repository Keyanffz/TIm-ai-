import collections
import re
from pathlib import Path

from . import gitutil

TYPES = {"utama", "arsitektur", "fitur", "keputusan", "masalah", "production", "log", "umum", "stack", "inbox", "home", "guide"}
STATUSES = {"active", "paused", "done"}
WIKILINK = re.compile(r"\[\[([^\]\|#]+)(?:#[^\]\|]*)?(?:\|[^\]]*)?\]\]")
CODE = re.compile(r"```.*?```|`[^`\n]*`", re.S)
DATE = re.compile(r"\d{4}-\d{2}-\d{2}")


def _frontmatter(text):
    m = re.match(r"---\n(.*?)\n---\n", text, re.S)
    return m.group(1) if m else None


def _field(fm, key):
    m = re.search(rf"^{key}:[ \t]*(.*)$", fm, re.M)
    return m.group(1).strip().strip('"') if m else None


def _code_paths(fm):
    m = re.search(r"^code_paths:\n((?:[ \t]+- .*\n?)*)", fm + "\n", re.M)
    return [l.split("- ", 1)[1].strip() for l in (m.group(1).splitlines() if m else [])]


def check(root):
    root = Path(root)
    err, warn = [], []
    notes = sorted(p for p in root.rglob("*.md") if ".obsidian" not in p.parts and "Templates" not in p.parts)
    rel = {p: str(p.relative_to(root)) for p in notes}
    stems = collections.Counter(p.stem for p in notes)
    err += [f"nama berkas kembar: {s}" for s, n in stems.items() if n > 1]
    targets = notes + sorted((root / "Templates").glob("*.md"))
    known = {str(p.relative_to(root).with_suffix("")) for p in targets} | {p.stem for p in targets if stems[p.stem] == 1}
    text = {p: p.read_text(encoding="utf-8") for p in notes}

    for p in notes:
        r = rel[p]
        for m in WIKILINK.finditer(CODE.sub("", text[p])):
            if m.group(1).strip() not in known:
                err.append(f"{r}: link rusak {m.group(0)}")
        fm = _frontmatter(text[p])
        if fm is None:
            err.append(f"{r}: tidak ada frontmatter")
            continue
        for key in ("project", "type", "updated"):
            if _field(fm, key) in (None, ""):
                err.append(f"{r}: frontmatter kurang '{key}'")
        if _field(fm, "type") and _field(fm, "type") not in TYPES:
            err.append(f"{r}: type '{_field(fm, 'type')}' tidak dikenal")
        if _field(fm, "updated") and not DATE.fullmatch(_field(fm, "updated")):
            err.append(f"{r}: updated harus YYYY-MM-DD")

    home = text.get(root / "Home.md", "")
    for folder in sorted((root / "Projects").glob("*/")):
        main = folder / f"{folder.name}.md"
        if not main.exists():
            err.append(f"Projects/{folder.name}: catatan utama {folder.name}.md tidak ada")
            continue
        fm = _frontmatter(text[main]) or ""
        if _field(fm, "name") != folder.name:
            err.append(f"{rel[main]}: name harus '{folder.name}'")
        if _field(fm, "status") not in STATUSES:
            err.append(f"{rel[main]}: status harus salah satu dari {sorted(STATUSES)}")
        paths = _code_paths(fm)
        if not paths:
            err.append(f"{rel[main]}: code_paths kosong")
        for path in paths:
            if gitutil.toplevel(path) != Path(path):
                err.append(f"{rel[main]}: code_paths bukan root git yang ada: {path}")
        row = next((l for l in home.splitlines() if f"[[Projects/{folder.name}/{folder.name}|" in l), None)
        if row is None:
            err.append(f"Home.md: proyek {folder.name} tidak tercantum")
        elif f"| {_field(fm, 'status')} |" not in row:
            err.append(f"Home.md: status {folder.name} beda dengan catatan utama ({_field(fm, 'status')})")
        if len(text[main].splitlines()) > 100:
            warn.append(f"{rel[main]}: catatan utama {len(text[main].splitlines())} baris (sebaiknya di bawah 100)")
        for p in sorted(folder.glob("*.md")):
            if p != main and f"[[Projects/{folder.name}/{p.stem}" not in text[main]:
                warn.append(f"{rel[p]}: tidak ada di tabel catatan utama")
            if p != main and len(text[p].splitlines()) > 300:
                warn.append(f"{rel[p]}: {len(text[p].splitlines())} baris, pertimbangkan dipecah")
            if p != main and _field(_frontmatter(text[p]) or "", "project") not in (None, folder.name):
                err.append(f"{rel[p]}: project tidak sama dengan folder")
        for p in sorted((folder / "Log").glob("*.md")):
            if not re.fullmatch(rf"{re.escape(folder.name)} - Log \d{{4}}-\d{{2}}", p.stem):
                err.append(f"{rel[p]}: nama log harus '{folder.name} - Log YYYY-MM'")
            if len(text[p].encode()) > 80_000:
                warn.append(f"{rel[p]}: {len(text[p]) // 1000} KB (jangan dibaca penuh; ringkas bulan lama kalau perlu)")
    inbox = [p for p in notes if p.parent.name == "Inbox"]
    if len(inbox) > 10:
        warn.append(f"Inbox berisi {len(inbox)} catatan, jalankan /brain-weekly")
    return err, warn
