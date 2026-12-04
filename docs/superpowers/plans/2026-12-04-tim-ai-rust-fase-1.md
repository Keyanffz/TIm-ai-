# tim-ai Rust Fase 0–1: Kerangka — Rencana Implementasi

Rujukan berkas Python dalam rencana ini memakai commit `413a8ec`.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Crate Rust `tim-ai` yang bisa di-build, dengan CLI lengkap (subcommand belum berisi), serta modul dasar `error`, `paths`, `config`, `schema`, `gitutil`, `events` yang setara dengan versi Python dan teruji.

**Architecture:** Satu crate biner+library di akar repo, berdampingan dengan `tim_ai/` Python. `main.rs` tipis, semua modul di `lib.rs`. Modul fase ini sinkron (`std::process` untuk git); Tokio baru masuk di fase 2 untuk agen.

**Tech Stack:** Rust 1.99.1 edition 2024, clap 4 (derive), serde + serde_json (`preserve_order`), toml (`preserve_order`) + indexmap, jsonschema (Draft 2020-12), sha2, jiff, regex, anyhow, thiserror. Dev: tempfile, assert_cmd, predicates.

**Spec:** `docs/superpowers/specs/2026-12-04-tim-ai-rust-design.md`. Konvensi wajib: `~/Documents/Second Brain/_Umum/Stack/Rust.md`.

Fase 2–5 mendapat rencana sendiri saat fase sebelumnya selesai, karena isinya bergantung pada bentuk modul fase ini.

## Global Constraints

- Edition `2024`, `rust-version = "1.99"`. Lints dan `[profile.release]` persis seperti di catatan Rust (`unsafe_code = "forbid"`, clippy `pedantic` warn, `unwrap_used` warn, `module_name_repetitions` allow; `lto = "thin"`, `codegen-units = 1`, `strip = true`). `clippy.toml`: `allow-unwrap-in-tests = true`.
- Crate ditambah dengan `cargo add`; tidak ada crate di luar daftar Tech Stack tanpa alasan tertulis di laporan fase.
- Pesan untuk pengguna dalam bahasa Indonesia, teks sama persis dengan versi Python yang dirujuk (nomor baris disebut di tiap task).
- Semua perintah luar lewat `Command::new(..).arg(..)`, tidak pernah `sh -c`.
- JSON yang ditulis: indentasi 2 spasi, karakter non-ASCII tidak di-escape, urutan kunci dipertahankan (`serde_json` fitur `preserve_order`), diakhiri satu `\n`. Sama dengan `json.dumps(obj, ensure_ascii=False, indent=2) + "\n"`.
- Tanpa `unwrap`/`expect` di kode non-tes kecuali untuk invarian yang mustahil gagal (beri komentar satu baris kenapa).
- AI tidak commit. Key commit di akhir fase (Task 8).

## Review Focus

1. Path berspasi (`Semester 5`, `Second Brain`) untuk repo, vault, dan config: semua fungsi harus jalan. Dipatok di Task 5 (repo uji di folder `repo dengan spasi`) dan Task 3 (`vault` berspasi).
2. Repo tanpa commit (keadaan tim-ai sebelum fase 0): `base` = empty tree, `diff_all` dan `fingerprint` tidak galat. Dipatok di Task 5.
3. `config.toml` yang masih memuat peran alur lama (`planner`, kind `resolver`): galat jelas yang menyebut nama peran, bukan diam-diam jadi reviewer. Dipatok di Task 3.
4. `runs.jsonl` dengan baris rusak atau folder run yang sudah dihapus: dilewati, bukan galat. Dipatok di Task 6.
5. Urutan kunci JSON dan urutan peran di config tetap seperti di berkas (dashboard dan `role_names` bergantung pada urutan). Dipatok di Task 3 dan Task 6.

---

### Task 0: Key commit versi Python

Dikerjakan Key, bukan agen.

- [ ] **Step 1: Key commit keadaan repo sekarang**

