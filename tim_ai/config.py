import json
import os
import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROLES = ("planner", "implementer", "reviewer")
AGENTS = ("claude", "codex", "agy", "manual")
IMPLEMENTER_AGENTS = ("claude", "codex", "agy")
COMPONENTS = ("backend", "mobile", "web")
EXTRA_KINDS = ("product", "architect", "designer", "qa", "tech_lead", "reviewer", "critic", "resolver", "auditor", "fixer", "security", *COMPONENTS)
WRITER_KINDS = ("implementer", "qa", "fixer", *COMPONENTS)
ROLE_NAME = re.compile(r"[a-z][a-z0-9_]{1,30}")
ARG_VALUE = re.compile(r"[A-Za-z0-9._:/\[\]-]{1,80}")


def path(p=None):
    return Path(p or os.environ.get("TIM_AI_CONFIG") or ROOT / "config.toml")


def split(slot):
    """Satu entri rantai: "agy" (model bawaan peran) atau "agy:claude-opus-5-5-medium" (model khusus entri itu)."""
    agent, _, model = slot.partition(":")
    return agent, model or None


def model_of(cfg, role, slot):
    agent, model = split(slot)
    return model or cfg["roles"][role]["models"].get(agent)


def rows(cfg, role):
    """Rantai peran sebagai baris untuk dashboard: [{agent, model, effort}]."""
    r = cfg["roles"][role]
    return [{"agent": split(s)[0], "model": model_of(cfg, role, s) or "", "effort": r["efforts"].get(split(s)[0], "")} for s in chain(cfg, role)]


def mentioned_dirs(text, repo):
    """Folder di luar repo yang disebut di teks (path mutlak, boleh berspasi). Agy hanya bisa membaca folder yang didaftarkan lewat --add-dir."""
    repo, found = Path(repo).resolve(), []
    for m in re.finditer(r"/(?:home|mnt|opt|srv|media|tmp)/[^\n`\"'),;:<>]*", text):
        words = m.group(0).rstrip(" .").split(" ")
        for n in range(len(words), 0, -1):
            p = Path(" ".join(words[:n]).rstrip(" ./") or "/")
            if p.exists():
                p = (p if p.is_dir() else p.parent).resolve()
                if p != repo and repo not in p.parents and p not in repo.parents and str(p) not in found and len(p.parts) > 3:
                    found.append(str(p))
                break
    return found


def read_dirs(cfg, repo, text):
    return list(dict.fromkeys([*(str(Path(d).expanduser()) for d in cfg["projects"].get(str(repo), {}).get("read_dirs", [])), *mentioned_dirs(text, repo)]))


def load(p=None):
    cfg = tomllib.loads(path(p).read_text(encoding="utf-8"))
    cfg["vault"] = str(Path(cfg.get("vault", "~/Documents/Second Brain")).expanduser())
    cfg.setdefault("max_rounds", 2)
    cfg.setdefault("plan_rounds", 1)
    cfg.setdefault("max_questions", 3)
    cfg.setdefault("audit_timeout", 600)
    cfg.setdefault("audit_llm", "auto")
    cfg.setdefault("security_ai", "auto")
    cfg.setdefault("skills", {})
    cfg.setdefault("verify_timeout", 600)
    cfg.setdefault("agents", {})
    cfg.setdefault("env", {})
    cfg.setdefault("projects", {})
    cfg.setdefault("repos", {})
    cfg.setdefault("writer_only", [])
    cfg.setdefault("pm_coordination", False)
    cfg.setdefault("pm_skills_and_journal", False)
    for r in cfg.get("roles", {}).values():
        r.setdefault("fallback", [])
        r.setdefault("models", {})
        r.setdefault("efforts", {})
        r.setdefault("timeout", 900)
    validate(cfg)
    return cfg


def kind(cfg, role):
    return role if role in ROLES else cfg["roles"][role].get("kind", "reviewer")


def read_only(cfg, role):
    return kind(cfg, role) not in WRITER_KINDS


def role_names(cfg):
    return [*ROLES, *(r for r in cfg["roles"] if r not in ROLES)]


def security_mode(cfg, repo):
    return cfg["projects"].get(str(repo), {}).get("security_ai") or cfg["security_ai"]


def skill_path(cfg, name):
    return Path(cfg["skills"].get(name, f"~/.claude/skills/{name}/SKILL.md")).expanduser()


def audit_commands(cfg, repo):
    return list(cfg["projects"].get(str(repo), {}).get("audit", []))


def allow_commands(cfg, repo):
    """Perintah tambahan yang boleh dijalankan penulis kode (masuk allowlist) tanpa ikut dijalankan orkestrator."""
    return list(cfg["projects"].get(str(repo), {}).get("allow", []))


