import re
from pathlib import Path

from . import gitutil

BLOCK = re.compile(r"""Schema::(create|table)\s*\(\s*(['"])([^'"]+)\2\s*,""")
DECLARATION = re.compile(r"""\$table->(\w+)\s*\((\s*(?:\[[^\]]*\]|['"][^'"]+['"])?)[^;]*;""")
LITERAL = re.compile(r"""['"]([^'"]+)['"]""")
KEYS = {"primary", "unique", "index", "fullText", "spatialIndex", "foreign"}
SHORTHANDS = {"id", "timestamps", "timestampsTz", "softDeletes", "softDeletesTz", "rememberToken"}
COLUMN_NAMES = {
    "timestamps": ("created_at", "updated_at"), "timestampsTz": ("created_at", "updated_at"),
    "softDeletes": ("deleted_at",), "softDeletesTz": ("deleted_at",), "rememberToken": ("remember_token",),
}


def errors(source):
    up = re.split(r"\bfunction\s+down\s*\(", source, maxsplit=1)[0]
    blocks = list(BLOCK.finditer(up))
    for i, block in enumerate(blocks):
        action, _, table = block.groups()
        end = blocks[i + 1].start() if i + 1 < len(blocks) else len(up)
        columns, constraints, implicit_ids = set(), set(), set()
        for call in DECLARATION.finditer(up, block.end(), end):
            kind, args = call.groups()
            names = tuple(LITERAL.findall(args))
            if kind in KEYS and names:
                key = kind, tuple(n.lower() for n in names)
                if key in constraints:
                    yield f"{table}: {kind} ganda untuk {', '.join(names)}"
                constraints.add(key)
            elif not kind.startswith(("drop", "rename")):
                if kind in SHORTHANDS and not names:
                    names = COLUMN_NAMES.get(kind, ("id",))
                for name in names:
                    name = name.lower()
                    if name in columns:
                        yield f"{table}: kolom ganda {name}"
                    columns.add(name)
                    for flag in re.findall(r"->(unique|index)\s*\(", call.group(0)):
                        key = flag, (name,)
                        if key in constraints:
                            yield f"{table}: {flag} ganda untuk {name}"
                        constraints.add(key)
                    if kind == "foreignId" and not re.search(r"->constrained\s*\(", call.group(0)):
                        implicit_ids.add(name)
        for kind, names in sorted(constraints):
            for name in names:
                if action == "create" and name not in columns:
                    yield f"{table}: {kind} menunjuk kolom yang tidak dideklarasikan: {name}"
                if kind == "foreign":
                    implicit_ids.discard(name)
        for name in sorted(implicit_ids):
            yield f"{table}: foreignId {name} tanpa foreign key"


def check(repo):
    changed = gitutil.git(repo, "diff", gitutil.base(repo), "--name-only", "--no-renames", "-z").split("\0")
    paths = set(changed) | set(gitutil.untracked(repo))
    files = [Path(repo) / p for p in sorted(paths) if p.startswith("database/migrations/") and p.endswith(".php")]
    findings = []
    for file in files:
        if file.is_file() and not file.is_symlink():
            findings.extend(f"{file.relative_to(repo)}: {issue}" for issue in errors(file.read_text(encoding="utf-8")))
    return findings, len(files)