```bash
git add -A
git commit -m "Versi Python sebelum pindah ke Rust"
```

- [ ] **Step 2: Cek riwayat ada**

Run: `git log --oneline | head -1`
Expected: satu commit "Versi Python sebelum pindah ke Rust". Konfigurasi lama tetap bisa diambil dengan `git show HEAD:config.toml` untuk perbandingan di fase 3.

---

### Task 1: Kerangka crate dan `error`

**Files:**
- Create: `Cargo.toml`, `clippy.toml`, `.gitignore` (`/target`), `src/main.rs`, `src/lib.rs`, `src/error.rs`
- Test: inline di `src/error.rs`, `tests/cli.rs`

**Interfaces:**
- Produces:
  - `pub enum Status { Running, Done, Error, Refused, WaitingManual, WaitingDecision, Aborted, NeedsAttention, Blocked, WaitingApproval, Cancelled }` dengan `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]`, `#[serde(rename_all = "snake_case")]` (string di `state.json`).
  - `impl Status { pub fn exit_code(self) -> u8 }`
  - `#[derive(Debug, thiserror::Error)] #[error("{message}")] pub struct Stop { pub status: Status, pub message: String }` + `impl Stop { pub fn new(status: Status, message: impl Into<String>) -> Self }`
  - `pub fn exit_code(err: &anyhow::Error) -> u8`: `Stop` → `status.exit_code()`, galat lain → 1.

- [ ] **Step 1: Tulis tes `exit_codes_match_python`**

```rust
#[test]
fn exit_codes_match_python() {
    use Status::*;
    let expected = [(Done, 0), (Error, 1), (Refused, 2), (WaitingManual, 3), (WaitingDecision, 4),
                    (Aborted, 5), (NeedsAttention, 6), (Blocked, 6), (WaitingApproval, 10), (Cancelled, 0), (Running, 0)];
    for (s, code) in expected { assert_eq!(s.exit_code(), code, "{s:?}"); }
    assert_eq!(serde_json::to_string(&WaitingDecision).unwrap(), "\"waiting_decision\"");
    let e = anyhow::Error::new(Stop::new(Aborted, "pagar"));
    assert_eq!(exit_code(&e), 5);
    assert_eq!(exit_code(&anyhow::anyhow!("lain")), 1);
}
```

Nilai dari `EXIT` di `tim_ai/flow.py:31`. `Running` = 0 mengikuti `EXIT.get(status, 0)` di `flow.py:1333`.

- [ ] **Step 2: `cargo test` gagal karena `Status` belum ada**

- [ ] **Step 3: Buat `Cargo.toml` (lints, profil), `clippy.toml`, `.gitignore`, `src/lib.rs` (`pub mod error;`), `src/error.rs`**

- [ ] **Step 4: `src/main.rs`**

`fn main() -> ExitCode`: panggil `tim_ai::cli::main()` (Task 2; sementara langsung `Ok(0)`). `Err(e)`: kalau `e.downcast_ref::<Stop>()` ada, cetak `message` ke stdout (sama dengan `flow.say`); selain itu `eprintln!("galat: {e:#}")`. Kembalikan `ExitCode::from(error::exit_code(&e))`.

- [ ] **Step 5: `cargo test` dan `cargo clippy --all-targets -- -D warnings` lulus**

---

### Task 2: CLI dengan clap

**Files:**
- Create: `src/cli.rs`
- Modify: `src/lib.rs`, `src/main.rs`
- Test: inline di `src/cli.rs`, `tests/cli.rs`

