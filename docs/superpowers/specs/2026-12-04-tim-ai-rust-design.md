# tim-ai versi Rust: rancangan

Rujukan kode orkestrator Python dalam rancangan ini memakai commit `413a8ec`.

Tanggal: 2026-12-04. Status: disetujui Key 2026-12-04.
Konvensi bahasa dan framework (wajib diikuti): `~/Documents/Second Brain/_Umum/Stack/Rust.md` dan `_Umum/Stack/Axum.md`.
Cara kerja tim-ai sekarang: `dokumentasi.md` dan `Projects/tim-ai/tim-ai - Arsitektur.md` di vault.

## Maksud dan alasan

Orkestrator tim-ai (Python stdlib, sekitar 4.100 baris di `tim_ai/`) ditulis ulang di Rust dengan Tokio, clap, dan Axum. Alasan Key: belajar stack yang nanti dipakai untuk backend proyek web. Karena itu kode Rust-nya harus bisa jadi contoh: idiomatis, mengikuti catatan stack, dan tidak berlebihan.

## Keputusan Key

- Framework: Tokio (proses, paralel), clap (CLI), Axum (dashboard). Dipilih dari tiga usulan (lihat Pendekatan).
- Claude yang menulis semua kode. Key membaca, mengecek, dan commit per fase.
- Hanya alur PM yang dipindah. Alur lima tahap lama dihapus.
- Selama pindah Key tidak memakai versi Python. Versi Rust langsung dipakai begitu bisa menjalankan run.

## Tujuan

- Satu binary `tim-ai` yang menggantikan `bin/tim-ai` Python untuk alur PM, `plan`, `review`, `audit`, `status`, `resume`, `ui`, `vault`, `db-check`, `doctor`.
- Antarmuka tetap sama supaya vault, skill `/tim`, dan blok `tim-ai` di catatan stack tidak perlu diubah:
  - perintah, argumen, dan flag di `tim_ai/cli.py` (tanpa yang khusus alur lama);
  - kode keluar: 0 selesai/dibatalkan, 1 galat, 2 ditolak, 3 menunggu manual, 4 menunggu keputusan, 5 dihentikan pagar, 6 butuh perhatian/diblokir, 10 menunggu persetujuan;
  - isi folder run `<repo>/.tim-ai/runs/<id>/` (`state.json`, `events.jsonl`, artefak JSON dan Markdown, `prompts/`), format id run `YYYYmmdd-HHMMSS-<slug>-<hex8>`, `.tim-ai/lock`, daftar run terdaftar di `events.register`;
  - `config.toml`, `prompts/*.md`, `schemas/*.json`, `ui.html`, `bin/` (skylos-check, compare-ui, alumni);
  - variabel env `TIM_AI_CONFIG` (path config), `TIM_AI_STATE` (bawaan `~/.local/state/tim-ai`), `TIM_AI_RUN=1` untuk proses agen;
  - pesan ke pengguna dalam bahasa Indonesia, teks yang sama dengan versi Python.
- Semua pagar di `Run.call_role` tetap ada (daftar di bagian Arsitektur).

## Bukan tujuan

- Fitur baru. Mode API, perubahan prompt, dan perubahan dashboard ditunda sampai versi Rust dipakai.
- Menulis ulang `ui.html` atau `bin/compare-ui.mjs`.
- Dukungan selain Linux. Bubblewrap dan grup proses dipakai langsung.
- Membaca atau melanjutkan run alur lama (lihat Run lama).

## Anti-tujuan (gagal meskipun jalan)

- Pagar melemah: agen baca-saja bisa menulis, artefak run bisa diubah agen tanpa terdeteksi, env tidak dibersihkan, atau `claude -p` tanpa `--strict-mcp-config`.
- Kode Rust yang penuh `unwrap`, trait untuk satu implementasi, atau abstraksi yang tidak ada di Python. Key belajar dari kode ini.
- Python dihapus sebelum riwayatnya aman (lihat Batasan).

## Batasan

