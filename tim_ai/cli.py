import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

from . import audit, config, events, flow, gitutil, migrations, runner


def apply_overrides(run, pairs, models=None):
    try:
        _apply_overrides(run, pairs, models)
    except ValueError as e:
        raise flow.Stop("refused", str(e))


def _apply_overrides(run, pairs, models=None):
    for pair in pairs or []:
        role, _, agent = pair.partition("=")
        if role not in run.s["roles"] or not agent:
            raise flow.Stop("refused", f"format --agent salah: {pair} (contoh: implementer=codex)")
        r = run.cfg["roles"][role]
        r["agent"] = agent
        r["fallback"] = [a for a in run.s["roles"][role]["chain"] if a != agent]
        config.validate(run.cfg)
        run.s["roles"][role]["chain"] = [agent, *r["fallback"]]
        run.s["dead"] = [d for d in run.s["dead"] if config.split(d)[0] != config.split(agent)[0]]
    for pair in models or []:
        role, _, model = pair.partition("=")
        if role not in run.s["roles"] or not model:
            raise flow.Stop("refused", f"format --model salah: {pair} (contoh: implementer=opus)")
        chain = run.s["roles"][role]["chain"]
        first, explicit = config.split(chain[0])
        if explicit:
            chain[0] = run.cfg["roles"][role]["agent"] = f"{first}:{model}"
        else:
            run.set_model(role, first, model)
    run.save()


def cmd_start(args, mode):
    cfg = config.load()
    repo = gitutil.toplevel(Path(args.repo).resolve())
    if repo is None:
        raise flow.Stop("refused", "Bukan repo git.")
    feature = args.feature or ("tinjau perubahan yang belum di-commit" if mode == "review" else "")
    if not feature:
        raise flow.Stop("refused", "Deskripsi fitur kosong.")
    run = flow.new_run(cfg, repo, feature, mode, auto=args.auto, verify=args.verify)
    apply_overrides(run, args.agent, args.model)
    flow.say(f"Run {run.s['id']} ({mode}) di {repo}\nDashboard: tim-ai ui")
    return flow.execute(run)


def cmd_resume(args):
    cfg = config.load()
    run = flow.load_run(cfg, args.id, args.repo)
    run.s["dead"] = []
    apply_overrides(run, args.agent, args.model)
    if args.note:
        run.add_note(args.note)
        run.save()
    if run.s["stage"] == "approve":
        run.s["approved"] = True
    if run.s["stage"] == "done":
        flow.say(f"Run sudah selesai (status {run.s['status']}).")
        return 0
    return flow.execute(run)


def cmd_status(args):
    cfg = config.load()
    if args.id:
        run = flow.load_run(cfg, args.id, args.repo)
        s = run.s
        flow.say(f"{s['id']}\n  fitur   : {s['feature']}\n  status  : {s['status']} (tahap {s['stage']}, ronde {s['round']})\n  repo    : {s['repo']}")
        if s.get("error"):
            flow.say(f"  catatan : {s['error']}")
        return 0
    rows = events.registered()[:10]
    if not rows:
        flow.say("Belum ada run.")
    for r in rows:
        s = events.read_json(Path(r["run_dir"]) / "state.json", {})
        flow.say(f"{r['id']}  {s.get('status', '?'):<17} {s.get('stage', '?'):<10} {s.get('feature', '')[:50]}")
    return 0


def cmd_vault(args):
    from . import vaultcheck
    root = args.path or config.load()["vault"]
    err, warn = vaultcheck.check(root)
    for e in err:
        flow.say(f"GALAT      {e}")
    for w in warn:
        flow.say(f"PERINGATAN {w}")
    flow.say(f"Vault {root}: {len(err)} galat, {len(warn)} peringatan")
    return 1 if err else 0


def cmd_audit(args):
    cfg = config.load()
    repo = gitutil.toplevel(Path(args.repo).resolve())
    if repo is None:
        raise flow.Stop("refused", "Bukan repo git.")
    if args.ai:
        cfg["security_ai"] = "always"
        if args.lengkap:
            for name, r in cfg["roles"].items():
                if config.kind(cfg, name) == "security":
                    r["models"]["claude"], r["efforts"]["claude"] = "opus", "high"
        run = flow.new_run(cfg, repo, "audit keamanan perubahan yang belum di-commit", "audit")
        run.s["full_security"] = bool(args.lengkap)
        run.save()
        flow.say(f"Run {run.s['id']} (audit) di {repo}\nDashboard: tim-ai ui")
        return flow.execute(run)
    cmds = list(dict.fromkeys(audit.stack_commands(cfg["vault"], repo, "audit") + config.audit_commands(cfg, repo)))
    names = ", ".join(s["name"] for s in audit.stacks(cfg["vault"], repo)) or "tidak ada catatan stack yang cocok"
    flow.say(f"Audit {repo.name} (stack: {names}); {len(cmds)} cek stack, tanpa LLM")
    env = runner.clean_env(cfg)
    checks = audit.universal(repo, gitutil.diff_all(repo)) + [audit.command_check(c, repo, env, cfg["audit_timeout"]) for c in cmds]
    flow.say(audit.to_md(f"Audit {repo.name}", checks))
    for c in checks:
        if c["status"] in ("fail", "warn"):
            flow.say(f"[{audit.MARK[c['status']]}] {c['title']}\n{c['evidence']}\n")
    return 1 if audit.counts(checks)["fail"] else 0


def cmd_ui(args):
    from . import ui
    return ui.serve(args.port)