**Interfaces:**
- Consumes: `error::{Stop, Status}`.
- Produces:
  - `#[derive(Parser)] pub struct Cli { #[command(subcommand)] pub cmd: Cmd }`, `name = "tim-ai"`, about `"Orkestrasi tim agen yang dipimpin PM."`.
  - `pub enum Cmd { Run(StartArgs), Plan(StartArgs), Review(ReviewArgs), Resume(ResumeArgs), Status(StatusArgs), Audit(AuditArgs), Ui(UiArgs), Vault(VaultArgs), DbCheck(RepoArgs), Doctor(RepoArgs) }`; `DbCheck` bernama `db-check`.
  - `pub struct Start { auto: bool, approve_plan: bool, verify: Vec<String>, agent: Vec<String>, model: Vec<String>, repo: PathBuf }` dipasang sebagai `#[command(flatten)] pub start: Start` di `StartArgs { pub feature: String, pub start: Start }` dan `ReviewArgs { pub feature: Option<String>, pub start: Start }`. `impl Start { pub fn auto(&self) -> Option<bool> }`: `--auto` → `Some(true)`, `--approve-plan` → `Some(false)`, tidak ada → `None`. `--auto` dan `--approve-plan` saling `conflicts_with`.
  - `ResumeArgs { id, agent, model, note: Option<String>, repo }`, `StatusArgs { id: Option<String>, repo }`, `AuditArgs { repo, ai: bool, lengkap: bool }`, `UiArgs { port: u16 = 8765 }`, `VaultArgs { path: Option<PathBuf> }`, `RepoArgs { repo }`. Semua `repo` default `"."`.
  - `pub fn main() -> anyhow::Result<u8>`: parse, lalu tiap subcommand mengembalikan `Err(Stop::new(Status::Error, "Perintah <nama> belum dipindah ke Rust."))` sampai fasenya.
- Teks help tiap subcommand dan argumen disalin dari `tim_ai/cli.py:176-208`.

- [ ] **Step 1: Tulis tes parse**

```rust
#[test]
fn parse_start_flags() {
    let c = Cli::try_parse_from(["tim-ai", "run", "tambah fitur", "--auto", "--verify", "npm test", "--verify", "true", "--model", "web=opus"]).unwrap();
    let Cmd::Run(a) = c.cmd else { panic!() };
    assert_eq!(a.feature, "tambah fitur");
    assert_eq!(a.start.auto(), Some(true));
    assert_eq!(a.start.verify, ["npm test", "true"]);
    assert_eq!(a.start.repo, PathBuf::from("."));
    assert!(Cli::try_parse_from(["tim-ai", "run", "x", "--auto", "--approve-plan"]).is_err());
    assert!(Cli::try_parse_from(["tim-ai", "run"]).is_err());
    let Cmd::Review(r) = Cli::try_parse_from(["tim-ai", "review"]).unwrap().cmd else { panic!() };
    assert_eq!(r.feature, None);
    assert_eq!(r.start.auto(), None);
    let Cmd::Ui(u) = Cli::try_parse_from(["tim-ai", "ui"]).unwrap().cmd else { panic!() };
    assert_eq!(u.port, 8765);
    assert!(matches!(Cli::try_parse_from(["tim-ai", "db-check"]).unwrap().cmd, Cmd::DbCheck(_)));
}
```

- [ ] **Step 2: Tes biner di `tests/cli.rs`**

`assert_cmd`: `tim-ai --help` keluar 0 dan stdout memuat `resume`; `tim-ai` tanpa argumen keluar 2 (sama dengan argparse); `tim-ai vault` keluar 1 dan stdout memuat `belum dipindah ke Rust`.

- [ ] **Step 3: Jalankan, pastikan gagal, implementasi `src/cli.rs`, sambungkan `main.rs`**

- [ ] **Step 4: `cargo test` lulus**

---

### Task 3: `paths` dan `config`

**Files:**
- Create: `src/paths.rs`, `src/config.rs`
- Modify: `src/lib.rs`, `config.toml` (hapus `pm_coordination`, `pm_skills_and_journal`, blok `[roles.planner]`, `[roles.penengah]`, `[roles.reviewer]` beserta sub-tabelnya)
- Test: inline di `src/config.rs`

Penyimpangan kecil dari spec yang disengaja: pembersihan `config.toml` dilakukan di fase ini, bukan fase 4, karena loader Rust menolak peran alur lama dan Python tidak dipakai lagi. Versi lama tersedia lewat `git show HEAD:config.toml`.