def validate(cfg):
    for key in ("pm_coordination", "pm_skills_and_journal"):
        if not isinstance(cfg.get(key, False), bool):
            raise ValueError(f"{key} harus true atau false")
    if not isinstance(cfg["skills"], dict) or any(not isinstance(value, str) for value in cfg["skills"].values()):
        raise ValueError("skills harus berisi nama dan path SKILL.md")
    for anchor, components in cfg.get("repos", {}).items():
        if not Path(anchor).is_absolute() or not isinstance(components, dict) or not components or components.keys() - set(COMPONENTS):
            raise ValueError("repos harus berisi root absolut dengan komponen backend, mobile, atau web")
        if any(not isinstance(p, str) or not Path(p).is_absolute() for p in components.values()):
            raise ValueError(f"repos.{anchor}: path komponen harus absolut")
    if cfg["security_ai"] not in ("auto", "always", "never"):
        raise ValueError("security_ai harus auto, always, atau never")
    for repo, p in cfg["projects"].items():
        if p.get("security_ai", "auto") not in ("auto", "always", "never"):
            raise ValueError(f"projects.{repo}.security_ai harus auto, always, atau never")
    if cfg["audit_llm"] not in ("auto", "always", "never"):
        raise ValueError("audit_llm harus auto, always, atau never")
    if not isinstance(cfg["audit_timeout"], int) or not 10 <= cfg["audit_timeout"] <= 3600:
        raise ValueError("audit_timeout harus angka 10-3600 detik")
    for key, top in (("max_rounds", 5), ("plan_rounds", 3), ("max_questions", 5)):
        if not isinstance(cfg[key], int) or not 0 <= cfg[key] <= top:
            raise ValueError(f"{key} harus angka 0-{top}")
    roles = cfg.get("roles", {})
    for role in ROLES:
        if role not in roles:
            raise ValueError(f"peran inti '{role}' tidak ada di config")
    for role, r in roles.items():
        if role not in ROLES and not ROLE_NAME.fullmatch(role):
            raise ValueError(f"nama peran '{role}' tidak valid (huruf kecil, angka, garis bawah; 2-31 karakter)")
        if role not in ROLES and r.get("kind", "reviewer") not in EXTRA_KINDS:
            raise ValueError(f"peran {role}: jenis harus salah satu dari {', '.join(EXTRA_KINDS)}")
        chain = [r.get("agent"), *r["fallback"]]
        if len(set(chain)) != len(chain):
            raise ValueError(f"peran {role}: entri yang sama muncul dua kali (agen yang sama boleh asal modelnya beda, tulis agen:model)")
        for slot in chain:
            a, m = split(slot) if isinstance(slot, str) else (slot, None)
            if a not in AGENTS:
                raise ValueError(f"peran {role}: agen tidak dikenal '{a}'")
            if m is not None and (a == "manual" or not ARG_VALUE.fullmatch(m)):
                raise ValueError(f"peran {role}: model '{m}' pada '{slot}' tidak valid")
            if kind(cfg, role) in WRITER_KINDS and a not in IMPLEMENTER_AGENTS:
                raise ValueError(f"peran {role} tidak mendukung agen '{a}' (pilihan: {', '.join(IMPLEMENTER_AGENTS)})")
            if kind(cfg, role) not in WRITER_KINDS and a in cfg.get("writer_only", []):
                raise ValueError(f"peran {role}: agen '{a}' hanya boleh menulis kode (writer_only), tidak untuk merencanakan, mengkritik, atau mereview")
        for v in [*r["models"].values(), *r["efforts"].values()]:
            if not isinstance(v, str) or not ARG_VALUE.fullmatch(v):
                raise ValueError(f"peran {role}: nilai model/effort '{v}' tidak valid")
        if not isinstance(r["timeout"], int) or not 5 <= r["timeout"] <= 7200:
            raise ValueError(f"peran {role}: timeout harus angka 5-7200 detik")


def chain(cfg, role):
    r = cfg["roles"][role]
    return [r["agent"], *r["fallback"]]


def command(cfg, agent):
    return list(cfg["agents"].get(agent, [agent]))


def verify_commands(cfg, repo):
    return list(cfg["projects"].get(str(repo), {}).get("verify", []))


def _value(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, list):
        return "[" + ", ".join(map(_value, v)) + "]"
    return json.dumps(v, ensure_ascii=False)


def _key(k):
    return k if re.fullmatch(r"[A-Za-z0-9_-]+", k) else json.dumps(k, ensure_ascii=False)


def dumps(d, prefix=""):
    out = [f"{_key(k)} = {_value(v)}" for k, v in d.items() if not isinstance(v, dict)]
    for k, v in d.items():
        if isinstance(v, dict) and v:
            name = prefix + _key(k)
            out += ["", f"[{name}]", dumps(v, name + ".")]
    return "\n".join(out)


def save_role(name, role, p=None):
    def change(raw):
        if role is None:
            if name in ROLES:
                raise ValueError("peran inti tidak bisa dihapus")
            if name not in raw.get("roles", {}):
                raise KeyError(name)
            del raw["roles"][name]
        else:
            raw.setdefault("roles", {})[name] = role
    update(change, p)


def update(change, p=None):
    """Ubah config.toml lewat change(raw), validasi, lalu ganti file. Komentar di file tidak dipertahankan."""
    p = path(p)
    raw = tomllib.loads(p.read_text(encoding="utf-8"))
    change(raw)
    tmp = p.with_name(p.name + ".tmp")
    tmp.write_text(dumps(raw).strip() + "\n", encoding="utf-8")
    try:
        load(tmp)
    except Exception:
        tmp.unlink()
        raise
    os.replace(tmp, p)
