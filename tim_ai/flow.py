import fcntl
import os
import re
import sys
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from copy import deepcopy
from pathlib import Path

from . import agents, audit, config, contract, events, gitutil, runner, schemas, skills, team, vault

PROMPTS = Path(__file__).resolve().parent.parent / "prompts"
STAGES = {
    "run": ["product", "architecture", "design", "plan", "critique", "approve", "implement", "qa", "verify", "review", "audit", "summary"],
    "plan": ["product", "architecture", "design", "plan", "critique", "summary"],
    "review": ["verify", "review", "summary"],
    "audit": ["verify", "audit", "summary"],
}
PARTIAL_NOTE = ("\n\nAda pekerjaan setengah jadi dari percobaan sebelumnya yang terhenti sebelum selesai (waktu habis atau agen gagal). "
                "Cek `git status` dan `git diff` dulu, lanjutkan dari situ. Jangan mulai ulang dan jangan hapus yang sudah ada.\n")
CONTRACT_RULES = (
    "Isi contract dengan endpoint yang berubah. Tulis method dan path publik, lalu request dan response sebagai daftar field berisi name, type, required. "
    "Gunakan nama berjalur seperti items[].id untuk field bersarang. Daftar kosong berarti tidak ada field. "
    "Siapkan satu binding per komponen yang melayani atau memakai endpoint. Isi component sesuai arahan PM, source dan manifest sebagai path relatif repo, "
    "serta path_literal sesuai deklarasi route atau client. Perubahan segmen seperti prefix route harus terlihat pada path publik. "
    "Manifest JSON harus bisa dihasilkan dari, atau dicek dengan tes yang menjalankan, kode tiap komponen."
)
EXIT = {"done": 0, "error": 1, "refused": 2, "waiting_manual": 3, "waiting_decision": 4, "aborted": 5, "needs_attention": 6, "blocked": 6, "waiting_approval": 10, "cancelled": 0}


VERDICTS = ["approve", "revise", "blocked"]
SEVERITIES = ["minor", "major", "blocker"]


class Stop(Exception):
    def __init__(self, status, message):
        super().__init__(message)
        self.status = status
        self.message = message


def say(msg):
    print(msg, flush=True)


def slug(text):
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")[:30] or "run"


def render(role, kind, **v):
    v.setdefault("role", role)
    text = (PROMPTS / f"{kind}.md").read_text(encoding="utf-8").replace("{{common}}", (PROMPTS / "_common.md").read_text(encoding="utf-8"))
    for k, val in v.items():
        text = text.replace("{{" + k + "}}", str(val))
    return text


def norm(text):
    return re.sub(r"\s+", " ", text).strip()


def add_finding(acc, f):
    """Tambah temuan; yang sama berkas dan barisnya (line > 0) digabung: severity terberat, semua alasan tetap ada."""
    if f["line"] > 0:
        for m in acc:
            if m["file"] == f["file"] and m["line"] == f["line"]:
                if SEVERITIES.index(f["severity"]) > SEVERITIES.index(m["severity"]):
                    m["severity"] = f["severity"]
                if f["reason"] not in m["reason"]:
                    m["reason"] += " | " + f["reason"]
                if f["suggestion"] and f["suggestion"] not in m["suggestion"]:
                    m["suggestion"] = f"{m['suggestion']} | {f['suggestion']}".strip(" |")
                m["evidence"] = m.get("evidence") or f.get("evidence", "")
                return
    acc.append(dict(f))


def check_quotes(repo, findings, diff):
    """Tandai temuan blocker atau major yang kutipannya (`evidence`) tidak ada di berkas atau diff. Hanya menandai; severity tidak diubah."""
    root, hay_diff, marked = Path(repo).resolve(), norm(diff), 0
    for f in findings:
        if f["severity"] == "minor" or f["reason"].startswith("[tanpa kutipan]") or f["reason"].startswith("[kutipan tidak ditemukan]"):
            continue
        quote = norm(f.get("evidence", ""))
        if not quote:
            tag = "[tanpa kutipan] "
        else:
            text = ""
            try:
                path = (root / f["file"]).resolve()
                if path.is_relative_to(root) and not any(p in (".git", ".tim-ai") or p.startswith(".env") for p in path.relative_to(root).parts):
                    text = norm(path.read_text(encoding="utf-8", errors="replace"))
            except (OSError, ValueError):
                pass
            if quote in text or quote in hay_diff:
                continue
            tag = "[kutipan tidak ditemukan] "
        f["reason"] = tag + f["reason"]
        marked += 1
    return marked