**Interfaces:**
- Produces (`paths`):
  - `pub fn home() -> PathBuf`: env `TIM_AI_HOME`, kalau tidak ada `PathBuf::from(env!("CARGO_MANIFEST_DIR"))`. Lebih sederhana dari `current_exe` di spec dan juga benar di `cargo test`; batasnya: repo dipindah berarti build ulang.
  - `pub fn expand_tilde(p: &str) -> PathBuf` (`~` dan `~/...` memakai `$HOME`).
- Produces (`config`):
  - Konstanta: `AGENTS = ["claude", "codex", "agy", "manual"]`, `IMPLEMENTER_AGENTS = ["claude", "codex", "agy"]`, `COMPONENTS = ["backend", "mobile", "web"]`, `KINDS = ["product", "architect", "designer", "qa", "tech_lead", "reviewer", "critic", "auditor", "fixer", "security", "backend", "mobile", "web"]`, `WRITER_KINDS = ["implementer", "qa", "fixer", "backend", "mobile", "web"]`.
  - `#[derive(Deserialize, Debug, Clone)] pub struct Config` dengan field dan bawaan dari `tim_ai/config.py:58-80`: `vault` (bawaan `~/Documents/Second Brain`, di-expand), `max_rounds` 2, `plan_rounds` 1, `max_questions` 3, `audit_timeout` 600, `audit_llm` "auto", `security_ai` "auto", `verify_timeout` 600, `skills: IndexMap<String, String>`, `agents: IndexMap<String, Vec<String>>`, `env: EnvRules { remove: Vec<String>, remove_prefixes: Vec<String> }`, `projects: IndexMap<String, Project>`, `repos: IndexMap<String, IndexMap<String, String>>`, `writer_only: Vec<String>`, `roles: IndexMap<String, Role>`. Angka bertipe `i64` supaya galat rentang memakai pesan Python, bukan pesan serde.
  - `Project { verify, audit, allow, read_dirs: Vec<String>, security_ai: Option<String> }`, `Role { agent: String, fallback: Vec<String>, models: IndexMap<String, String>, efforts: IndexMap<String, String>, timeout: i64 = 900, kind: Option<String>, focus: String, label: String }`.
  - `pub fn path() -> PathBuf`: env `TIM_AI_CONFIG`, kalau tidak ada `paths::home().join("config.toml")`.
  - `pub fn load(path: &Path) -> anyhow::Result<Config>`: baca, parse, expand `vault`, `validate`.
  - `pub fn validate(cfg: &Config) -> Result<(), String>`: semua aturan dan pesan dari `tim_ai/config.py:114-162`, dengan perubahan berikut:
    - peran inti hanya `implementer` (pesan `peran inti 'implementer' tidak ada di config`);
    - peran bernama `planner` atau ber-kind `resolver` → `peran {role} milik alur lama yang sudah dihapus; hapus blok [roles.{role}] dari config.toml`;
    - aturan `pm_coordination`/`pm_skills_and_journal` dibuang;
    - kind lain di luar `KINDS` memakai pesan Python dengan daftar `KINDS`.
  - `pub fn split(slot: &str) -> (&str, Option<&str>)`.
  - `impl Config`: `kind(&self, role: &str) -> &str` (`implementer` → `"implementer"`, lainnya `kind` atau `"reviewer"`), `read_only(role) -> bool`, `role_names() -> Vec<&str>` (`implementer` dulu, lalu urutan berkas), `chain(role) -> Vec<String>`, `model_of(role, slot) -> Option<String>`, `command(agent) -> Vec<String>`, `verify_commands(repo: &Path)`, `audit_commands(repo)`, `allow_commands(repo)` (masing-masing `Vec<String>`, kunci `projects` = path repo sebagai string), `security_mode(repo) -> &str`, `skill_path(name) -> PathBuf` (bawaan `~/.claude/skills/{name}/SKILL.md`), `read_dirs(repo, text) -> Vec<String>`.
  - `pub fn mentioned_dirs(text: &str, repo: &Path) -> Vec<String>`: algoritma `tim_ai/config.py:38-52` apa adanya (regex sama, coba gabungan kata terpanjang dulu, `len(parts) > 3` = lebih dari 3 komponen path termasuk `/`).