- **Repo belum punya commit satu pun** (`git log` kosong, semua berkas untracked). Sebelum fase 1, Key commit keadaan sekarang supaya versi Python tersimpan di riwayat. Setelah itu Key commit di akhir tiap fase. AI tidak commit dan tidak push.
- Aturan kerja tetap: tanpa `--dangerously-skip-permissions`, `--yolo`, atau `danger-full-access`; tanpa browser otomatis kecuali izin `IZIN BROWSER: YA`.
- Path Key mengandung spasi (`Semester 5`, `Second Brain`): semua perintah lewat `Command::arg`, tidak pernah lewat string shell.
- Toolchain lokal `rustc 1.99.1`, edition 2024. Crate ditambah dengan `cargo add` (versi diambil dari crates.io).
- Kerja dipecah per fase dan berhenti di akhir fase untuk dicek Key (Aturan Umum).

## Pendekatan

| Pilihan | Untung | Rugi | Hasil |
|---|---|---|---|
| Axum + Tokio + clap | `ui.html` dipakai ulang; Axum standar backend Rust, jadi ilmunya terpakai untuk proyek web berikutnya | dashboard tetap halaman lokal | **dipilih Key** |
| Tauri | dashboard jadi app desktop, `ui.html` masih bisa dipakai | tidak membantu backend web; tetap butuh CLI | ditolak |
| Leptos atau Dioxus | belajar Rust sampai ke frontend | `ui.html` 1.678 baris ditulis ulang, kerja dua kali | ditolak |

## Yang dihapus bersama alur lama

Alur lama = run tanpa peran `kind = "product"` atau dengan `pm_coordination = false`. Di Rust:

- `pm_coordination` dan `pm_skills_and_journal` tidak lagi dibaca; perilakunya selalu aktif. Run `run` dan `plan` tanpa peran product ditolak (kode 2) dengan pesan yang menyebut peran yang kurang.
- Peran bawaan `planner` dan `penengah` (kind `resolver`) beserta cabang kodenya: `Run.implement` dengan penengah, `Run.resolve`, cabang `elif self.repos` dan `else` di `stage_implement`, `write_plan` jalur planner, judul tahap untuk planner dan resolver. Pertanyaan penulis dijawab PM lewat `team.py`, lalu ke Key.
- `ROLES = ("planner", "implementer", "reviewer")` sebagai peran wajib. `implementer` tetap ada sebagai penulis umum ketika komponen dari PM bukan `backend`/`mobile`/`web` (perilaku `Run.writers` sekarang). Tech Lead wajib untuk tahap review; peran ber-`kind = "reviewer"` tetap didukung sebagai reviewer tambahan.
- `ui.html` diubah seperlunya saja untuk alur lama: `CORE = ["planner", "implementer", "reviewer"]`, pilihan kind `resolver`, `planner` di `STAGE_KINDS`, dan teks peran planner/penengah. Bagian lain tidak disentuh.
- Mode `review` butuh peran Tech Lead (sekarang jatuh ke `reviewer` kalau tidak ada); tanpa Tech Lead ditolak kode 2.
- Prompt, schema, dan tes yang hanya dipakai cabang di atas. Daftar pastinya ditentukan saat fase 4 dengan mencari pemakaiannya, lalu ditulis di laporan fase.
- `config.toml`: blok `[roles.planner]` dan `[roles.penengah]` dihapus; kunci `pm_coordination` dan `pm_skills_and_journal` dihapus. Pilihan Claude: `[roles.reviewer]` juga dihapus karena sekarang ikut berjalan sebagai reviewer tambahan di samping Tech Lead (dua panggilan Codex untuk hal yang sama). Key bisa menambahkannya lagi dari dashboard.

### Run lama

Run lama tetap tampil di `tim-ai status` dan dashboard, karena keduanya membaca `state.json` dan `events.jsonl` yang formatnya sama. `resume` dan `approve` pada run tanpa `team_pm` di `state.json` ditolak (kode 2) dengan pesan "run ini dibuat alur lama; mulai run baru". Pilihan Claude, supaya tidak perlu memindahkan cabang alur lama hanya untuk run yang sudah selesai.