class Run:
    def __init__(self, cfg, state):
        self.cfg = cfg = deepcopy(cfg)
        self.s = state
        self.repo = Path(state["repo"])
        self.dir = self.repo / ".tim-ai" / "runs" / state["id"]
        self.repos = {component: Path(path) for component, path in state.get("repos", {}).items()}
        self.pm_extras = state.get("pm_skills_and_journal", False)
        self.skill_catalog = events.read_json(self.path("skill-catalog.json"), {}) if self.pm_extras else {}
        self.lock = threading.RLock()
        for role, info in state.get("roles", {}).items():
            cfg["roles"].setdefault(role, {"agent": info["chain"][0], "fallback": info["chain"][1:], "models": {}, "efforts": {}, "timeout": 900, "kind": info.get("kind", "reviewer")})
            cfg["roles"][role].update(info.get("settings", {}), agent=info["chain"][0], fallback=info["chain"][1:])
            if "kind" in info:
                cfg["roles"][role]["kind"] = info["kind"]
        for role, per_agent in state.get("models", {}).items():
            cfg["roles"][role]["models"].update(per_agent)

    def set_model(self, role, agent, model):
        self.cfg["roles"][role]["models"][agent] = model
        self.s.setdefault("models", {}).setdefault(role, {})[agent] = model

    def save(self):
        with self.lock:
            events.write_json(self.dir / "state.json", self.s)

    def ev(self, kind, **d):
        with self.lock:
            events.emit(self.dir, kind, **d)

    def path(self, name):
        return self.dir / name

    def roots(self):
        return sorted({self.repo, *self.repos.values()})

    def repo_artifact(self, filename, component=""):
        stem, suffix = os.path.splitext(filename)
        return self.path(f"{stem}-{component}{suffix}" if component else filename)

    def repo_list(self):
        return "\n".join(f"- {c}: {p}" for c, p in self.repos.items()) or str(self.repo)

    def work_repos(self):
        if not self.repos:
            return {"": self.repo}
        product = events.read_json(self.path("product.json"))
        if not product:
            return self.repos
        components = set(product["components"]) | set(self.s.get("implemented_repos", []))
        return {c: p for c, p in self.repos.items() if c in components}

    def writers(self):
        product = events.read_json(self.path("product.json"), {})
        components = product.get("components", [])
        if not self.repos:
            if self.s.get("team_pm") and set(components) <= set(config.COMPONENTS):
                roles = {self.roles_of(c)[0]: (c, self.repo) for c in components if self.roles_of(c)}
                if roles and len(roles) == len(set(components)):
                    return roles
            return {"implementer": ("", self.repo)}
        writers = {}
        for component in components:
            roles = self.roles_of(component)
            if not roles:
                raise Stop("waiting_decision", f"Komponen {component} perlu peran penulis di config. Tambahkan perannya lalu mulai run baru.")
            writers[roles[0]] = (component, self.repos[component])
        return writers

    def begin(self, title, **d):
        """Satu langkah kerja bernomor (rencana, kritik, implementasi, review, ...). Dashboard menyusun urutan kerja dari event ini."""
        with self.lock:
            n = self.s["steps"] = self.s.get("steps", 0) + 1
            step = {"n": n, "title": title, "stage": self.s["stage"], **d}
            self.s["now"] = step
            self.save()
            self.ev("step", **step)
        return n

    def title_of(self, role, rnd):
        """Judul langkah untuk peran dan ronde ini, dan apakah langkah ini kembali dari langkah yang lebih akhir (revisi)."""
        kind, info = config.kind(self.cfg, role), self.s["roles"][role]
        who = info.get("label") or role
        tag = str(rnd)
        if kind == "designer" and tag.endswith("design"):
            return f"Review desain ronde {self.s['round'] + 1}: {who}", False
        if kind in ("product", "architect", "designer"):
            title = {"product": "Prioritas dan kriteria selesai", "architect": "Rancangan arsitektur", "designer": "Rancangan alur layar"}[kind]
            return f"{title}: {who}", rnd != 0
        if kind == "planner":
            return ("Menyusun rencana", False) if rnd == 0 else (f"Revisi rencana setelah kritik ronde {rnd}", True)
        if kind == "critic":
            return f"Kritik rencana ronde {rnd + 1}: {who}", False
        if kind == "implementer" or kind in config.COMPONENTS:
            if "q" in tag:
                return f"Lanjut implementasi setelah penengah menjawab (pertanyaan {tag.split('q')[1]})", True
            title = "Implementasi awal" if rnd == 0 else f"Implementasi perbaikan dari review ronde {rnd}"
            return title + (f": {who}" if role != "implementer" else ""), rnd != 0
        if kind == "resolver":
            return f"Penengah menjawab pertanyaan implementer: {who}", False
        if kind == "qa":
            return f"QA ronde {self.s['round'] + 1}: {who}", self.s["round"] > 0
        if kind in ("reviewer", "tech_lead"):
            return f"Review ronde {rnd + 1}" + ("" if role == "reviewer" else f": {who}"), False
        if kind == "auditor":
            return f"Audit akhir: {who}", False
        if kind == "security":
            return f"Pemeriksaan keamanan: {who}", False
        return f"Perbaikan temuan audit: {who}", True

    def read_dirs(self, repo, read_only):
        parts = [self.s["feature"], *(self.path(n).read_text(encoding="utf-8") for n in ("plan.json", "decisions.md") if self.path(n).exists())]
        dirs = config.read_dirs(self.cfg, repo, "\n".join(parts))
        if self.repos:
            if read_only:
                dirs.extend(str(p) for p in self.roots() if p != repo)
            else:
                dirs = [d for d in dirs if not any(Path(d).resolve().is_relative_to(p) for p in self.roots() if p != repo)]
            if repo != self.repo:
                dirs.append(str(self.dir))
        return list(dict.fromkeys(dirs))

    def set_stage(self, stage):
        self.s["stage"] = stage
        self.save()
        self.ev("stage", stage=stage, round=self.s["round"])

    def next_stage(self):
        order = STAGES[self.s["mode"]]
        self.set_stage(order[order.index(self.s["stage"]) + 1])

    def output_file(self, role, rnd, agent):
        return f"manual/{role}-r{rnd}.json" if agent == "manual" else f"agents/{role}-r{rnd}.out.json"

    def roles_of(self, kind):
        return [r for r, info in self.s["roles"].items() if r not in config.ROLES and info.get("kind", "reviewer") == kind]

    def call_many(self, calls):
        """Panggil beberapa peran baca-saja bersamaan; hasil urut sesuai calls."""
        if len(calls) == 1:
            role, rnd, v = calls[0]
            return [(role, *self.call_role(role, rnd, v))]
        with ThreadPoolExecutor(len(calls)) as pool:
            futures = [pool.submit(self.call_role, role, rnd, v) for role, rnd, v in calls]
        results, stop = [], None
        for (role, _, _), f in zip(calls, futures):
            try:
                results.append((role, *f.result()))
            except Stop as e:
                stop = stop or e
        if stop:
            raise stop
        return results

    def verify_cmds(self, repo=None):
        return self.s.get("verify_repos", {}).get(str(repo or self.repo), self.s["verify"])

    def audit_cmds(self, repo=None):
        repo = repo or self.repo
        cmds = audit.stack_commands(self.cfg["vault"], repo, "audit") + config.audit_commands(self.cfg, repo)
        return list(dict.fromkeys(cmds))

    def writer_sandbox(self, prefix, repo):
        roots = self.roots()
        protected = {repo / ".tim-ai", *(root for root in roots if root != repo)}
        protected.update(path for root in roots for path in gitutil.metadata_dirs(root))
        vault_path = Path(self.cfg["vault"]).resolve()
        if vault_path.is_dir():
            protected.add(vault_path)
        return [*prefix, *(arg for folder in sorted(protected) for arg in ("--ro-bind", str(folder), str(folder)))]

    def call_role(self, role, rnd, vars, prompt_kind=None, schema_name=None, validate=None, *,
                  consultation=False, title=None, optional=False, parallel=(), sandbox=(), batch_id=None,
                  chosen_skills=None):
        s = self.s
        repo = Path(vars.get("repo", self.repo))
        name = f"{role}-r{rnd}"
        title, back = (title, False) if title else self.title_of(role, rnd)
        n = self.begin(title, role=role, round=self.s["round"], back=back, **({"parallel": batch_id} if batch_id else {}))
        kind = prompt_kind or config.kind(self.cfg, role)
        prompt = render(role, kind, **{"skill_options": "", **vars})
        loaded = []
        if self.pm_extras and schema_name != "pm_product":
            if chosen_skills is None:
                plan_round = rnd if kind in ("architect", "designer") and isinstance(rnd, int) else s["round"]
                product = events.read_json(self.planning_file("product", plan_round)) or events.read_json(self.path("product.json"), {})
                chosen_skills = next((entry["skills"] for entry in product.get("role_skills", []) if entry["role"] == role), [])
            # Agy mengirim seluruh prompt sebagai satu argumen proses.
            allowance = max(0, (100000 - len(prompt.encode("utf-8"))) // max(1, len(chosen_skills)) - 800)
            for pick in chosen_skills:
                item = self.skill_catalog.get(pick["id"], {})
                body = skills.read(item["path"], min(skills.BODY_LIMIT, allowance)) if item.get("available") and allowance else ""
                if not body.strip():
                    self.ev("skill_unavailable", n=n, role=role, skill=pick["id"])
                    continue
                if not loaded:
                    prompt += ("\n## Skill yang ditugaskan PM\n"
                               "Pakai panduan berikut untuk tugas ini sejauh sesuai dengan brief, izin alat, dan aturan wajib di atas.\n")
                prompt += f"\n### {pick['id']}\nAlasan PM: {pick['reason']}\nSumber: {item['path']}\n\n{body}\n"
                loaded.append({**pick, "truncated": body.endswith(skills.TRUNCATED)})
        pfile = self.path(f"prompts/{name}.md")
        pfile.parent.mkdir(exist_ok=True)
        pfile.write_text(prompt, encoding="utf-8")
        if loaded:
            self.ev("skills_loaded", n=n, role=role, skills=loaded, file=f"prompts/{name}.md")
        out_file = self.path(f"agents/{name}.out.json")
        out_file.parent.mkdir(exist_ok=True)
        manual = self.path(f"manual/{name}.json")
        schema_name = schema_name or agents.schema_of(self.cfg, role)
        if manual.exists():
            data = events.read_json(manual)
            problems = schemas.errors(data, schemas.load(schema_name)) if data is not None else ["bukan JSON valid"]
            if validate and not problems:
                problems = validate(data)
            if problems:
                self.pause_manual(role, name, pfile, manual, problems, schema_name)
            self.ev("result", n=n, role=role, agent="manual", file=f"manual/{name}.json", summary=str(data.get("summary", ""))[:300])
            return data, "manual"
        read_only = consultation or config.read_only(self.cfg, role)
        protected = {root: gitutil.fingerprint(root) for root in self.roots()
                     if read_only or (root != repo and (not sandbox or root not in parallel))}
        run_before = gitutil.run_hash(self.dir)
        start_fp = None if read_only else gitutil.fingerprint(repo)
        revision_before = None if read_only else gitutil.revision(repo)
        partial = s.get("partials", {}).get(role) == str(repo) or (
            s.get("partial") == role and s.get("partial_repo", str(repo)) == str(repo))
        last_error = ""
        chain = s["roles"][role]["chain"]
        live = [x for x in chain if x not in s["dead"] and f"{config.split(x)[0]}:*" not in s["dead"]]
        if not live:
            last_error = f"semua entri rantai ditandai habis atau tidak bisa dipakai di run ini ({', '.join(chain)}); tunggu limit pulih, lalu resume"
        dirs = self.read_dirs(repo, read_only)
        for slot in live:
            agent, explicit = config.split(slot)
            model = config.model_of(self.cfg, role, slot)
            if agent == "manual":
                self.pause_manual(role, name, pfile, manual, [], schema_name)
            self.ev("handoff", frm="orchestrator", to=role, agent=agent, file=f"prompts/{name}.md")
            self.ev("agent_start", n=n, role=role, agent=agent, model=model, **({"dirs": dirs} if agent == "agy" and dirs else {}))
            with self.lock:
                s["current"] = {"role": role, "agent": agent, "model": model, "n": n}
                self.save()
            data, last_error = None, ""
            sent = prompt + PARTIAL_NOTE if partial else prompt
            if partial:
                pfile.write_text(sent, encoding="utf-8")
                self.ev("info", message=f"{role} ({agent}) melanjutkan pekerjaan setengah jadi dari percobaan sebelumnya")
            for attempt in (0, 1):
                text = sent if attempt == 0 else sent + f"\n\nJawaban sebelumnya tidak valid: {last_error}\nJawab ulang hanya dengan JSON yang benar sesuai schema.\n"
                try:
                    commands = self.verify_cmds(repo) + config.allow_commands(self.cfg, repo)
                    if config.kind(self.cfg, role) == "fixer":
                        commands += self.audit_cmds(repo)
                    data, res, usage = agents.invoke(self.cfg, agent, role, repo, text, out_file, commands, runner.clean_env(self.cfg), explicit, dirs, schema_name, read_only, sandbox)
                    if validate and (problems := validate(data)):
                        data = None
                        raise agents.InvalidOutput("; ".join(problems))
                    break
                except agents.InvalidOutput as e:
                    last_error = str(e)
                    if attempt == 1 and isinstance(e, agents.Denied):
                        last_error = f"denied: {e}"
                        self.ev("agent_fail", n=n, role=role, agent=agent, model=model, why="denied", detail=str(e)[:300])
                    else:
                        self.ev("retry", n=n, role=role, agent=agent, model=model, reason=last_error[:300])
                except agents.AgentFailure as e:
                    last_error = f"{e.kind}: {e.detail}"
                    self.ev("agent_fail", n=n, role=role, agent=agent, model=model, why=e.kind, detail=e.detail[:300])
                    if e.kind in ("auth", "limit", "missing"):
                        with self.lock:
                            s["dead"].append(slot if e.kind == "limit" else f"{agent}:*")
                    break
                finally:
                    if revision_before is not None and gitutil.revision(repo) != revision_before:
                        raise Stop("aborted", f"{role} ({agent}) mengubah HEAD atau branch di {repo}; run dihentikan.")
                    for root, digest in protected.items():
                        if gitutil.fingerprint(root) != digest:
                            why = "peran baca-saja mengubah isi repo" if read_only else "mengubah repo di luar tanggung jawab peran"
                            raise Stop("aborted", f"{role} ({agent}) {why}: {root}; run dihentikan. Periksa dengan git status.")
                    if gitutil.run_hash(self.dir) != run_before:
                        raise Stop("aborted", f"{role} ({agent}) mengubah berkas di folder run ({self.dir}); run dihentikan. Bandingkan dengan prompts/ dan agents/ di folder itu.")
            if data is None and not read_only and not partial and gitutil.fingerprint(repo) != start_fp:
                partial = True
                with self.lock:
                    if parallel:
                        s.setdefault("partials", {})[role] = str(repo)
                    else:
                        s["partial"] = role
                        s["partial_repo"] = str(repo)
                    self.save()
            if data is None:
                if last_error and not last_error.split(":")[0] in ("auth", "limit", "timeout", "missing", "error", "denied"):
                    raise Stop("error", f"{role} ({agent}) dua kali memberi JSON tidak valid: {last_error}")
                continue
            with self.lock:
                s["used"].append({"role": role, "agent": agent, "model": model, "round": rnd})
                if not read_only:
                    if s.get("partial") == role:
                        s.pop("partial")
                        s.pop("partial_repo", None)
                    if s.get("partials"):
                        s["partials"].pop(role, None)
                        if not s["partials"]:
                            del s["partials"]
                total = s.setdefault("usage", {}).setdefault(agent, {"calls": 0, "in": 0, "out": 0, "cost_usd": 0})
                total["calls"] += 1
                for k in ("in", "out", "cost_usd"):
                    total[k] = round(total[k] + usage.get(k, 0), 4)
            self.ev("result", n=n, role=role, agent=agent, model=model, file=f"agents/{name}.out.json", seconds=res.seconds, usage=usage,
                    verdict=data.get("verdict"), summary=str(data.get("summary", ""))[:300])
            events.write_json(out_file, data)
            if parallel:
                with self.lock:
                    s.setdefault("parallel_results", {})[name] = agent
                    self.save()
            return data, agent
        if optional:
            self.ev("info", message=f"{role} tidak bisa memberi jawaban ({last_error}).")
            return None, None
        if not read_only:
            raise Stop("waiting_decision", f"{role} gagal ({last_error}). Putuskan: tim-ai resume {s['id']} --agent {role}=codex (atau agen lain; atau tunggu limit pulih lalu resume)")
        raise Stop("waiting_decision", f"semua agen {role} gagal ({last_error}). Atur ulang agen lewat: tim-ai resume {s['id']} --agent {role}=<agen>")

    def pause_manual(self, role, name, pfile, manual, problems, schema_name):
        manual.parent.mkdir(exist_ok=True)
        self.s["waiting_for"] = str(manual)
        self.ev("pause", reason="manual", role=role, prompt=str(pfile), output=str(manual), problems=problems)
        msg = f"Menunggu {role} manual.\n  Prompt : {pfile}\n  Tulis  : {manual}\n  Schema : {schemas.path_of(schema_name)}\n  Lalu   : tim-ai resume {self.s['id']}"
        if problems:
            msg += "\n  File belum valid:\n    " + "\n    ".join(problems)
        raise Stop("waiting_manual", msg)

    def stage_plan(self):
        self.write_plan(0, "")
        self.next_stage()

    def planning_vars(self, revision=""):
        return {"feature": self.s["feature"], "repo": self.repo, "repos": self.repo_list(),
                "context": self.path("context.md"), "revision": revision}

    def planning_file(self, name, rnd):
        return self.path(f"{name}-r{rnd}.json" if rnd else f"{name}.json")

    def planning_part(self, kind, name, rnd, revision, enabled=True, *, schema_name=None, validate=None, **extra):
        roles = self.roles_of(kind)
        path = self.planning_file(name, rnd)
        if enabled and roles and not path.exists():
            role = roles[0]
            pm = self.s.get("team_pm")
            if pm and kind in ("architect", "designer"):
                self.ev("team_message", frm=pm, to=role, action="brief",
                        file=self.planning_file("product", rnd).name)
            data, agent = self.call_role(role, rnd, {**self.planning_vars(revision), **extra},
                                          schema_name=schema_name, validate=validate)
            events.write_json(path, data)
            self.ev("handoff", frm=f"{role} ({agent})", to="orchestrator", file=path.name, note=data["summary"])
        return events.read_json(path)

    def plan_product(self, rnd, revision):
        def validate(data):
            unknown = set(data["components"]) - self.repos.keys() if self.repos else set()
            problems = [f"Komponen tidak terdaftar: {', '.join(sorted(unknown))}"] if unknown else []
            if self.pm_extras:
                roles = [entry["role"] for entry in data["role_skills"]]
                if set(roles) - self.s["roles"].keys() or len(set(roles)) != len(roles):
                    problems.append("Isi role_skills dengan nama peran terdaftar dan jangan ulangi peran.")
                for entry in data["role_skills"]:
                    problems.extend(skills.problems(entry["skills"], self.skill_catalog))
                if not data["journal_open"].strip() or len(data["journal_open"]) > 600:
                    problems.append("Tulis catatan mulai berisi lingkup dan target, maksimal 600 karakter.")
            return problems
        scope = ""
        if self.repos:
            scope = "Untuk components, pakai nama komponen terdaftar. Awali setiap affected_files dengan nama komponen, misalnya backend/routes/api.php."
        elif self.s.get("team_pm"):
            scope = "Pakai nama backend, web, dan mobile untuk peran khusus bila sesuai, meskipun kodenya dalam satu repo. File tetap relatif terhadap repo."
        skill_options = ""
        if self.pm_extras:
            skill_options = (
                "Pilih skill yang relevan untuk persiapan dan validasi di role_skills. Untuk tiap pilihan isi id dan reason. "
                "Skill implementasi dipilih lagi saat pembagian tugas. Daftar kosong boleh. "
                "Tulis journal_open untuk log Obsidian dalam bahasa Indonesia. Ringkas lingkup dan target yang direncanakan. "
                "Jangan sertakan rahasia atau klaim pekerjaan sudah selesai.\n"
                f"Peran terdaftar: {', '.join(self.s['roles'])}\nKatalog skill:\n{skills.brief(self.skill_catalog)}"
            )
        return self.planning_part("product", "product", rnd, revision, validate=validate, scope=scope,
                                  schema_name="pm_product" if self.pm_extras else None, skill_options=skill_options)

    def plan_architecture(self, rnd, revision):
        product = events.read_json(self.planning_file("product", rnd))
        needed = product and (product["api"] or product["database"] or len(set(product["components"])) > 1)
        api = product and product["api"]
        if api and not self.roles_of("architect"):
            raise Stop("waiting_decision", "Kontrak API perlu Arsitek. Tambahkan perannya lalu mulai run baru.")
        def validate(data):
            endpoints = data["contract"]
            problems = contract.errors(endpoints)
            if self.repos:
                active = set(product["components"])
                bound = {b["component"] for ep in endpoints for b in ep["bindings"]}
                if bound - active:
                    problems.append(f"Binding di luar komponen aktif: {', '.join(sorted(bound - active))}")
                if "backend" in active and "backend" not in bound:
                    problems.append("Kontrak perlu binding backend untuk API yang diubah.")
                if (active & {"mobile", "web"}) and not (bound & {"mobile", "web"}):
                    problems.append("Kontrak perlu binding client yang memakai API.")
            return problems
        return self.planning_part("architect", "arsitektur", rnd, revision, needed,
                                  schema_name="architecture" if api else None,
                                  validate=validate if api else None,
                                  product=self.planning_file("product", rnd), contract_rules=CONTRACT_RULES if api else "")

    def plan_design(self, rnd, revision):
        product = events.read_json(self.planning_file("product", rnd))
        if not product or not product["ui"] or not self.roles_of("designer"):
            return None
        architecture = self.planning_file("arsitektur", rnd)
        design_guides = "" if self.pm_extras else "\n\n".join(
            self.skill_text(name) for name in ("antislop-ui", "antislop-layoutmobile", "figma-use"))
        return self.planning_part("designer", "desain", rnd, revision,
                                  product=self.planning_file("product", rnd),
                                  architecture=architecture if architecture.exists() else "(tidak diperlukan)", skills=design_guides)

    def stage_product(self):
        product = self.plan_product(0, "")
        if self.pm_extras:
            self.pm_journal("mulai", [product["journal_open"]])
        self.next_stage()

    def stage_architecture(self):
        self.plan_architecture(0, "")
        self.next_stage()

    def stage_design(self):
        self.plan_design(0, "")
        self.next_stage()

    def write_plan(self, rnd, revision):
        product = self.plan_product(rnd, revision)
        if product:
            architecture = self.plan_architecture(rnd, revision)
            design = self.plan_design(rnd, revision)
            if architecture and architecture.get("contract"):
                events.write_json(self.path("contract.json"), {"endpoints": architecture["contract"]})
            else:
                self.path("contract.json").unlink(missing_ok=True)
            parts = [part for part in (product, architecture, design) if part]
            data = {"summary": product["summary"], "steps": [step for part in parts for step in part["steps"]]}
            for key in ("affected_files", "done_criteria", "risks"):
                data[key] = list(dict.fromkeys(item for part in parts for item in part[key]))
            data["done_criteria"] = list(dict.fromkeys([
                *(criterion for feature in product["features"] for criterion in feature["done_criteria"]),
                *data["done_criteria"],
            ]))
            if rnd:
                for name in ("product", "arsitektur", "desain"):
                    part = events.read_json(self.planning_file(name, rnd))
                    if part:
                        events.write_json(self.path(f"{name}.json"), part)
                    else:
                        self.path(f"{name}.json").unlink(missing_ok=True)
            agent = "tim perencana"
        else:
            data, agent = self.call_role("planner", rnd, self.planning_vars(revision))
        events.write_json(self.path("plan.json"), data)
        self.ev("handoff", frm=agent, to="orchestrator", file="plan.json", note=data["summary"])
        say(f"Rencana ({agent}): {data['summary']}")
        for i, st in enumerate(data["steps"], 1):
            say(f"  {i}. {st['title']}")
        if self.s["mode"] == "plan":
            say(f"Rencana lengkap: {self.path('plan.json')}")

    def stage_critique(self):
        critics = self.roles_of("critic")
        n = self.s.get("plan_round", 0)
        while critics and n < self.cfg["plan_rounds"]:
            self.ev("handoff", frm="orchestrator", to="kritikus", file="plan.json", note=f"{len(critics)} kritikus membaca draf rencana")
            draft = self.path(f"plan-draft-r{n}.json")
            events.write_json(draft, events.read_json(self.path("plan.json")))
            base = {"feature": self.s["feature"], "repo": self.repo, "plan": draft, "context": self.path("context.md")}
            results = self.call_many([(r, n, {**base, "focus": self.focus_note(r)}) for r in critics])
            ctx = norm(self.path("context.md").read_text(encoding="utf-8"))
            for _, d, _ in results:
                for p in d["points"]:
                    if p["evidence"] and norm(p["evidence"]) not in ctx:
                        p["point"] = "[kutipan tidak ada di konteks] " + p["point"]
            merged ={"verdict": "revise" if any(d["verdict"] == "revise" for _, d, _ in results) else "ok",
                      "critiques": [{"role": r, "agent": a, **d} for r, d, a in results]}
            events.write_json(self.path(f"critique-r{n}.json"), merged)
            events.write_json(self.path("critique.json"), merged)
            for r, d, a in results:
                self.ev("handoff", frm=f"{r} ({a})", to="orchestrator", file=self.output_file(r, n, a), note=f"{d['verdict']}: {d['summary']}")
                say(f"Kritik {r} ({a}): {d['verdict']}, {len(d['points'])} poin. {d['summary']}")
            if merged["verdict"] == "ok":
                break
            self.ev("handoff", frm="kritikus", to=(self.roles_of("product") or ["planner"])[0], file=f"critique-r{n}.json", note="susun rencana final")
            self.write_plan(n + 1, f"\nIni revisi rencana putaran {n + 1}. Draf sebelumnya: {draft}. Kritik dari agen lain: {self.path(f'critique-r{n}.json')}. "
                            "Baca keduanya dan cek ke kode. Ambil masukan yang benar, abaikan yang tidak sesuai kode, lalu tulis rencana final yang lengkap (bukan hanya perubahannya). "
                            "Masukan yang sengaja tidak diambil tulis di `risks` beserta alasannya.\n")
            n += 1
            self.s["plan_round"] = n
            self.save()
        self.next_stage()

    def focus_note(self, role):
        focus = self.s["roles"][role].get("focus") or "(tidak diisi)"
        return f"\nFokus khusus peran `{role}`: {focus}\n"

    def stage_approve(self):
        if self.s["auto"] or self.s.get("approved"):
            return self.next_stage()
        if sys.stdin.isatty():
            if input("Setujui rencana dan lanjut implementasi? [y/N] ").strip().lower() == "y":
                return self.next_stage()
            raise Stop("cancelled", "Rencana tidak disetujui. Run dihentikan.")
        raise Stop("waiting_approval", f"Menunggu persetujuan rencana ({self.path('plan.json')}). Lanjutkan: tim-ai resume {self.s['id']}")

    def revision_note(self, kind):
        n = self.s["round"]
        if kind == "implementer" and self.s.get("note"):
            return f"\nCatatan dari pemilik repo (wajib diikuti): {self.s['note']}\n" + self.revision_note_round(kind, n)
        return self.revision_note_round(kind, n)

    def revision_note_round(self, kind, n):
        if n == 0:
            return ""
        if kind == "implementer":
            return f"\nIni putaran revisi {n}. Perbaiki hanya temuan di {self.path('review.json')} dan kegagalan di {self.path('verify.log')}. Jangan menambah cakupan.\n"
        return f"\nIni putaran revisi {n}. Pastikan tiap temuan di review sebelumnya ({self.path(f'review-r{n - 1}.json')}) sudah beres.\n"

    def stage_implement(self):
        rnd = self.s["round"]
        target = self.s.get("revision_target")
        if target in self.planning_roles() and self.s.get("planning_revision") != rnd:
            self.revise_planning(target, rnd)
        writers = self.writers()
        self.save_audit_baselines()
        if self.s.get("team_pm"):
            active = {target: writers[target]} if target in writers else writers
            waiting = team.Team(self, active, writers).work()
            if waiting:
                raise Stop("waiting_decision", self.ask_human(waiting, "PM perlu keputusanmu untuk melanjutkan tugas yang tertahan."))
        elif self.repos:
            active = {target: writers[target]} if target in writers else writers
            for role, (component, repo) in active.items():
                saved = self.repo_artifact(f"implement-done-r{rnd}.json", component)
                if not saved.exists():
                    data = self.implement(role, component, repo)
                    events.write_json(saved, data)
                self.s["implemented_repos"] = sorted(set(self.s.get("implemented_repos", [])) | {component})
                self.save()
            reports = {c: events.read_json(self.repo_artifact("implement.json", c)) for c in self.work_repos()}
            events.write_json(self.path("implement.json"), {
                "summary": " | ".join(f"{c}: {d['summary']}" for c, d in reports.items() if d),
                "unfinished": [f"{c}: {note}" for c, d in reports.items() if d for note in d["unfinished"]],
                "components": reports,
            })
        else:
            self.implement("implementer", "", self.repo)
        self.next_stage()

    def save_audit_baselines(self):
        for component, repo in self.work_repos().items():
            cmds = self.audit_cmds(repo)
            baseline = self.repo_artifact("audit-baseline.json", component)
            if cmds and not baseline.exists():
                self.ev("info", message=f"baseline audit {repo.name}: {len(cmds)} cek sebelum ada perubahan")
                events.write_json(baseline, audit.baseline(cmds, repo, runner.clean_env(self.cfg), self.cfg["audit_timeout"]))

    def implement_vars(self, component, repo, revision):
        return {
            "feature": self.s["feature"], "repo": repo, "plan": self.path("plan.json"), "context": self.path("context.md"),
            "verify": ", ".join(self.verify_cmds(repo)) or "(tidak ada yang dikonfigurasi)", "revision": revision,
            "decisions": self.decisions_path(), "contract": self.contract_note(),
            "component": f"Komponenmu: {component}. Kerjakan bagian {component} di repo ini." if component else "",
            "team_instruction": "",
        }

    def implement(self, role, component, repo):
        rnd = self.s["round"]
        resolvers = self.roles_of("resolver")
        asked, tag = 0, rnd
        while True:
            latest = self.repo_artifact("implement.json", component)
            revision = self.revision_note("implementer") + self.s.get("pending", "")
            data, agent = self.call_role(role, tag, self.implement_vars(component, repo, revision), prompt_kind="implementer")
            self.s.pop("pending", None)
            self.s.pop("note", None)
            report = self.repo_artifact(f"implement-r{tag}.json", component)
            events.write_json(report, data)
            events.write_json(latest, data)
            self.ev("handoff", frm=f"{role} ({agent})", to="orchestrator", file=latest.name, note=data["summary"])
            say(f"Implementasi ronde {tag} ({agent}): {data['summary']}")
            if not data["questions"]:
                return data
            if not resolvers or asked >= self.cfg["max_questions"]:
                raise Stop("waiting_decision", self.ask_human(data["questions"], "Implementer bertanya" + ("" if resolvers else " dan tidak ada penengah di config") + "."))
            asked += 1
            self.s["pending"] = self.resolve(resolvers[0], f"{rnd}q{asked}", report.name, data["questions"], role, component, repo)
            self.save()
            tag = f"{rnd}q{asked}"

    def planning_roles(self):
        return [roles[0] for kind, file in (("product", "product"), ("architect", "arsitektur"), ("designer", "desain"))
                if (roles := self.roles_of(kind)) and self.path(f"{file}.json").exists()]

    def revise_planning(self, target, rnd):
        tag = f"review{rnd}"
        for kind, name in (("product", "product"), ("architect", "arsitektur"), ("designer", "desain")):
            if target in self.roles_of(kind):
                break
            data = events.read_json(self.path(f"{name}.json"))
            if data and not self.planning_file(name, tag).exists():
                events.write_json(self.planning_file(name, tag), data)
        self.write_plan(tag, f"Perbaiki temuan untuk peranmu di {self.path('review.json')}. Baca rencana sebelumnya di {self.path('plan.json')} dan pertahankan cakupan yang disetujui.")
        self.s["planning_revision"] = rnd
        self.save()

    def decisions_path(self):
        ds = self.s.get("decisions", [])
        lines = [f"- {d['question']}\n  Jawaban ({d['decision']}): {d['answer']} (dasar: {d['basis']})" for d in ds]
        if self.s.get("team_pm"):
            board = events.read_json(self.path("team.json"), {})
            lines.extend(f"- {m['from']} ke {m['to']}: {m['after']} (alasan: {m['reason']})" for m in team.decisions(board))
        if not lines:
            return "(tidak ada)"
        self.path("decisions.md").write_text("# Keputusan selama pengerjaan\n\n" + "\n".join(lines) + "\n", encoding="utf-8")
        return self.path("decisions.md")

    def add_note(self, text):
        self.s["note"] = text
        self.s.setdefault("decisions", []).append({"question": "Catatan pemilik repo", "answer": text, "decision": "pemilik", "basis": "tim-ai resume --note"})

    def ask_human(self, questions, why):
        lines = [f"- {q['question']}" + (f" (opsi: {'; '.join(q['options'])})" if q["options"] else "") for q in questions]
        return f"{why} Jawab dengan: tim-ai resume {self.s['id']} --note \"jawabanmu\"\n" + "\n".join(lines)

    def resolve(self, role, tag, asked_file, questions, writer, component, repo):
        self.ev("handoff", frm=writer, to=role, file=asked_file, note=f"{len(questions)} pertanyaan")
        call_tag = f"{tag}-{component}" if component else tag
        data, agent = self.call_role(role, call_tag, {"feature": self.s["feature"], "repo": repo, "plan": self.path("plan.json"),
                                                 "asked": self.path(asked_file), "context": self.path("context.md")})
        report = self.repo_artifact(f"resolve-r{tag}.json", component)
        events.write_json(report, data)
        say(f"Penengah {role} ({agent}): {data['summary']}")
        by_q = {a["question"]: a for a in data["answers"]}
        answers = [by_q.get(q["question"]) or (data["answers"][i] if i < len(data["answers"]) else None) for i, q in enumerate(questions)]
        stuck = [q for q, a in zip(questions, answers) if a is None or a["decision"] == "escalate"]
        if stuck:
            basis = "; ".join(a["basis"] for a in answers if a and a["decision"] == "escalate")
            raise Stop("waiting_decision", self.ask_human(stuck, f"Penengah tidak mau memutuskan ({basis or 'tidak ada jawaban'})."))
        decisions = self.s.setdefault("decisions", [])
        lines = []
        for q, a in zip(questions, answers):
            decisions.append({"question": q["question"], "answer": a["answer"], "decision": a["decision"], "basis": a["basis"]})
            lines.append(f"- Pertanyaan: {q['question']}\n  Jawaban ({a['decision']}): {a['answer']} (dasar: {a['basis']})")
        self.ev("handoff", frm=f"{role} ({agent})", to=writer, file=report.name, note=f"{len(lines)} jawaban")
        return "\nJawaban untuk pertanyaanmu sebelumnya, dari penengah. Lanjutkan pekerjaan (sebagian sudah ada di working tree, cek git status dan git diff):\n" + "\n".join(lines) + "\n"

    def stage_verify(self):
        qa = self.roles_of("qa")
        if self.s.get("team_pm") and qa and self.path("qa.json").exists():
            self.ev("team_message", frm=qa[0], to="@verify", action="validate", file="qa.json")
        self.run_verify()
        self.next_stage()

    def contract_note(self):
        path = self.path("contract.json")
        return f"Baca {path}. Untuk komponenmu, cocokkan method dan path pada source. Tulis manifest setiap binding di path manifest yang disepakati. Gunakan format {{\"endpoints\": [{{\"method\", \"path\", \"request\", \"response\"}}]}} dengan empat properti per endpoint dan tipe sesuai kontrak. Manifest harus berasal dari implementasi. Tambahkan tes yang menjalankan kode untuk membuktikan kontrak." if path.exists() else "(fitur ini tidak punya kontrak API)"

    def stage_qa(self):
        roles = self.roles_of("qa")
        if roles:
            role, rnd = roles[0], self.s["round"]
            reports = {}
            for component, repo in self.work_repos().items():
                previous = self.repo_artifact("qa.json", component)
                report = self.repo_artifact(f"qa-r{rnd}.json", component)
                data = events.read_json(report)
                if not data:
                    data, agent = self.call_role(role, f"{rnd}-{component}" if component else rnd, {
                        **self.planning_vars(self.revision_note_round("implementer", rnd) + self.s.get("note", "")),
                        "plan": self.path("plan.json"), "repo": repo, "implement": self.repo_artifact("implement.json", component),
                        "verify": ", ".join(self.verify_cmds(repo)) or "(tidak ada yang dikonfigurasi)",
                        "previous": previous if previous.exists() else "(belum ada)",
                        "decisions": self.decisions_path(),
                        "contract": self.path("contract.json") if self.path("contract.json").exists() else "(tidak diperlukan)",
                        "component": f"Komponenmu: {component}. Kerjakan tes di repo ini." if component else "",
                    })
                    events.write_json(report, data)
                    self.ev("handoff", frm=f"{role} ({agent})", to="orchestrator", file=report.name, note=data["summary"])
                events.write_json(previous, data)
                reports[component] = data
            self.s.pop("note", None)
            if self.repos:
                events.write_json(self.path("qa.json"), {
                    "summary": " | ".join(f"{c}: {d['summary']}" for c, d in reports.items()),
                    "tests": [dict(t, component=c) for c, d in reports.items() for t in d["tests"]],
                    "components": reports,
                })
        self.next_stage()

    def run_verify(self, label=None):
        rnd = self.s["round"]
        lines, db_lines, results = [], [], {}
        env = runner.clean_env(self.cfg)
        n = self.begin("Verifikasi setelah perbaikan audit" if label == "audit" else "Verifikasi implementasi awal" if rnd == 0 else f"Verifikasi setelah perbaikan dari review ronde {rnd}",
                   role="orkestrator", round=rnd, back=rnd > 0 and label != "audit")
        self.s["database_failed"] = 0
        for component, repo in self.work_repos().items():
            repo_lines, repo_db, failed = [], [], 0
            commands = self.verify_cmds(repo)
            database = list(dict.fromkeys(audit.stack_commands(self.cfg["vault"], repo, "database")))
            for group, report in ((commands, repo_lines), (database, repo_db)):
                for command in group:
                    name = f"{component}: {command}" if component else command
                    self.ev("verify_start", n=n, cmd=name, repo=str(repo))
                    result = audit.run_cmd(command, repo, env, self.cfg["verify_timeout"])
                    code = result["code"]
                    failed += code != 0
                    if report is repo_db:
                        self.s["database_failed"] += code != 0
                    report.append(f"### {name}\nexit {code}\n{result['out'][-3000:]}\n")
                    self.ev("verify_end", n=n, cmd=name, code=code, repo=str(repo))
            results[str(repo)] = {"failed": failed, "commands": commands + database}
            repo_lines += repo_db
            if not repo_lines:
                repo_lines.append(f"Tidak ada perintah verifikasi yang dikonfigurasi untuk {repo}.\n")
            if component:
                self.repo_artifact("verify.log", component).write_text("\n".join(repo_lines), encoding="utf-8")
                lines.append(f"## {component} ({repo})\n")
            lines += repo_lines
            db_lines += repo_db
        if db_lines:
            self.path("database.log").write_text("\n".join(db_lines), encoding="utf-8")
        api = events.read_json(self.path("contract.json"))
        if api:
            components = {b["component"] for ep in api["endpoints"] for b in ep["bindings"]}
            reports = contract.check(api["endpoints"], self.repos or dict.fromkeys(components, self.repo))
            events.write_json(self.path("contract-check.json"), reports)
            self.s["contract_failed"] = sum(r["status"] == "fail" for r in reports)
            lines += [f"### Kontrak API {r['binding']}\n{r['status']}: {r['detail']}\n" for r in reports]
        else:
            self.s["contract_failed"] = 0
        self.path("verify.log").write_text("\n".join(lines), encoding="utf-8")
        self.path(f"verify-{label or f'r{rnd}'}.log").write_text("\n".join(lines), encoding="utf-8")
        self.s["verify_repos_result"] = results
        failed = self.s["verify_failed"] = sum(r["failed"] for r in results.values()) + self.s["contract_failed"]
        ran = api or any(r["commands"] for r in results.values())
        say(f"Verifikasi{f' ({label})' if label else ''}: {'tidak ada perintah' if not ran else ('lulus' if not failed else f'{failed} cek gagal')}")

    def record_diffs(self):
        diffs, combined = {}, []
        for component, repo in self.work_repos().items():
            diff = diffs[component] = gitutil.diff_all(repo)
            if component:
                self.repo_artifact("diff.patch", component).write_text(diff, encoding="utf-8")
                combined.append(f"=== {component}: {repo} ===\n{diff}")
        text = "\n".join(combined) if self.repos else diffs[""]
        self.path("diff.patch").write_text(text, encoding="utf-8")
        return diffs

    def repo_plan(self, component):
        plan = events.read_json(self.path("plan.json"))
        if not component or not plan:
            return plan
        prefix = f"{component}/"
        return {**plan, "affected_files": [p.removeprefix(prefix) for p in plan["affected_files"] if p.startswith(prefix)]}

    def stage_review(self):
        rnd = self.s["round"]
        diffs = self.record_diffs()
        lead = (self.roles_of("tech_lead") or ["reviewer"])[0]
        self.ev("handoff", frm="orchestrator", to=lead, file="diff.patch", note=f"{sum(len(d.splitlines()) for d in diffs.values())} baris diff")
        if self.s.get("team_pm") and self.path("verify.log").exists():
            self.ev("team_message", frm="@verify", to=lead, action="validate", file="verify.log")
        plan = self.path("plan.json") if self.path("plan.json").exists() else "(tidak ada, tinjau perubahan apa adanya)"
        impl = self.path("implement.json") if self.path("implement.json").exists() else "(tidak ada)"
        extra_files = [f"{component}/{p}" if component else p for component, diff in diffs.items()
                       for p in audit.outside_plan(self.repo_plan(component), diff)]
        base = {
            "outside_plan": ", ".join(extra_files) or "(tidak ada)",
            "feature": self.s["feature"], "repo": self.repo, "plan": plan, "implement": impl, "diff": self.path("diff.patch"),
            "verify_log": self.path("verify.log"), "context": self.path("context.md"), "revision": self.revision_note("reviewer"), "decisions": self.decisions_path(),
            "repo_scope": f"Repo komponen:\n{self.repo_list()}\nSebut berkas temuan sebagai komponen/path, misalnya mobile/lib/api.dart." if self.repos else "",
        }
        extras = self.roles_of("reviewer")
        note = "Nilai perubahan hanya dari sudut ini. Masalah di luar fokus sudah ditangani reviewer utama.\n"
        qa_report = self.path("qa.json")
        qa = events.read_json(qa_report)
        qa_roles = self.roles_of("qa")[:1] if qa else []
        writer_roles = list(self.writers()) if self.s["mode"] == "run" else []
        targets = [*writer_roles, *self.planning_roles(), *qa_roles]
        designers = self.roles_of("designer")
        design_review = self.path(f"design-review-r{rnd}.json")
        design = events.read_json(design_review)
        if self.path("desain.json").exists() and designers and not design:
            designer = designers[0]
            focus = f"Review alur layar, responsivitas, aksesibilitas, serta keadaan kosong, memuat dan gagal sesuai {self.path('desain.json')}.\n"
            result, agent = self.call_role(designer, f"{rnd}design", {**base, "focus": focus}, prompt_kind="reviewer", schema_name="review")
            design = {"role": designer, "agent": agent, "result": result}
            events.write_json(design_review, design)
            events.write_json(self.path("design-review.json"), result)
            if self.s.get("team_pm"):
                self.ev("team_message", frm=designer, to=lead, action="validate", file=design_review.name)
        base.update(targets=", ".join(targets), design_review=design_review if design else "(tidak diperlukan)",
                    qa=qa_report if qa else "(tidak dijalankan)")
        results = self.call_many([(lead, rnd, {**base, "focus": ""})] + [(r, rnd, {**base, "focus": self.focus_note(r) + note}) for r in extras])
        if design:
            results.append((design["role"], design["result"], design["agent"]))
        _, data, agent = results[0]
        impl_agents = [u["agent"] for u in self.s["used"] if u["role"] in writer_roles]
        self.s["reviewer_same_as_implementer"] = agent in impl_agents
        data = {**data, "findings": [dict(f) for f in data["findings"]]}
        for role, extra, ag in results:
            report = design_review.name if design and role == design["role"] else self.output_file(role, rnd, ag)
            self.ev("handoff", frm=f"{role} ({ag})", to="orchestrator", file=report, note=f"{extra['verdict']}: {extra['summary']}")
            say(f"Review {role} ({ag}): {extra['verdict']}, {len(extra['findings'])} temuan. {extra['summary']}")
            if role == lead:
                continue
            for f in extra["findings"]:
                add_finding(data["findings"], {**f, "reason": f"[{role}] {f['reason']}"})
            data["verdict"] = max(data["verdict"], extra["verdict"], key=VERDICTS.index)
            data["summary"] += f" | {role}: {extra['summary']}"
        if self.repos:
            marked = 0
            for finding in data["findings"]:
                component, _, file = finding["file"].partition("/")
                if component not in diffs:
                    if finding["severity"] != "minor":
                        finding["reason"] = "[repo temuan tidak dikenali] " + finding["reason"]
                        marked += 1
                    continue
                evidence = {**finding, "file": file}
                marked += check_quotes(self.repos[component], [evidence], diffs[component])
                finding["reason"] = evidence["reason"]
        else:
            marked = check_quotes(self.repo, data["findings"], diffs[""])
        if marked:
            self.ev("info", message=f"{marked} temuan blocker atau major tanpa kutipan yang cocok dengan kode (ditandai, severity tidak diubah)")
            say(f"Catatan: {marked} temuan blocker atau major tanpa kutipan yang cocok dengan kode; ditandai di review.json.")
        default = writer_roles[0] if len(writer_roles) == 1 else ""
        target = data.get("revision_target") or (design["role"] if design and design["result"]["verdict"] == "revise" else default)
        if data["verdict"] == "revise" and self.s["mode"] == "run" and target not in targets:
            data.update(verdict="blocked", summary=f"{data['summary']} | Tujuan revisi tidak aktif: {target}")
        qa_failed = qa and any(t["status"] == "fail" for t in qa["tests"])
        if data["verdict"] == "approve" and (qa_failed or self.s.get("contract_failed") or self.s.get("database_failed")):
            data.update(verdict="blocked", summary=f"{data['summary']} | Cek QA, kontrak, atau database masih gagal. Baca laporan terkait.")
        data["revision_target"] = target if data["verdict"] == "revise" else ""
        events.write_json(self.path(f"review-r{rnd}.json"), data)
        events.write_json(self.path("review.json"), data)
        verdict = data["verdict"]
        if verdict == "approve" or self.s["mode"] == "review":
            self.s["outcome"] = "done" if verdict == "approve" else {"revise": "needs_attention", "blocked": "blocked"}[verdict]
            return self.next_stage()
        if verdict == "blocked":
            self.s["outcome"] = "blocked"
            return self.next_stage()
        if rnd >= self.cfg["max_rounds"]:
            self.s["outcome"] = "needs_attention"
            return self.next_stage()
        self.s["round"] = rnd + 1
        self.s["revision_target"] = target
        self.ev("handoff", frm=lead, to=target, file="review.json", note="revisi")
        self.set_stage("qa" if target in qa_roles else "implement")

    def audit_checks(self, cmds, component, repo):
        base = events.read_json(self.repo_artifact("audit-baseline.json", component), {})
        env = runner.clean_env(self.cfg)
        diff = gitutil.diff_all(repo)
        verify = self.s.get("verify_repos_result", {}).get(str(repo), {"failed": self.s.get("verify_failed", 0), "commands": self.verify_cmds(repo)})
        checks = audit.universal(repo, diff, self.repo_plan(component), verify["failed"], verify["commands"])
        reasons = audit.sensitive(diff)
        checks.append({"id": "sensitive", "title": "Perubahan tidak menyentuh area keamanan", "kind": "universal", "status": "warn" if reasons else "pass",
                       "evidence": ("; ".join(reasons[:6]) + (f" (+{len(reasons) - 6} lagi)" if len(reasons) > 6 else "")) if reasons else "tidak ada berkas atau pola kode sensitif di perubahan"})
        return checks + [audit.command_check(c, repo, env, self.cfg["audit_timeout"], base) for c in cmds], reasons

    def skill_text(self, name):
        path = config.skill_path(self.cfg, name)
        if path.is_file():
            return path.read_text(encoding="utf-8")[:30000]
        return f"(skill {name} tidak ditemukan di {path}; pakai daftar periksa di atas)"

    def stage_audit(self):
        if self.s.get("outcome") != "done":
            return self.next_stage()
        if self.s.get("team_pm"):
            lead = (self.roles_of("tech_lead") or ["reviewer"])[0]
            self.ev("team_message", frm=lead, to="@audit", action="validate", file="review.json")
        results = self.s.setdefault("audit_outcomes", {})
        for component, repo in self.work_repos().items():
            if component not in results:
                results[component] = self.audit_repo(component, repo)
                self.save()
        if self.repos:
            reports = {c: events.read_json(self.repo_artifact("audit.json", c)) for c in results}
            merged = {"verdict": max((d["verdict"] for d in reports.values()), key=VERDICTS.index),
                      "summary": " | ".join(f"{c}: {d['summary']}" for c, d in reports.items()), "components": reports}
            for key in ("audits", "findings", "checks", "criteria", "checks_after"):
                merged[key] = [dict(entry, component=c) for c, d in reports.items() for entry in d.get(key, [])]
            merged["security"] = {
                "ran": any(d["security"]["ran"] for d in reports.values()),
                "reasons": [f"{c}: {r}" for c, d in reports.items() for r in d["security"]["reasons"]],
                "results": [dict(r, role=f"{c}/{r['role']}") for c, d in reports.items() for r in d["security"]["results"]],
            }
            self.write_audit(merged)
        self.s["outcome"] = max(results.values(), key=("done", "needs_attention", "blocked").index)
        if self.s["outcome"] == "done" and self.s.get("contract_failed"):
            self.s["outcome"] = "needs_attention"
        self.next_stage()

    def audit_repo(self, component, repo):
        cmds = self.audit_cmds(repo)
        tag = f"0-{component}" if component else 0
        title = f"Audit otomatis: {component}" if component else "Audit otomatis (cek universal dan cek stack)"
        report = self.repo_artifact("audit-report.md", component)
        self.begin(title, role="orkestrator", round=self.s["round"], back=False)
        self.ev("handoff", frm="orchestrator", to="audit", file=report.name, note=f"cek otomatis: universal + {len(cmds)} cek stack")
        checks, reasons = self.audit_checks(cmds, component, repo)
        c = audit.counts(checks)
        say(f"Audit otomatis: {c['pass']} lulus, {c['fail']} gagal, {c['warn']} perlu dilihat, {c['lama']} masalah lama, {c['skip']} dilewati")
        out = {"verdict": "revise" if c["fail"] else "approve", "summary": f"{c['fail']} cek gagal, {c['warn']} perlu dilihat." if (c["fail"] or c["warn"]) else "Semua cek otomatis lulus.",
               "findings": audit.to_findings(checks), "audits": [], "checks": checks, "criteria": [], "security": {"ran": False, "reasons": reasons, "results": []}}
        self.write_audit(out, component)
        auditors, guards = self.roles_of("auditor"), self.roles_of("security")
        smode = config.security_mode(self.cfg, repo)
        run_security = bool(guards) and (smode == "always" or (smode == "auto" and bool(reasons)))
        run_auditor = bool(auditors) and (self.cfg["audit_llm"] == "always" or (self.cfg["audit_llm"] == "auto" and bool(c["fail"])))
        if run_auditor or run_security:
            diff_now = gitutil.diff_all(repo)
            diff_file = self.repo_artifact("diff.patch", component)
            diff_file.write_text(diff_now, encoding="utf-8")
            rules_file = Path(self.cfg["vault"]) / "_Umum" / "Aturan Umum.md"
            rules = rules_file.read_text(encoding="utf-8")[:6000] if rules_file.is_file() else "(tidak ada)"
            base = {"feature": self.s["feature"], "repo": repo, "plan": self.path("plan.json"), "implement": self.repo_artifact("implement.json", component), "diff": diff_file,
                    "report": report, "context": self.path("context.md"), "decisions": self.decisions_path()}
            calls = [(r, tag, {**base, "rules": rules, "focus": self.focus_note(r)}) for r in auditors if run_auditor]
            calls += [(r, tag, {**base, "reasons": "; ".join(reasons) or "dijalankan paksa, tidak ada alasan terdeteksi", "skill": self.skill_text("security") if self.s.get("full_security") else "(mode hemat: panduan lengkap tidak dimuat, pakai daftar periksa di atas. Untuk pemeriksaan lengkap jalankan sendiri: tim-ai audit --ai --lengkap)", "focus": self.focus_note(r)}) for r in guards if run_security]
            for role, d, ag in self.call_many(calls):
                self.ev("handoff", frm=f"{role} ({ag})", to="orchestrator", file=self.output_file(role, tag, ag), note=f"{d['verdict']}: {d['summary']}")
                if config.kind(self.cfg, role) == "security":
                    say(f"Keamanan {role} ({ag}): {d['verdict']}, {len(d['findings'])} temuan. {d['summary']}")
                    out["security"]["ran"] = True
                    out["security"]["results"].append({"role": role, "agent": ag, "verdict": d["verdict"], "summary": d["summary"]})
                    check_quotes(repo, d["findings"], diff_now)
                    out["findings"] += [{**f, "reason": f"[keamanan] {f['reason']}"} for f in d["findings"]]
                    out["verdict"] = max(out["verdict"], "blocked" if any(f["severity"] == "blocker" for f in d["findings"]) else d["verdict"], key=VERDICTS.index)
                else:
                    say(f"Audit {role} ({ag}): {d['verdict']}, {len(d['criteria'])} kriteria, {len(d['findings'])} temuan. {d['summary']}")
                    out["audits"].append({"role": role, "agent": ag, "verdict": d["verdict"], "summary": d["summary"]})
                    out["findings"] += [{**f, "reason": f"[{role}] {f['reason']}"} for f in d["findings"]]
                    out["criteria"] += d["criteria"]
                    out["verdict"] = max(out["verdict"], d["verdict"], key=VERDICTS.index)
                out["summary"] = d["summary"] if out["summary"].startswith(("Semua", "0 cek")) else out["summary"] + " | " + d["summary"]
            self.write_audit(out, component)
        if out["verdict"] == "approve":
            return "done"
        fixers = self.roles_of("fixer")
        if out["verdict"] == "blocked" or not fixers or self.s["mode"] == "audit":
            return "blocked" if out["verdict"] == "blocked" else "needs_attention"
        audit_file = self.repo_artifact("audit.json", component)
        self.ev("handoff", frm="audit", to=fixers[0], file=audit_file.name, note="temuan audit diperbaiki oleh peran perbaikan")
        data, agent = self.call_role(fixers[0], tag, {"feature": self.s["feature"], "repo": repo, "plan": self.path("plan.json"), "audit": audit_file,
                                                    "context": self.path("context.md"), "verify": ", ".join(self.verify_cmds(repo) + cmds) or "(tidak ada yang dikonfigurasi)",
                                                    "decisions": self.decisions_path()})
        events.write_json(self.repo_artifact("audit-fix.json", component), data)
        self.s["audit_fix"] = {"agent": agent, "role": fixers[0], "summary": data["summary"], "unfinished": data["unfinished"]}
        say(f"Perbaikan audit ({agent}): {data['summary']}")
        self.run_verify("audit")
        self.record_diffs()
        out["checks_after"], _ = self.audit_checks(cmds, component, repo)
        after = audit.counts(out["checks_after"])
        say(f"Audit setelah perbaikan: {after['pass']} lulus, {after['fail']} gagal, {after['warn']} perlu dilihat")
        self.write_audit(out, component)
        return "done" if not after["fail"] and not data["unfinished"] else "needs_attention"

    def write_audit(self, out, component=""):
        events.write_json(self.repo_artifact("audit.json", component), out)
        md = audit.to_md("Laporan audit", out["checks"], out["criteria"], out["summary"])
        sec = out.get("security") or {}
        md += "\n## Pemeriksaan keamanan oleh AI\n\n"
        if sec.get("ran"):
            md += "\n".join(f"- {r['role']} ({r['agent']}): {r['verdict']}. {r['summary']}" for r in sec["results"]) + "\n"
            md += "".join(f"- [{f['severity']}] {f['file']}:{f['line']}: {f['reason']}\n" for f in out["findings"] if f["reason"].startswith("[keamanan]")) or "- tidak ada temuan\n"
        else:
            md += "Tidak dijalankan" + (": " + "; ".join(sec.get("reasons", [])[:4]) if sec.get("reasons") else ": perubahan tidak menyentuh area keamanan") + ".\n"
        if out.get("checks_after"):
            md += "\n" + audit.to_md("Setelah perbaikan audit", out["checks_after"])
        self.repo_artifact("audit-report.md", component).write_text(md, encoding="utf-8")

    def summary(self):
        s, p = self.s, events.read_json(self.path("plan.json"))
        used = lambda role: ", ".join(dict.fromkeys(u["agent"] for u in s["used"] if u["role"] == role)) or "-"
        rev = events.read_json(self.path("review.json"))
        bullets = [f"Run {s['id']} ({s['mode']}): status {s.get('outcome') or 'done'}, {s['round']} ronde revisi"]
        if p:
            planning_roles = self.roles_of("product")[:1] or ["planner"]
            bullets.append(f"Rencana ({used(planning_roles[0])}): {p['summary']}")
        crit = events.read_json(self.path("critique.json"))
        if crit:
            bullets.append(f"Kritik rencana: {s.get('plan_round', 0)} kali direvisi; " + "; ".join(f"{c['role']} ({c['agent']}) {c['verdict']}, {len(c['points'])} poin" for c in crit["critiques"]))
        impl = events.read_json(self.path("implement.json"))
        if impl:
            roles = (u["role"] for u in s["used"] if u["role"] == "implementer" or config.kind(self.cfg, u["role"]) in config.COMPONENTS)
            bullets.append(f"Implementasi ({', '.join(dict.fromkeys(used(role) for role in roles)) or '-'}): {impl['summary']}")
            if impl["unfinished"]:
                bullets.append("Belum selesai: " + "; ".join(impl["unfinished"]))
        if self.path("verify.log").exists():
            ran = any(r["commands"] for r in s.get("verify_repos_result", {}).values()) or self.path("contract-check.json").exists()
            bullets.append(f"Verifikasi: {'tidak ada perintah' if not (ran or self.verify_cmds()) else ('lulus' if not s.get('verify_failed') else str(s['verify_failed']) + ' gagal')}")
        qa = events.read_json(self.path("qa.json"))
        if qa:
            failed = sum(t["status"] == "fail" for t in qa["tests"])
            bullets.append(f"QA: {failed} dari {len(qa['tests'])} hasil tes gagal. {qa['summary']}")
        for d in s.get("decisions", []):
            bullets.append(f"Keputusan ({d['decision']}): {d['question']} -> {d['answer']} (dasar: {d['basis']})")
        if s.get("team_pm"):
            for m in team.decisions(events.read_json(self.path("team.json"), {})):
                bullets.append(f"Keputusan {m['from']} untuk {m['to']}: {m['after']} (alasan: {m['reason']})")
        spent = [f"{a} {u['calls']}x" + (f", {u['in'] // 1000}k masuk/{u['out'] // 1000}k keluar" if u["in"] or u["out"] else ", token tidak dilaporkan") for a, u in s.get("usage", {}).items()]
        if spent:
            bullets.append("Pemakaian: " + "; ".join(spent))
        if rev:
            lead = (self.roles_of("tech_lead") or ["reviewer"])[0]
            bullets.append(f"Review ({used(lead)}): {rev['verdict']}, {len(rev['findings'])} temuan. {rev['summary']}")
            if s.get("reviewer_same_as_implementer"):
                bullets.append("Catatan: reviewer memakai agen yang sama dengan implementer")
        aud = events.read_json(self.path("audit.json"))
        if aud:
            c = audit.counts(aud["checks"])
            bullets.append(f"Audit otomatis: {c['pass']} lulus, {c['fail']} gagal, {c['warn']} perlu dilihat, {c['lama']} masalah lama, {c['skip']} dilewati")
            sec = aud.get("security") or {}
            if sec.get("ran"):
                bullets.append("Keamanan AI (" + ", ".join(f"{r['role']} {r['agent']}" for r in sec["results"]) + f"): {', '.join(r['verdict'] for r in sec['results'])}, {sum(1 for f in aud['findings'] if f['reason'].startswith('[keamanan]'))} temuan")
            elif sec.get("reasons"):
                bullets.append("Keamanan AI tidak dijalankan walau area sensitif tersentuh (tidak ada peran keamanan atau security_ai = never)")
            if aud["audits"]:
                bullets.append("Audit LLM (" + ", ".join(f"{a['role']} {a['agent']}" for a in aud["audits"]) + f"): {aud['verdict']}, {len(aud['findings'])} temuan. {aud['summary']}")
            if s.get("audit_fix"):
                f = s["audit_fix"]
                bullets.append(f"Perbaikan audit ({f['agent']}): {f['summary']}" + (f" Belum: {'; '.join(f['unfinished'])}" if f["unfinished"] else ""))
        return bullets

    def pm_journal(self, phase, bullets):
        if phase in self.s.get("pm_journal", {}):
            return
        root = Path(self.cfg["vault"]).resolve()
        try:
            main = vault.find_project(root, self.repo)
            if main is None:
                self.ev("info", message=f"Catatan {phase} PM disimpan di berkas run. Repo belum terdaftar di Second Brain.")
                return
            log_path = vault.log_path(main)
            if main.resolve() != main or log_path.resolve() != log_path:
                raise OSError("catatan proyek atau log mengarah ke lokasi lain")
            lines = [vault.journal_line(b) for b in bullets if b.strip()]
            output = vault.write_log(main, f"tim-ai {self.s['id']} {phase} (PM)", lines, unique=True)
        except (OSError, RuntimeError) as e:
            raise Stop("waiting_decision", f"Catatan {phase} PM belum tersimpan di Second Brain: {e}. Lanjutkan run setelah jalur log bisa ditulis.") from e
        self.s.setdefault("pm_journal", {})[phase] = str(output)
        self.save()
        self.ev("info", message=f"Catatan {phase} PM ditulis ke {output.name}.")

    def stage_summary(self):
        bullets = self.summary()
        report = None
        if self.pm_extras or self.path("team.json").exists():
            report = team.write_report(self, bullets)
            bullets.append("Laporan PM dan alasan perubahan: pm-report.md")
        self.path("summary.md").write_text("# Ringkasan run\n\n" + "\n".join(f"- {b}" for b in bullets) + "\n", encoding="utf-8")
        for b in bullets:
            say(b)
        if self.pm_extras:
            board = events.read_json(self.path("team.json"), {})
            changes = [
                f"Perubahan dari {m['before']} menjadi {m['after']}. Alasan: {m['reason']}" if m["before"]
                else f"Keputusan: {m['after']}. Alasan: {m['reason']}"
                for m in team.decisions(board) if m["after"] and m["after"] != m["before"]
            ]
            self.pm_journal("selesai", [
                f"Status run: {self.s.get('outcome') or 'done'}. {report['summary']}",
                *report["results"][:8], *changes[:8],
                *(f"Masih perlu dicek: {item}" for item in report["remaining"][:8]),
            ])
        elif self.s["mode"] == "run":
            main = vault.find_project(self.cfg["vault"], self.repo)
            if main:
                logf = vault.write_log(main, f"tim-ai: {self.s['feature']}", bullets)
                self.ev("info", message=f"ringkasan ditulis ke {logf.name}")
            else:
                say("Repo belum terdaftar di Second Brain, ringkasan tidak ditulis ke log (jalankan /brain-init).")
        self.s["status"] = self.s.get("outcome") or "done"
        self.set_stage("done")


def new_run(cfg, repo, feature, mode, auto=None, verify=None):
    repo = Path(repo).resolve()
    repos = {name: Path(p).resolve() for name, p in (cfg.get("repos", {}).get(str(repo), {}) if mode != "audit" else {}).items()}
    if repos and mode in ("run", "plan") and not any(config.kind(cfg, r) == "product" for r in cfg["roles"]):
        raise Stop("refused", "Run multi-repo perlu peran Product Manager.")
    if len(set(repos.values())) != len(repos):
        raise Stop("refused", "Setiap komponen harus memakai root git yang berbeda.")
    roots = sorted({repo, *repos.values()})
    for root in roots:
        if gitutil.toplevel(root) != root or any(p in root.parents for p in roots):
            raise Stop("refused", f"Repo komponen harus root git terpisah: {root}")
        if mode == "run" and not gitutil.is_clean(root):
            raise Stop("refused", f"Working tree tidak bersih: {root}. Commit atau stash dulu, lalu ulangi.")
    for root in roots:
        gitutil.ensure_excluded(root)
        (root / ".tim-ai").mkdir(exist_ok=True)
    run_id = f"{time.strftime('%Y%m%d-%H%M%S')}-{slug(feature)}-{uuid.uuid4().hex[:8]}"
    context, _ = vault.build_context(cfg["vault"], repo, feature)
    roles = {r: {"chain": config.chain(cfg, r), "settings": {k: cfg["roles"][r][k] for k in ("models", "efforts", "timeout")}} for r in config.role_names(cfg)}
    for r in roles:
        if r not in config.ROLES:
            roles[r].update(focus=cfg["roles"][r].get("focus", ""), kind=config.kind(cfg, r), label=cfg["roles"][r].get("label", ""))
    def commands(root):
        if verify and root == repo:
            return list(verify)
        return config.verify_commands(cfg, root) or [c for c in audit.stack_commands(cfg["vault"], root, "verify") if repos or not audit.missing(c, root)]
    state = {
        "id": run_id, "repo": str(repo), "feature": feature, "mode": mode, "auto": auto, "stage": STAGES[mode][0], "round": 0,
        "status": "running", "error": None, "roles": roles, "used": [], "dead": [], "current": None, "outcome": None,
        "verify": commands(repo), "started": events.now(),
    }
    pm = next((name for name, info in roles.items() if info.get("kind") == "product"), "")
    if mode == "run" and cfg.get("pm_coordination") and pm:
        state["team_pm"] = pm
        state["auto"] = auto is not False
        if cfg.get("pm_skills_and_journal"):
            state["pm_skills_and_journal"] = True
    if repos:
        state["repos"] = {c: str(p) for c, p in repos.items()}
        state["verify_repos"] = {str(p): commands(p) for p in roots}
    if mode == "audit":
        state["outcome"] = "done"
    run = Run(cfg, state)
    run.dir.mkdir(parents=True)
    if run.pm_extras:
        run.skill_catalog = skills.inventory(cfg, dict.fromkeys((repo, *repos.values())))
        events.write_json(run.path("skill-catalog.json"), run.skill_catalog)
    for component, root in repos.items():
        if root != repo:
            extra, _ = vault.build_context(cfg["vault"], root, feature)
            context += f"\n## Repo {component}\n\n{extra}"
    (run.dir / "context.md").write_text(context, encoding="utf-8")
    events.register(run_id, repo, run.dir)
    run.save()
    run.ev("start", feature=feature, mode=mode, roles={r: roles[r]["chain"] for r in roles})
    return run


def load_run(cfg, run_id, cwd):
    for r in [{"run_dir": str(Path(cwd) / ".tim-ai" / "runs" / run_id)}, *[x for x in events.registered() if x["id"] == run_id]]:
        state = events.read_json(Path(r["run_dir"]) / "state.json")
        if state:
            return Run(cfg, state)
    raise Stop("refused", f"run '{run_id}' tidak ditemukan")


def busy(repo):
    path = Path(repo) / ".tim-ai" / "lock"
    if not path.exists():
        return False
    with open(path, "a") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
    return False


def cancel(run, why="Dibatalkan dari dashboard."):
    if any(busy(repo) for repo in run.roots()):
        raise Stop("refused", "Run masih berjalan, tidak bisa dibatalkan sekarang.")
    if run.s["stage"] == "done":
        raise Stop("refused", "Run sudah selesai.")
    run.s.update(status="cancelled", error=why, stage="done")
    run.save()
    run.ev("stop", status="cancelled", message=why)


@contextmanager
def repo_locks(run):
    with ExitStack() as files:
        for repo in run.roots():
            lock = files.enter_context(open(repo / ".tim-ai" / "lock", "a"))
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise Stop("refused", f"Ada run lain yang sedang menulis di repo ini: {repo}")
        yield


def execute(run):
    try:
        with repo_locks(run):
            return execute_locked(run)
    except Stop as e:
        say(e.message)
        return EXIT[e.status]


def execute_locked(run):
    s = run.s
    s["status"] = "running"
    s["error"] = None
    run.save()
    try:
        if not s.get("execution_started"):
            if s["mode"] == "run" and not s["used"] and s["stage"] in ("product", "plan"):
                dirty = next((p for p in run.roots() if not gitutil.is_clean(p)), None)
                if dirty is not None:
                    raise Stop("refused", f"Working tree tidak bersih: {dirty}")
            s["execution_started"] = True
            run.save()
        while s["stage"] != "done":
            getattr(run, f"stage_{s['stage']}")()
    except Stop as e:
        s["status"], s["error"] = e.status, e.message
        run.save()
        run.ev("stop", status=e.status, message=e.message)
        say(e.message)
        return EXIT[e.status]
    run.save()
    run.ev("done", status=s["status"])
    return EXIT.get(s["status"], 0)