- Fitur crate: `toml` dengan `preserve_order`, `indexmap` dengan `serde`.

- [ ] **Step 1: Helper tes `cfg_text(extra: &str) -> String`**

TOML minimal mengikuti `tests/helpers.py:57-82`: `vault` di folder berspasi, `[roles.implementer]` agen `claude`, `[roles.pm]` kind `product`, `[roles.tech_lead]` kind `tech_lead`, `[agents]`, `[env]`, lalu `extra`. Tulis ke `TempDir` dan `load`.

- [ ] **Step 2: Tulis tes**

```rust
#[test] fn implementer_rejects_manual_accepts_agy()      // agent="agy" ok; agent="manual" → Err memuat "tidak mendukung agen 'manual'"
#[test] fn kinds_and_writers()                           // fixer bukan read_only, implementer bukan read_only, reviewer read_only; kind "bebas" → Err; fixer dengan manual → Err
#[test] fn legacy_roles_named_in_error()                 // [roles.planner] → Err memuat "peran planner milik alur lama"; kind "resolver" → Err memuat "milik alur lama"
#[test] fn chain_split_model_of()                        // agent "agy:claude-opus-5-5-medium" + fallback ["codex"], models.codex="gpt-6.2-sol": chain == ["agy:claude-opus-5-5-medium","codex"]; model_of(slot0) == Some("claude-opus-5-5-medium"); model_of("codex") == Some("gpt-6.2-sol")
#[test] fn duplicate_slot_and_ranges_rejected()          // fallback memuat agent yang sama → Err; timeout 4 → Err "timeout harus angka 5-7200 detik"; max_rounds 6 → Err "max_rounds harus angka 0-5"; nama peran "X" → Err "tidak valid"
#[test] fn role_order_and_vault_expansion()              // role_names() == ["implementer", "pm", "tech_lead", ...urutan extra]; vault berawalan "~" di-expand ke $HOME
#[test] fn mentioned_dirs_handles_spaces()               // folder "<tmp>/Semester 5/lain" ada; teks "lihat <tmp>/Semester 5/lain/berkas.md." → berisi path folder itu; path di dalam repo tidak ikut
#[test] fn repo_config_loads()                           // load(paths::home().join("config.toml")) Ok (config asli setelah dibersihkan)
```

Isi tes ditulis lengkap di kode; nilai di komentar di atas adalah assertion-nya. Untuk `mentioned_dirs`, `tmp` harus berupa path dengan lebih dari 3 komponen di bawah `/tmp` atau `/home` (regex hanya menangkap akar itu); pakai `tempfile::Builder::new().tempdir_in(env::temp_dir())`.

- [ ] **Step 3: Pastikan gagal, implementasi `paths.rs` dan `config.rs`**

- [ ] **Step 4: Bersihkan `config.toml`** (blok dan kunci di bagian Files). Bagian lain dan komentar tidak disentuh.

- [ ] **Step 5: `cargo test` lulus**

---

### Task 4: `schema`

**Files:**
- Create: `src/schema.rs`
- Modify: `src/lib.rs`
- Test: inline di `src/schema.rs`

**Interfaces:**
- Consumes: `paths::home()`.
- Produces:
  - `pub fn path_of(name: &str) -> PathBuf` → `home()/schemas/{name}.json`.
  - `pub fn load(name: &str) -> anyhow::Result<serde_json::Value>`.
  - `pub fn errors(value: &Value, schema: &Value) -> anyhow::Result<Vec<String>>`: kompilasi dengan `jsonschema::draft202012::new`, kumpulkan semua galat sebagai `"{instance_path}: {pesan}"`. Galat kompilasi skema = `Err`. Pesan crate berbahasa Inggris (dulu buatan sendiri, Indonesia); ini dikirim ke agen saat coba ulang, jadi tidak perlu diterjemahkan.
  - `pub fn validate(name: &str, value: &Value) -> anyhow::Result<Vec<String>>` = `errors(value, &load(name)?)`.
