# tim-ai Rust Fase 2: proses dan agen — Rencana

Rujukan berkas Python dalam rencana ini memakai commit `413a8ec`.

> Eksekusi inline (superpowers:executing-plans). Spec: `docs/superpowers/specs/2026-12-04-tim-ai-rust-design.md`. Konvensi: catatan stack Rust bagian "Menjalankan proses".

**Goal:** `runner` (menjalankan perintah dengan env bersih, grup proses, timeout), `agents` (argumen CLI claude/codex/agy, parse keluaran, katalog model), dan perintah `doctor`, setara `tim_ai/runner.py`, `tim_ai/agents.py`, `cli.cmd_doctor`.

**Keputusan:**
- Mulai fase ini Tokio dipakai: `#[tokio::main]` di `main.rs`, `cli::main` jadi `async`. `runner::run` dan `agents::invoke` async; modul fase 1 tetap sinkron.
- Timeout: SIGTERM ke grup proses, tunggu 3 detik, lalu SIGKILL (spec). Python langsung SIGKILL.
- Parameter panggilan agen dikumpulkan di `struct Call<'a>` supaya tidak ada fungsi dengan sepuluh argumen.
- Peta skema per kind tanpa `planner` dan `resolver`.

## Interfaces

`runner`:
- `pub struct Output { pub code: i32, pub out: String, pub err: String, pub timed_out: bool, pub seconds: f64 }`, `fn text(&self) -> String` = `"{out}\n{err}"`. Proses yang dimatikan sinyal: `code = -sinyal` (sama dengan Python).
- `pub type Env = Vec<(String, String)>`; `pub fn clean_env(cfg: &Config) -> Env` (buang `env.remove` dan awalan `env.remove_prefixes`, tambah `TIM_AI_RUN=1`, `PYTHONDONTWRITEBYTECODE=1`).
- `pub async fn run(argv: &[String], cwd: &Path, env: &Env, timeout: Duration, stdin: Option<&str>) -> Output`. Perintah tidak ada → `code 127`, `err = "perintah tidak ditemukan: {argv[0]}"`.
- `pub async fn mount_sandbox() -> Vec<String>`: prefix bwrap yang sudah diuji jalan, atau kosong.
- `pub fn kind_of(text: &str) -> &'static str` ("auth" / "limit" / "error"), `pub fn classify(o: &Output) -> &'static str` ("timeout" / "missing" / kind_of / "ok"). Daftar kata `LIMIT` dan `AUTH` dari `runner.py:8-9`.

`agents`:
- `pub enum AgentError { Failure { kind: String, detail: String }, Invalid(String), Denied(String) }` (thiserror; `Failure` tampil `"{kind}: {detail}"`).
- `pub struct Call<'a> { pub agent: &'a str, pub role: &'a str, pub repo: &'a Path, pub prompt: &'a str, pub out_file: &'a Path, pub verify: &'a [String], pub model: Option<String>, pub dirs: &'a [String], pub schema_name: Option<&'a str>, pub read_only: Option<bool> }`.
- `pub fn schema_of(cfg, role) -> &'static str`; `pub fn build(cfg, call, timeout_secs: i64) -> anyhow::Result<(Vec<String>, Option<String>)>` (argumen persis `agents.py:73-112`); `pub fn parse(agent, out: &str, out_file: &Path, read_only: bool) -> Result<Value, AgentError>`; `pub fn usage_of(agent, out: &str) -> Value`; `pub async fn invoke(cfg, call, env, sandbox: &[String]) -> Result<(Value, Output, Value), AgentError>`; `pub fn model_has_effort(Option<&str>) -> bool`; `pub fn denied_command(log: &Path) -> Option<String>`; `pub fn denied_message(actions: &Value, read_only: bool, command: Option<&str>) -> String`; `pub async fn catalog_of(cfg, agent) -> Value`.

## Tes (ditulis dulu)

- runner: `echo` berhasil dengan stdin; perintah tidak ada → 127; timeout membunuh cucu proses (`sh -c "sleep 30 & sleep 30"` dengan timeout 1 detik selesai < 6 detik dan `timed_out`); `clean_env` membuang `ANTHROPIC_API_KEY` dan awalan `CLAUDE_CODE_`; `classify` untuk limit/auth/missing/timeout.
- agents: port `ConfigAdapterTests` argv (claude penulis sempit, `--strict-mcp-config`, agy penulis `accept-edits`, claude baca-saja, codex sandbox, agy baca-saja, agy plan mode), `AgyEffortTests`, `DeniedCommandTests`, `ExtraAllowTests`, `DeniedMessageTests`; `invoke` dengan `tests/fake_agent.py` untuk claude, codex, agy (JSON sesuai skema lolos, `fail: limit` → `Failure{kind:"limit"}`, `raw` bukan JSON → `Invalid`); `catalog_of` agy dan codex dari agen palsu.
- doctor: tes biner dengan config yang agennya menunjuk `fake_agent.py`; keluar 0.