## Arsitektur

Satu crate di akar repo, berdampingan dengan `tim_ai/` Python sampai fase 5:

```
Cargo.toml, Cargo.lock
src/main.rs          parse argumen, jalankan, ubah galat jadi ExitCode
src/lib.rs           daftar modul
src/error.rs         enum Stop { status, message } dipetakan ke kode keluar (pengganti flow.Stop dan EXIT)
src/cli.rs           clap derive, satu enum subcommand
src/config.rs        baca config.toml (crate toml), tulis dari dashboard (toml_edit, komentar tetap)
src/schema.rs        crate jsonschema, skema dikompilasi sekali; validator buatan sendiri (schemas.py) dihapus
src/runner.rs        tokio::process, env bersih, grup proses, timeout SIGTERM lalu SIGKILL
src/agents.rs        argumen CLI claude/codex/agy, parse keluaran, deteksi limit dan belum login
src/gitutil.rs       diff, fingerprint, run_hash, ensure_excluded
src/events.rs        state.json, events.jsonl, daftar run terdaftar
src/vault.rs         build_context, guide_section, write_log, find_project
src/vaultcheck.rs    tim-ai vault
src/audit.rs         cek universal, cek stack dari blok tim-ai, baseline
src/contract.rs      cek kontrak API
src/migrations.rs    db-check migrasi Laravel
src/skills.rs        katalog skill lokal
src/flow/            Run, call_role, tahap (stage_*), check_quotes, add_finding, new_run, load_run
src/team.rs          papan tim PM, percakapan, gelombang penulis paralel (JoinSet)
src/ui/              router Axum, handler API, guard, ui.html lewat include_str!
tests/               tes integrasi Rust; tests/fake_agent.py tetap dipakai sebagai agen palsu
```

Pembagian `src/flow/` diserahkan ke pembangun, dengan batas sekitar 500 baris per berkas.

### Letak berkas pendukung

- `prompts/`, `schemas/`, dan `config.toml` bawaan dibaca dari disk saat jalan, supaya mengubah prompt tidak perlu build ulang (sama dengan sekarang). Akar repo tim-ai dicari dari `std::env::current_exe()` yang di-canonicalize (`target/release/tim-ai` → naik dua folder), dengan override env `TIM_AI_HOME`.
- `ui.html` dipindah ke `src/ui/ui.html` pada fase 5 dan di-embed dengan `include_str!`; di build debug dibaca dari disk (catatan Axum, bagian Berkas statis).
- `~/.local/bin/tim-ai` menunjuk ke `target/release/tim-ai`; setiap perubahan kode perlu `cargo build --release`.

### Pagar yang wajib dipindah (dari `Run.call_role`)

- Prompt ditulis ke `prompts/<peran>-r<n>.md` sebelum agen jalan.
- Rantai agen: utama, cadangan, `manual`. Limit, timeout, atau belum login menandai agen mati; semua gagal berhenti kode 4.
- Keluaran wajib JSON sesuai `schemas/<jenis>.json`; salah dicoba ulang sekali dengan pesan galatnya, lalu berhenti.
- Peran baca-saja: `gitutil.fingerprint` berubah berarti berhenti kode 5. Konsultasi selalu baca-saja.
- `gitutil.run_hash` atas artefak di akar folder run sebelum dan sesudah tiap panggilan (kecuali `state.json`, `events.jsonl`).
- Penulisan paralel di bawah Bubblewrap: repo rekan, metadata Git, folder run, dan vault baca-saja. Tanpa `bwrap`, penulis bergiliran.
- `check_quotes` untuk temuan blocker/major dan poin kritik.
- `PARTIAL_NOTE` untuk penulis yang terhenti setelah mengubah berkas; berkas tidak dikembalikan.
- `runner.clean_env` (pakai `env_clear` + daftar izin), `claude -p` selalu `--strict-mcp-config`, proses agen dengan `TIM_AI_RUN=1`.
- Kunci `.tim-ai/lock` per repo dengan `File::try_lock`.

### Dashboard