- `jsonschema` dipasang dengan `--no-default-features` kalau fitur bawaannya menarik HTTP (`reqwest`) untuk `$ref` jarak jauh; skema tim-ai hanya memakai `$ref` lokal ke `$defs`.

- [ ] **Step 1: Tulis tes (port `tests/test_units.py:66-80`)**

```rust
#[test] fn valid_documents()     // PLAN, IMPL, APPROVE dari tests/helpers.py:14-24 → errors kosong untuk "plan", "implement", "review"
#[test] fn rejects_bad_documents() // verdict "maybe"; tanpa findings; properti "extra"; line "1" (string) → salah satu galat memuat "line"; plan dengan steps [] ; true terhadap {"type":"integer"}
#[test] fn every_schema_compiles() // semua berkas di home()/schemas/*.json lolos kompilasi (17 berkas)
```

- [ ] **Step 2: Pastikan gagal, implementasi, `cargo test` lulus**

---

### Task 5: `gitutil`

**Files:**
- Create: `src/gitutil.rs`, `src/testutil.rs` (`#[cfg(test)]`)
- Modify: `src/lib.rs`
- Test: inline di `src/gitutil.rs`

**Interfaces:**
- Produces (`testutil`): `pub fn git_repo() -> (TempDir, PathBuf)`: repo di `<tmp>/repo dengan spasi`, berisi `a.txt` = `"a\n"` yang sudah di-commit (pakai `-c user.email=t@t -c user.name=t`, seperti `tests/helpers.py:29`). `pub fn git(repo: &Path, args: &[&str])` untuk menyiapkan keadaan di tes.
- Produces (`gitutil`), semua setara `tim_ai/gitutil.py`:
  - `pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";`
  - `pub fn git(repo: &Path, args: &[&str], ok: &[i32]) -> anyhow::Result<String>`: `git -C <repo> <args>`; kode di luar `ok` → galat `git {args}: {stderr}`. stdout dibaca `from_utf8_lossy`.
  - `toplevel(path: &Path) -> Option<PathBuf>`, `is_clean(repo) -> Result<bool>`, `metadata_dirs(repo) -> Result<BTreeSet<PathBuf>>`, `ensure_excluded(repo) -> Result<()>`, `base(repo) -> &'static str`, `untracked(repo) -> Result<Vec<String>>`, `diff_all(repo) -> Result<String>`, `run_hash(run_dir: &Path) -> Result<String>` (lewati `state.json`, `events.jsonl`; hanya berkas di akar, urut nama), `revision(repo) -> Result<String>`, `fingerprint(repo) -> Result<String>` (symlink untracked memakai target link, bukan isinya). Hash sha256 heksadesimal huruf kecil.

- [ ] **Step 1: Tulis tes**

```rust
#[test] fn diff_includes_untracked_and_fingerprint_changes() // port test_units.py:151-158: "+halo" dan "+a2" di diff; fingerprint berubah
#[test] fn exclude_is_idempotent()                            // dua kali ensure_excluded → ".tim-ai/" muncul sekali di .git/info/exclude
#[test] fn repo_without_commits()                             // git init tanpa commit + satu berkas: base == EMPTY_TREE; diff_all memuat isi berkas; fingerprint Ok
#[test] fn run_hash_ignores_state_and_events()                // ubah state.json/events.jsonl → hash sama; ubah plan.json → hash beda
#[test] fn toplevel_outside_git_is_none()                     // TempDir kosong → None; subfolder repo → akar repo
```

- [ ] **Step 2: Pastikan gagal, implementasi, `cargo test` lulus**

---

### Task 6: `events`