def cmd_db_check(args):
    repo = gitutil.toplevel(Path(args.repo).resolve())
    if repo is None:
        raise flow.Stop("refused", "Bukan repo git.")
    findings, count = migrations.check(repo)
    flow.say(f"Cek migrasi Laravel: {count} berkas berubah, {len(findings)} temuan.")
    for finding in findings:
        flow.say(finding)
    return int(bool(findings))


def _probe(argv, timeout=25):
    return runner.run(argv, os.getcwd(), os.environ.copy(), timeout)


def cmd_doctor(args):
    cfg = config.load()
    leaked = sorted(k for k in os.environ if k in cfg["env"].get("remove", []) or k.startswith(tuple(cfg["env"].get("remove_prefixes", []))))
    flow.say(f"Variabel env yang akan dibuang dari proses anak: {', '.join(leaked) or 'tidak ada'}")
    r = _probe(config.command(cfg, "claude") + ["auth", "status"])
    try:
        info = json.loads(r.out)
        flow.say(f"claude: login {info.get('authMethod')} ({info.get('subscriptionType')})" if info.get("loggedIn") else "claude: BELUM login")
    except json.JSONDecodeError:
        flow.say("claude: status tidak terbaca")
    r = _probe(config.command(cfg, "codex") + ["login", "status"])
    flow.say(f"codex: {(r.out or r.err).strip().splitlines()[0] if (r.out or r.err).strip() else 'status tidak terbaca'}")
    r = _probe(config.command(cfg, "agy") + ["models"], 30)
    flow.say("agy: login OK" if r.code == 0 else "agy: BELUM login. Jalankan `agy` sekali di terminal untuk masuk (sampai itu planner jatuh ke cadangan)")
    repo = gitutil.toplevel(Path(args.repo).resolve())
    if repo:
        files = {n: (repo / n).read_text(encoding="utf-8") for n in ("AGENTS.md", "CLAUDE.md", "GEMINI.md") if (repo / n).is_file() and not (repo / n).is_symlink()}
        files = {n: t for n, t in files.items() if not t.strip().startswith("@")}
        if len(set(files.values())) > 1:
            flow.say(f"Instruksi: {', '.join(files)} berbeda isi di {repo}. Jadikan AGENTS.md sumber tunggal dan CLAUDE.md cukup `@AGENTS.md`.")
        elif len(files) > 1:
            flow.say(f"Instruksi: {', '.join(files)} identik tapi terpisah di {repo}. Cukup satu sumber.")
    return 0


def parser():
    p = argparse.ArgumentParser(prog="tim-ai", description="Orkestrasi planner, implementer, reviewer.")
    sub = p.add_subparsers(dest="cmd", required=True)
    for name, helptext in (("run", "rencana, kode, verifikasi, review, perbaikan"), ("plan", "hanya rencana"), ("review", "review perubahan yang belum di-commit")):
        sp = sub.add_parser(name, help=helptext)
        sp.add_argument("feature", nargs="?" if name == "review" else None, default="")
        approval = sp.add_mutually_exclusive_group()
        approval.add_argument("--auto", action="store_true", default=None, help="lanjut otomatis setelah rencana siap")
        approval.add_argument("--approve-plan", action="store_false", dest="auto", help="tunggu persetujuan pemilik repo")
        sp.add_argument("--verify", action="append", help="perintah verifikasi (menggantikan config)")
        sp.add_argument("--agent", action="append", metavar="PERAN=AGEN")
        sp.add_argument("--model", action="append", metavar="PERAN=MODEL", help="model untuk agen utama peran itu, mis. implementer=opus")
        sp.add_argument("--repo", default=".")
    sp = sub.add_parser("resume", help="lanjutkan run yang berhenti")
    sp.add_argument("id")
    sp.add_argument("--agent", action="append", metavar="PERAN=AGEN")
    sp.add_argument("--model", action="append", metavar="PERAN=MODEL")
    sp.add_argument("--note", help="jawaban atau arahan untuk implementer saat run menunggu keputusan")
    sp.add_argument("--repo", default=".")
    sp = sub.add_parser("status", help="daftar run atau detail satu run")
    sp.add_argument("id", nargs="?")
    sp.add_argument("--repo", default=".")
    sp = sub.add_parser("audit", help="audit repo ini: cek universal dan cek stack dari catatan vault; --ai menambah pemeriksaan keamanan oleh AI")
    sp.add_argument("--repo", default=".")
    sp.add_argument("--ai", action="store_true", help="jalankan juga pemeriksaan keamanan oleh AI atas perubahan yang belum di-commit (membuat run; model hemat sesuai config)")
    sp.add_argument("--lengkap", action="store_true", help="dengan --ai: muat skill security-audit penuh dan pakai Opus high (token besar, jalankan sendiri)")
    sp = sub.add_parser("ui", help="dashboard lokal (127.0.0.1)")
    sp.add_argument("--port", type=int, default=8765)
    sp = sub.add_parser("vault", help="cek struktur vault Second Brain")
    sp.add_argument("--path")
    sp = sub.add_parser("db-check", help="cek statis migrasi Laravel yang berubah")
    sp.add_argument("--repo", default=".")
    sp = sub.add_parser("doctor", help="cek login, env, dan file instruksi")
    sp.add_argument("--repo", default=".")
    return p


def main(argv=None):
    args = parser().parse_args(argv)
    try:
        if args.cmd in ("run", "plan", "review"):
            return cmd_start(args, args.cmd)
        return {"resume": cmd_resume, "status": cmd_status, "audit": cmd_audit, "ui": cmd_ui, "vault": cmd_vault,
                "doctor": cmd_doctor, "db-check": cmd_db_check}[args.cmd](args)
    except flow.Stop as e:
        flow.say(e.message)
        return flow.EXIT[e.status]


if __name__ == "__main__":
    sys.exit(main())