Endpoint dan bentuk JSON-nya harus sama persis dengan `tim_ai/ui.py`, karena `ui.html` tidak diubah. Pembangun mendaftar semua rute `do_GET`, `do_POST`, `do_DELETE` di `ui.py` sebelum menulis router, lalu menguji tiap rute. Guard: bind `127.0.0.1`, Host hanya `127.0.0.1`/`localhost`, Origin sama dengan Host untuk request yang menulis, `Content-Type: application/json`. Aksi `approve`/`resume` dari dashboard menjalankan run di latar seperti sekarang (cara `ui.py` memanggilnya diikuti).

## Tes dan bukti setara

- Tiap fase: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` lulus.
- Skenario dari 136 unittest Python yang menyangkut alur PM, mode `plan`/`review`/`audit`, unit, audit, vaultcheck, dan skylos-check ditulis ulang di Rust. Tes yang hanya menguji alur lama tidak dipindah; daftarnya ditulis di laporan fase 4.
- Selama `tim_ai/` masih ada, keluaran yang deterministik dibandingkan langsung dengan versi Python: `tim-ai vault` pada vault asli, `tim-ai audit` pada satu repo nyata, `tim-ai doctor`, `tim-ai status`. Hasilnya harus sama (kecuali waktu dan id).
- Run penuh dengan `tests/fake_agent.py`: alur PM satu repo dan grup repo (Backend dan Mobile paralel, Web menunggu), menunggu keputusan lalu `resume --note`, agen utama limit lalu pindah ke cadangan, pelanggaran pagar berhenti kode 5.
- Kode keluar tiap jalur di atas dicek dengan `assert_cmd`.

## Fase

Tiap fase berakhir dengan laporan singkat (apa yang jadi, tes yang dijalankan, yang belum) dan berhenti sampai Key mengecek dan commit.

0. Key commit keadaan repo sekarang (versi Python).
1. Kerangka: `Cargo.toml` (lints dan profil dari catatan Rust), `error`, `cli` (semua subcommand, isi belum ada mengembalikan pesan "belum dipindah"), `config`, `schema`, `gitutil`, `events`.
2. Proses: `runner`, `agents`, `doctor`.
3. Tanpa LLM: `vault`, `vaultcheck`, `audit`, `contract`, `migrations`, `skills`, perintah `vault`, `audit`, `db-check`, `status`. Dibandingkan dengan keluaran Python.
4. Alur: `flow`, `team`, perintah `run`, `plan`, `review`, `resume`. Penghapusan alur lama dari `config.toml`. Akhir fase: `~/.local/bin/tim-ai` dialihkan ke `target/release/tim-ai` (Key yang menjalankan perintah symlink), sejak itu Key memakai versi Rust.
5. Dashboard Axum dan perintah `ui`. Lalu `tim_ai/`, `bin/tim-ai` Python, dan tes Python dihapus; `dokumentasi.md` dan catatan Arsitektur di vault diperbarui ke versi Rust.

## Diserahkan ke pembangun

- Bentuk struct dan pembagian modul di dalam `src/flow/` dan `src/team.rs`.
- Versi minor crate (diambil `cargo add`).
- Apakah `state.json` dibaca ke struct bertipe atau `serde_json::Value` (formatnya harus tetap sama dan field yang tidak dikenal tidak boleh hilang saat disimpan ulang).
- Cara menguji Bubblewrap di tes (boleh dilewati otomatis kalau `bwrap` tidak ada).

## Pilihan Claude yang perlu dicek Key

- `Cargo.toml` di akar repo, bukan di folder `rust/`.
- `[roles.reviewer]` dihapus dari `config.toml`.
- Run lama tampil tapi tidak bisa di-`resume`.
- Pengalihan binary di akhir fase 4 (sebelum dashboard), karena Key langsung memakai versi Rust. Konsekuensinya: selama fase 1–3 tidak ada tim-ai yang dipakai.
- `prompts/` dan `schemas/` dibaca dari disk, `ui.html` di-embed.
- `ui.html` disentuh hanya untuk membuang sisa alur lama.