**Files:**
- Create: `src/events.rs`
- Modify: `src/lib.rs`
- Test: inline di `src/events.rs`

**Interfaces:**
- Produces, setara `tim_ai/events.py`:
  - `pub fn registry_path() -> PathBuf`: `$TIM_AI_STATE` atau `~/.local/state/tim-ai`, ditambah `runs.jsonl`.
  - `pub fn now() -> String`: waktu lokal `%Y-%m-%dT%H:%M:%S%z` (contoh `2026-12-04T10:00:00+0700`) memakai `jiff`.
  - `pub fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()>`: format di Global Constraints, tulis `<nama>.tmp` lalu `rename`.
  - `pub fn read_json(path: &Path) -> Option<Value>`: `None` untuk berkas hilang atau JSON rusak.
  - `pub fn emit(run_dir: &Path, kind: &str, data: serde_json::Map<String, Value>) -> anyhow::Result<()>`: satu baris `{"ts", "kind", ...data}` (urutan itu), di-append dengan satu `write_all` per baris (`OpenOptions::append`), supaya penulis paralel tidak saling memotong baris.
  - `pub fn register(run_id: &str, repo: &Path, run_dir: &Path) -> anyhow::Result<()>`: buat folder induk bila perlu, append `{"id","repo","run_dir","ts"}`.
  - `#[derive(Deserialize, Debug, Clone)] pub struct Registered { pub id: String, pub repo: String, pub run_dir: PathBuf, pub ts: String }`.
  - `pub fn registered() -> Vec<Registered>`: terbaru dulu, satu per id, lewati baris rusak dan `run_dir` yang tidak ada lagi.
- `TIM_AI_STATE` di tes: ubah env lewat parameter, bukan `set_var` (unsafe di edition 2024). Pisahkan `registered_in(path: &Path)` dan `register_in(path, ..)` sebagai fungsi yang dipanggil versi publik, lalu uji versi `_in`.

- [ ] **Step 1: Tulis tes**

```rust
#[test] fn write_json_matches_python_format() // {"z":1,"a":"ü","l":[]} → berkas persis "{\n  \"z\": 1,\n  \"a\": \"ü\",\n  \"l\": []\n}\n"; tidak ada .tmp tersisa
#[test] fn read_json_missing_or_broken_is_none()
#[test] fn emit_appends_lines_in_order()      // dua emit → dua baris; kunci pertama "ts", kedua "kind"
#[test] fn registered_newest_first_dedup_and_skips() // register a, b, a lagi; satu baris "rusak{"; satu run_dir dihapus → hasil [a(terbaru), b] tanpa yang dihapus
#[test] fn now_has_offset()                    // cocok regex ^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{4}$
```

- [ ] **Step 2: Pastikan gagal, implementasi, `cargo test` lulus**

---

### Task 7: Pemeriksaan akhir fase

- [ ] **Step 1: Semua cek**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
Expected: semua lulus, tanpa peringatan.

- [ ] **Step 2: Build release**

Run: `cargo build --release && ./target/release/tim-ai --help`
Expected: daftar subcommand sama dengan `python3 bin/tim-ai --help` (tanpa perbedaan nama; teks bantuan boleh beda format).

- [ ] **Step 3: Laporan fase ke Key**

Isi: berkas yang dibuat, jumlah tes Rust yang lulus, penyimpangan dari spec (pembersihan `config.toml` di fase 1, `paths::home` dari `CARGO_MANIFEST_DIR`, pesan galat schema berbahasa Inggris), yang belum.

- [ ] **Step 4: Log vault**

Tambah ke log bulan berjalan `Projects/tim-ai/Log/tim-ai - Log <YYYY-MM>.md` (aturan AGENT-GUIDE): apa yang jadi, tes yang dijalankan, yang belum.

### Task 8: Key commit fase 1

- [ ] **Step 1: Key cek dan commit**

```bash
git add -A
git commit -m "Rust fase 1: kerangka, config, schema, gitutil, events"
```
