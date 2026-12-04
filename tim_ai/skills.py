import re
from pathlib import Path

NAME = re.compile(r"[a-z0-9][a-z0-9_:-]{0,79}\Z")
MAX_PER_TASK = 4
BODY_LIMIT = 60000
TRUNCATED = "\n[bagian akhir dipotong]"


def read(path, limit=BODY_LIMIT):
    path = Path(path)
    try:
        if path.resolve() != path or not path.is_file():
            return ""
        with path.open("rb") as file:
            content = file.read(limit + 1)
    except (OSError, RuntimeError):
        return ""
    return content[:limit].decode("utf-8", errors="replace") + (TRUNCATED if len(content) > limit else "")


def header(path):
    try:
        with path.open(encoding="utf-8", errors="replace") as file:
            first = file.readline(8)
            if first != "---\n":
                return "", bool(first)
            lines = [first]
            size = len(first)
            while size < 6000 and (line := file.readline(6000 - size)):
                lines.append(line)
                size += len(line)
                if line.rstrip() == "---":
                    break
            return "".join(lines), True
    except OSError:
        return "", False


def identity(text, fallback):
    meta = re.split(r"(?m)^---[ \t]*$", text[4:], maxsplit=1)[0] if text.startswith("---\n") else ""

    def field(name):
        match = re.search(rf"(?m)^{name}:[ \t]*(.*)$", meta)
        if not match:
            return ""
        value = match[1].strip()
        if value.startswith((">", "|")):
            lines = []
            for line in meta[match.end() + 1:].splitlines():
                if line and not line[0].isspace():
                    break
                lines.append(line.strip())
            value = " ".join(lines)
        return " ".join(value.strip("\"'").split())
    return field("name") or fallback, field("description")


def inventory(cfg, repos=()):
    home = Path.home()
    items = {}

    def add(key, path, source):
        if key in items or not NAME.fullmatch(key):
            return
        try:
            path = path.expanduser().resolve()
        except (OSError, RuntimeError):
            return
        if path.name != "SKILL.md":
            return
        meta, available = header(path) if path.is_file() else ("", False)
        title, description = identity(meta, key)
        items[key] = {"id": key, "name": title[:100], "description": description[:300], "path": str(path),
                      "source": source, "available": available}

    for key, path in cfg.get("skills", {}).items():
        add(key, Path(path), "config.toml")
    roots = [(Path(repo) / tool / "skills", "Proyek") for repo in repos for tool in (".agents", ".codex", ".claude")]
    roots += [(home / tool / "skills", label) for tool, label in ((".agents", "Agents"), (".codex", "Codex"), (".claude", "Claude"))]
    for root, label in roots:
        for pattern in ("*/SKILL.md", ".system/*/SKILL.md", "synced/*/*/SKILL.md"):
            for file in sorted(root.glob(pattern)):
                add(file.parent.name, file, label)
    cache = home / ".codex/plugins/cache"
    for file in sorted(cache.glob("*/*/*/skills/*/SKILL.md"), reverse=True):
        add(file.parent.name, file, "Plugin Codex")
    return dict(sorted(items.items()))


def brief(catalog):
    return "\n".join(f"- {key}: {item['description'][:160] or item['name']}" for key, item in catalog.items() if item["available"]) or "(tidak ada skill yang tersedia)"


def problems(items, catalog):
    keys = [item["id"] for item in items]
    unavailable = sorted({key for key in keys if key not in catalog or not catalog[key]["available"]})
    errors = [f"Skill tidak tersedia: {', '.join(unavailable)}"] if unavailable else []
    if len(keys) != len(set(keys)) or len(keys) > MAX_PER_TASK:
        errors.append(f"Pilih maksimal {MAX_PER_TASK} skill berbeda per tugas.")
    if any(not item["reason"].strip() or len(item["reason"]) > 300 for item in items):
        errors.append("Setiap pilihan skill perlu alasan, maksimal 300 karakter.")
    return errors
