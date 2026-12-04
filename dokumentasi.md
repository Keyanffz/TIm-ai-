# Dokumentasi tim-ai

Lokasi: `~/Documents/Udinus/Semester 5/tim-ai` (dipindah dari `~/Projects/tim-ai` pada 2026-11-30).

Status: sejak 2026-12-04 orkestrator ditulis ulang di Rust (lihat bagian berikut). Bagian lain di bawah adalah riwayat versi Python.

## Versi Rust (2026-12-04)

Rancangan: `docs/superpowers/specs/2026-12-04-tim-ai-rust-design.md`. Rencana fase: `docs/superpowers/plans/`. Konvensi kode: catatan `_Umum/Stack/Rust.md` dan `_Umum/Stack/Axum.md` di Second Brain.

### Build dan pasang

```bash
cargo build --release
ln -sf "$PWD/target/release/tim-ai" ~/.local/bin/tim-ai
```

Setiap perubahan kode perlu `cargo build --release` lagi. `prompts/`, `schemas/`, dan `config.toml` dibaca dari folder repo saat jalan (lokasi dari waktu build, bisa diganti env `TIM_AI_HOME`), jadi mengubah prompt tidak perlu build ulang. Dashboard ada di `src/ui/web/` (`index.html`, `css/`, `js/`), dirakit `src/ui/mod.rs` jadi satu halaman dan ikut masuk ke binary; build debug membacanya dari disk.

Perintah, flag, kode keluar, isi folder run, dan env (`TIM_AI_CONFIG`, `TIM_AI_STATE`, `TIM_AI_RUN`) sama dengan versi Python.

### Yang berubah dari versi Python

- Hanya alur PM. Alur lima tahap lama (planner, penengah, implementer tanpa PM) dihapus. `run` dan `plan` wajib punya peran `kind = "product"`, `run` dan `review` wajib punya `kind = "tech_lead"`; tanpa itu ditolak (kode 2).
- `config.toml`: blok `[roles.planner]`, `[roles.penengah]`, `[roles.reviewer]` serta kunci `pm_coordination` dan `pm_skills_and_journal` dihapus. Config dengan peran `planner` atau kind `resolver` ditolak dengan pesan yang menyebut perannya.
- Run lama tanpa PM masih tampil di `status` dan dashboard, tetapi `resume` dan `approve` ditolak.
- Dashboard menyimpan perubahan peran lewat `toml_edit`: komentar dan urutan di `config.toml` tetap utuh.
- Validasi JSON memakai crate `jsonschema` (Draft 2020-12). Pesan galat untuk agen sekarang berbahasa Inggris.
- Waktu habis agen: SIGTERM ke seluruh grup proses, tunggu 3 detik, lalu SIGKILL.

### Hapus riwayat run

```bash
tim-ai clean              # daftar run selesai di luar 5 terbaru, beserta ukurannya
tim-ai clean --yes        # hapus daftar itu
tim-ai clean ID --yes     # hapus satu run tertentu
tim-ai clean --keep 0 --yes
```

Hanya run yang sudah selesai (termasuk yang dibatalkan) dan repo-nya tidak sedang dipakai run lain. Folder run dihapus permanen; kode di repo tidak tersentuh. `runs.jsonl` dirapikan sesudahnya. Di dashboard, run yang selesai punya tautan kecil "Hapus run" di baris info run, dengan konfirmasi.

### Statistik pemakaian

```bash
tim-ai stats            # rekap per agen + 10 run terbaru
tim-ai stats --last 30
```

Dibaca dari `events.jsonl` dan `state.json` tiap run terdaftar: jumlah panggilan, kegagalan per jenis (limit, auth, denied, timeout), token masuk/keluar, persentase token masuk yang dibaca dari cache (claude dan codex), biaya (hanya claude), dan durasi rata-rata. Codex dijalankan dengan `--json`; tokennya dijumlahkan dari event `turn.completed`, jadi run lama sebelum perubahan ini tetap tercatat 0 untuk codex. Run yang dihapus `clean` ikut hilang dari statistik.

### Catatan untuk run berikutnya

Catatan "selesai (PM)" di log Second Brain sekarang juga memuat `Berkas diubah:` (dari `files_changed` implementer, maksimal 15) dan sampai 5 baris `Untuk run berikutnya:` dari field `notes` laporan PM (letak kode penting, konvensi, jebakan). `vault::build_context` memasukkan 3 entri log terakhir ke prompt, jadi agen run berikutnya bisa langsung menuju berkas yang relevan. `pm-report.md` mendapat bagian "Untuk run berikutnya".

### Tata letak dashboard (2026-12-04)

Halaman run dari atas: judul dan baris info (status, mode, repo, ronde, total token, tautan "Hapus run" untuk run selesai) → kotak "butuh kamu" (hanya saat menunggu persetujuan, keputusan, pekerjaan manual, atau run berhenti di tengah) → Tahap (satu nama untuk semua mode; dulu "Estafet" atau "Alur tim") → Isi (tab berkas) → Riwayat kerja → lipatan "Pemakaian token per agen" dan "Ruang tim" (denah kantor, status buka/tutup diingat browser).

- Merah hanya untuk run yang belum selesai dan menunggu kamu. "perlu dicek" dan "terblokir" (tahap sudah `done`) memakai tinta biasa dengan titik.
- Tab yang terbuka saat memilih run: Rencana kalau menunggu persetujuan; Laporan PM, lalu Ringkasan, lalu Review kalau run selesai; Review atau Rencana saat berjalan. Laporan PM dan Ringkasan ada di depan daftar tab.
- Kotak persetujuan punya tombol "Baca rencana" yang membuka tab Rencana dan menggulir ke sana.
- "Serah terima antar-AI" dan "Urutan kerja" digabung jadi "Riwayat kerja": tiap langkah bernomor jadi kepala (status, durasi, jam), lalu kejadiannya (agen mulai bekerja, hasil dengan verdict, ringkasan, durasi, token, verifikasi, pesan tim).
- Link `#run=<id>` dan reload membuka run yang sama (sebelumnya selalu kembali ke run terbaru).
- Tahap tampil sebagai stepper: bulatan per tahap dihubungkan garis (✓ selesai, bulatan beraksen = tahap sekarang dan berdenyut kalau berjalan, "!" kalau berhenti, putus-putus "–" = dilewati, kosong = menunggu). Di bawah 700px lebar bagian, stepper jadi daftar tegak.
- Klik tahap untuk panel penjelasan: apa yang dikerjakan di tahap itu, siapa (agen, model, durasi), alasan kalau dilewati, dan tombol ke berkas hasilnya. Saat run berjalan, panel otomatis menjelaskan tahap yang sedang jalan. Klik tahap yang sama lagi untuk menutup.
- "Dilewati": tahap yang dikerjakan AI tapi tidak punya langkah bernomor maupun berkas hasil (mis. Arsitek hanya dipanggil kalau PM menandai API, database, atau lebih dari satu komponen; Desainer hanya kalau ada UI), dan Verifikasi tanpa `verify.log`. Sebelumnya tahap seperti itu tertulis "selesai".
- Di Riwayat kerja, serah terima ke orkestrator yang menunjuk berkas yang sama dengan baris hasil agen disembunyikan (ringkasannya sudah di baris hasil), dan baris "Tahap done" dibuang karena sudah ada baris "Selesai".

### Berkas dashboard dipecah (2026-12-04)

`src/ui/ui.html` (±1700 baris) dipecah jadi `src/ui/web/`: `index.html` berisi markup dengan penanda `{{css}}` dan `{{js}}`, 4 berkas CSS, dan 7 berkas JS. `src/ui/mod.rs` (`assemble`) merangkai CSS jadi satu `<style>` dan JS jadi satu `<script>` dengan urutan tetap di konstanta `CSS` dan `JS`. JS sengaja tetap satu skrip (bukan modul atau tag terpisah) karena fungsi saling dipanggil lintas berkas dan `main.js` harus jalan terakhir. Kalau menambah berkas, daftarkan di konstanta itu. Saat dipecah, JS dan markup terbukti identik byte demi byte dengan versi lama; CSS berisi baris yang sama, dan hanya blok status, tombol, dan reduced motion yang dipindah ke `base.css` (tidak berbagi selektor dengan blok di sekitarnya). Tes `page_assembles_every_part_in_order` menjaga semua bagian masuk dengan urutan benar.

### Peta berkas

| Berkas | Isi |
|---|---|
| `src/main.rs`, `src/cli.rs` | titik masuk, clap, semua subcommand |
| `src/error.rs` | `Status`, `Stop`, kode keluar |
| `src/config.rs`, `src/paths.rs` | baca dan validasi config, tulis lewat `toml_edit`, lokasi berkas |
| `src/schema.rs` | validasi keluaran agen |
| `src/runner.rs`, `src/agents.rs` | proses agen (Tokio), argumen CLI claude/codex/agy, parse keluaran |
| `src/gitutil.rs`, `src/events.rs` | git, sidik jari, state dan event run |
| `src/vault.rs`, `src/vaultcheck.rs` | konteks dan log Second Brain, `tim-ai vault` |
| `src/audit.rs`, `src/contract.rs`, `src/migrations.rs`, `src/skills.rs` | cek tanpa LLM dan katalog skill |
| `src/flow/` | `Run` dan `call_role` dengan semua pagar, tahap rencana, kerja, dan akhir |
| `src/team.rs` | papan tim PM, konsultasi, gelombang penulis paralel, laporan PM |
| `src/ui/` | dashboard Axum; halaman di `web/`: `index.html` (markup), `css/` (base, run, team, form), `js/` (core, runs, office, run-detail, roles, skills, main) |
| `tests/cli.rs`, `tests/flow.rs` | tes biner; `tests/fake_agent.py` dipakai sebagai agen palsu |

### Uji

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Keluaran `tim-ai vault`, `tim-ai audit` (dua repo), dan `tim-ai status` dibandingkan dengan versi Python pada data asli dan hasilnya sama.

### Rollback

Ambil versi Python dari commit `413a8ec`.

## Fase 1: Second Brain

### Struktur vault sekarang

```
Second Brain/
├── Home.md, AGENT-GUIDE.md
├── Inbox/            3 catatan lama
├── Templates/        Proyek.md, Log Bulanan.md
├── _Umum/            Aturan Umum, Skills, Stack/Laravel, Stack/Next.js
└── Projects/<Nama>/  <Nama>.md, - Arsitektur, - Fitur, - Keputusan, - Masalah, - Production, Log/<Nama> - Log YYYY-MM.md
```

Catatan pecahan hanya ada kalau ada isinya. Aturan baca/tulis lengkap ada di `AGENT-GUIDE.md` (satu-satunya sumber aturan).

### File baru

| File | Isi |
|---|---|
| `Second Brain/Home.md` | daftar proyek, status, tujuan |
| `Second Brain/AGENT-GUIDE.md` | urutan baca, tempat menulis, batas baca, frontmatter |
| `Second Brain/Projects/<Nama>/<Nama>.md` (6) | catatan utama, pengganti `_project.md` |
| `Second Brain/Projects/<Nama>/Log/<Nama> - Log YYYY-MM.md` (8) | log dipecah per bulan, isi apa adanya |
| `... - Arsitektur.md` (Bot Pribadi, scan struk) | dipecah dari "Konteks Utama" |
| `... - Fitur.md` (scan struk dari "Konteks Utama"; Bot Pribadi dari `Rencana Fitur.md`) | |
| `... - Keputusan.md` (Kelas 3D, scan struk, TK, vps-keynaffz) | dipecah dari "Keputusan Penting" |
| `... - Production.md` (Kelas 3D, TK) | dari `Production.md` |
| `... - Masalah.md` (TK) | dari `Sisa Audit Keamanan.md` |
| `Second Brain/Templates/Proyek.md`, `Log Bulanan.md` | pengganti `_project.md` dan `_log.md` di Templates |
| `~/Documents/Udinus/Semester 5/tim-ai/` | repo ini (`git init`, belum ada commit) dan file dokumentasi ini |

### File lama yang diubah

| File | Perubahan |
|---|---|
| `~/.claude/hooks/brain-autolog.sh` | deteksi proyek di `Projects/`, path log bulanan, keluar langsung kalau `TIM_AI_RUN=1` |
| `~/.codex/hooks/brain-autolog.sh` | jadi symlink ke hook di atas (belum terpasang di `~/.codex/hooks.json`, tidak diubah) |
| `~/.claude/commands/start.md`, `done.md`, `capture.md`, `brain-init.md`, `brain-add-repo.md`, `brain-weekly.md` | path dan cara deteksi mengikuti struktur baru. `~/.codex/prompts/*` adalah symlink ke file ini |
| `~/.claude/commands/fitur.md` | dua baris tentang membaca vault |
| `~/.claude/agents/planner.md`, `~/.codex/agents/planner.toml` | teks cara membaca vault |
| `~/.claude/CLAUDE.md` | bagian Second Brain diganti pointer ke `AGENT-GUIDE.md` |
| `~/AGENTS.md` | jadi symlink ke `~/.claude/CLAUDE.md` (sebelumnya salinan dengan path `~/.Codex` yang salah) |
| `~/.codex/AGENTS.md` | hanya bagian Second Brain diganti pointer yang sama; bagian lain tidak diubah |
| `bot-pribadi/src/jejak-kumpul.ts`, `jejak-kumpul.test.ts`, `README.md` | job jejak kerja membaca `Projects/<Nama>/Log/<Nama> - Log YYYY-MM.md` (sebelumnya `<Nama>/_log.md`, akan gagal diam-diam) |
| `Second Brain/Projects/TK Tarbiyathul Athfal 8/TK Tarbiyathul Athfal 8.md` | `TK_TA8_BE` ditambahkan ke `code_paths` |

### Dihapus dari vault

`Tanpa judul.canvas` dan `Tanpa judul 1.canvas` (isinya `{}`), dan semua `_project.md` / `_log.md` / `Production.md` / `Rencana Fitur.md` / `Sisa Audit Keamanan.md` di lokasi lama (isinya pindah, lihat tabel di atas). Semua masih ada di backup.

### Perubahan isi yang disengaja (selain pemindahan)

- Frontmatter `project`, `type`, `updated` ditambahkan ke semua catatan.
- Bagian "Status sekarang" dan tabel "Kalau butuh X, baca Y" ditulis baru di tiap catatan utama.
- Cabang kerja FE LMS Bengkod diperbarui: `alumni-role-alumni` (dulu `revisi/ui-kursus`), nilai lama dipertahankan di kalimat yang sama.
- Baris "detail lengkap di `_log.md`" di Production TK menjadi link ke log November 2026.
- Baris "Terhubung" yang menunjuk catatan milik proyek sendiri (Production, Rencana Fitur, Sisa Audit Keamanan) pindah ke tabel "Kalau butuh X, baca Y".
- Komentar petunjuk format di tiap `_log.md` hanya ada di `Templates/Log Bulanan.md`.

### Verifikasi

- 1362 baris bermakna di vault lama: 0 hilang di vault baru (cek otomatis, tidak termasuk heading dan komentar template).
- 44 entri log lama = 44 entri log baru. 91 wikilink, 0 rusak, 0 nama berkas kembar, semua catatan punya `project`, `type`, `updated`.
- Hook diuji dengan HOME sementara: repo terdaftar terdeteksi (Kelas 3D), repo tak terdaftar diam, `TIM_AI_RUN=1` diam.
- Deteksi `/start` dan `/done` diuji di 5 repo contoh, `/brain-init` disimulasikan di salinan vault.
- `bot-pribadi`: `npm run check` bersih, `node --test src/jejak-kumpul.test.ts` 2 lulus (Node 24), dan dicoba ke vault asli (tanggal 2026-11-29 dan 2026-11-19 menemukan log yang benar).
- Tidak ada commit dan tidak ada push.

### Rollback

Backup vault: `~/Documents/Second Brain.backup-2026-11-30` (identik, hash cocok). Salinan file config sebelum diubah: `~/Documents/Second Brain.backup-2026-11-30/_config-backup/` (path asli dipertahankan di bawah folder itu).

```bash
cd "$HOME/Documents"
rm -rf "Second Brain/Projects" "Second Brain/Home.md" "Second Brain/AGENT-GUIDE.md" "Second Brain/Templates" "Second Brain/_Umum" "Second Brain/Inbox"
cp -a "Second Brain.backup-2026-11-30/." "Second Brain/" && rm -rf "Second Brain/_config-backup"
rm -f "$HOME/AGENTS.md" "$HOME/.codex/hooks/brain-autolog.sh"
cp -a "Second Brain.backup-2026-11-30/_config-backup/." "$HOME/"
```

Dua `rm -f` itu wajib dijalankan dulu: keduanya symlink sekarang, dan `cp` ke symlink menimpa file tujuannya (hook dan `CLAUDE.md` Claude).

## Fase 2: orkestrasi tim-ai

Satu perintah dari folder repo menjalankan: rencana, kode, verifikasi, review, perbaikan (maksimal 2 ronde), ringkasan ke log vault. Alur diatur skrip Python (stdlib), bukan LLM.

### Cara pakai

```bash
tim-ai run "deskripsi fitur"         # alur penuh, termasuk koordinasi PM jika diaktifkan
tim-ai plan "deskripsi fitur"       # hanya rencana
tim-ai review                       # review perubahan yang belum di-commit (boleh tree kotor)
tim-ai resume <id> [--agent peran=agen] [--note "jawaban"]   # lanjut setelah berhenti; --agent menukar agen; --note menjawab pertanyaan implementer (wajib diikuti)
# semua perintah run/plan/review/resume juga menerima --model peran=model (model agen utama peran itu), mis. --model implementer=opus
tim-ai status [id]
tim-ai ui [--port 8765]             # dashboard lokal http://127.0.0.1:8765: mulai tugas, setujui/lanjutkan/batalkan run, pantau run, kelola peran dan model
# saat run berjalan: baris "sedang ..." dengan agen, model, dan jam berjalan, jalur estafet per tahap, dan buku serah terima. Tanpa animasi; ada tombol Tema (terang/gelap).
tim-ai doctor                       # cek login tiga CLI, env yang dibuang, file instruksi repo
tim-ai vault                        # cek struktur vault Second Brain (link, frontmatter, code_paths, ukuran)
```

Di Claude Code: `/tim <fitur>` memanggil skrip yang sama di background.

Kode keluar: 0 selesai, 2 ditolak (tree kotor), 3 menunggu pekerjaan manual, 4 menunggu keputusan (agen gagal), 5 dihentikan (agen baca-saja mengubah repo), 6 butuh perhatian (revisi habis atau diblokir), 10 menunggu persetujuan rencana.

### Peran dan config

Satu file: `~/Documents/Udinus/Semester 5/tim-ai/config.toml` (override: env `TIM_AI_CONFIG`). Berisi peran (agen, urutan cadangan, timeout, dan model serta effort per agen di tabel `[roles.<peran>.models]` dan `[roles.<peran>.efforts]`, supaya agen cadangan tidak menerima nama model agen lain), jumlah ronde, perintah verifikasi per repo, dan daftar env yang dibuang.

| Peran | Default | Cadangan | Akses |
|---|---|---|---|
| planner | `codex exec -s read-only`, `gpt-6.2-sol` high | claude (opus), manual | baca saja |
| kritikus | `claude -p` baca-saja, `opus` high | codex, manual | baca saja |
| implementer | `agy -p --mode accept-edits --sandbox`, `gemini-4-hydrogen-high` | tidak ada: berhenti dan tanya | tulis di repo |
| penengah | `claude -p` baca-saja, `sonnet` low | tidak ada | baca saja |
| reviewer | `codex exec -s read-only`, `gpt-6.2-sol` medium | claude (sonnet), manual | baca saja |
| auditor | `claude -p` baca-saja, `opus` high | codex, manual | baca saja |
| perbaikan | `claude -p` allowlist sempit, `opus` medium | tidak ada | tulis di repo (hanya temuan audit) |

Tabel ini = `config.toml` per 2026-12-01 (alur Fase 3 di bawah). Tabel sebelumnya (planner agy, implementer claude, reviewer codex) masih bisa dipakai dengan mengubah config.

Peran tambahan (mis. `keamanan`): dibuat, diubah, dan dihapus dari halaman "Peran & model" di dashboard, atau ditulis langsung sebagai `[roles.<nama>]` dengan `agent`, `fallback`, `focus`, `timeout`, opsional `label`, `models`, `efforts`. Nama: huruf kecil, angka, garis bawah. Peran tambahan selalu bekerja sebagai reviewer kedua: baca-saja, memakai `prompts/reviewer.md` ditambah teks `focus`, jalan sesudah reviewer utama di tahap review. Temuannya digabung ke `review.json` dengan awalan `[nama]` dan verdict diambil yang terberat (blocked > revise > approve), jadi temuan serius ikut memicu ronde revisi. Perubahan config berlaku untuk run berikutnya; run yang sudah dimulai memakai urutan agen saat itu. Menyimpan dari dashboard menulis ulang `config.toml` (komentar di file hilang). Model dan effort dibatasi ke huruf, angka, dan `._:/[]-`. Di form, pilihan model diambil dari CLI agen (`GET /api/models`, disimpan selama `tim-ai ui` hidup; restart untuk memuat ulang): codex dari `codex debug models` (hanya yang `visibility: list`, beserta effort yang didukung tiap model), agy dari `agy models`, claude dari alias di `claude --help` (fable, opus, sonnet, haiku) karena CLI Claude tidak punya perintah daftar model. Server menolak model yang tidak ada di daftar agennya atau effort yang tidak didukung model itu, kecuali nilai lama yang sudah tersimpan.

Menjalankan dari dashboard: tombol "Tugas baru" (pilih repo dari `[projects]` di config dan repo yang pernah dijalankan, atau ketik path; mode Kerjakan, Rencana saja, atau Review; perintah verifikasi per run, terisi dari config; centang "Setujui rencana otomatis" sama dengan `--auto`). Server menjalankan `python -m tim_ai.cli` sebagai proses terpisah (tetap jalan walau `tim-ai ui` dimatikan; keluarannya di `~/.local/state/tim-ai/ui-launch.log`). Tanpa centang otomatis, run berhenti di `waiting_approval` dan dashboard menampilkan tombol "Setujui rencana" dan "Batalkan". Run yang berhenti (menunggu keputusan, manual, galat, atau proses mati tanpa catatan) punya tombol "Lanjutkan" (= `tim-ai resume <id>`) dan "Batalkan". `resume` sekarang selalu mencoba ulang semua agen di urutan (daftar agen gagal dikosongkan), jadi bisa dipakai lagi setelah limit pulih. Batalkan hanya untuk run yang tidak sedang berjalan.

Kritik rencana (tahap `critique`, sesudah `plan`, sebelum `approve`; juga di mode `plan`): peran tambahan dengan `kind = "critic"` membaca draf rencana (`plan-draft-rN.json`) dan menjawab sesuai `schemas/critique.json` (`verdict` ok/revise, `summary`, `points`) memakai `prompts/critic.md` ditambah teks `focus`. Semua kritikus jalan bersamaan. Kalau ada yang `revise`, planner dipanggil lagi (`planner-r1`) dengan draf dan kritik gabungan (`critique-rN.json`, terbaru di `critique.json`) lalu menulis rencana final ke `plan.json`. Jumlah putaran: `plan_rounds` (bawaan 1, 0 mematikan, maksimal 3). Tanpa kritikus, tahap ini langsung lewat. Peran bawaan `kritikus`: codex, cadangan agy lalu manual.

Review bersamaan: reviewer utama dan semua peran tambahan `kind = "reviewer"` (bawaan untuk peran tambahan lama) dipanggil bersamaan dalam satu ronde, lalu temuannya digabung dan verdict diambil yang terberat. Batas perbaikan kode tetap `max_rounds` (0-5). Kedua batas bisa diubah di kartu "Batas putaran" halaman Peran & model (`POST /api/settings`). Penulisan state dan event dari panggilan bersamaan dijaga kunci di dalam proses.

`writer_only` di `config.toml` (sekarang kosong): agen di daftar ini hanya boleh dipakai peran penulis (implementer dan perbaikan). Config menolak kalau agen itu dipasang di peran baca-saja. Sebelum 2026-12-01 isinya `["claude"]`; dikosongkan karena Claude kini jadi kritikus, penengah, dan auditor.

Agen `manual`: orkestrator berhenti (exit 3), mencetak path prompt dan path file output di `runs/<id>/manual/`, kamu mengerjakannya di aplikasi desktop (misalnya Antigravity), lalu `tim-ai resume <id>`. File divalidasi schema dulu.

### Folder run

`<repo>/.tim-ai/runs/<id>/` (otomatis masuk `.git/info/exclude`): `context.md`, `plan.json`, `implement.json` (+ `-rN`), `verify.log`, `diff.patch` (termasuk file baru), `review.json` (+ `-rN`), `summary.md`, `state.json`, `events.jsonl` (sumber dashboard), `prompts/`, `agents/`, `manual/`. Run didaftarkan di `~/.local/state/tim-ai/runs.jsonl`.

### Keandalan dan keamanan (diuji)

- Pemakaian: tiap hasil agen mencatat token masuk/keluar yang dilaporkan CLI-nya (claude dan agy; codex tidak melaporkan) dan biaya setara API untuk claude. Ditotal per agen di `state.json` (`usage`), ditampilkan di dashboard dan ringkasan. Ini bukan sisa kuota langganan.
- Hanya satu agen menulis pada satu waktu: kunci `flock` per repo, dan hanya implementer yang punya akses tulis.
- Peran baca-saja dijaga dua lapis: izin CLI dan sidik jari `git status`/`diff` sebelum dan sesudah. Berubah berarti run dihentikan (exit 5).
- Limit, timeout, belum login, atau perintah tidak ada: planner dan reviewer pindah ke cadangan, implementer berhenti dan menunggu keputusan (`resume --agent implementer=codex`). `state.json` selalu tersimpan.
- Agen yang perintahnya ditolak dua kali (agy headless, keluaran kosong dengan `denied_actions`) dianggap gagal dan peran pindah ke agen cadangan berikutnya, bukan berhenti. Allowlist agy sekarang juga memuat `git rev-parse` dan `git blame`. `git branch` sengaja tidak dimasukkan: allowlist agy mencocokkan awalan perintah, dan `git branch -a -m x y` terbukti mengganti nama branch.
- JSON tidak valid: dicoba ulang sekali dengan pesan galat, lalu berhenti (exit 1). Validasi pakai validator schema buatan sendiri (subset: type, required, properties, additionalProperties, enum, items, minItems, minLength).
- Reviewer bukan penulis kode kalau memungkinkan. Kalau terpaksa sama, ditandai di ringkasan dan dashboard.
- Env proses anak: `TIM_AI_RUN=1` dan `PYTHONDONTWRITEBYTECODE=1` (supaya `__pycache__` dari tes tidak ikut masuk diff); dibuang `ANTHROPIC_*`, `OPENAI_*`, `CODEX_API_KEY`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `CLAUDE_CODE_*`, `CLAUDE_AGENT_SDK_*`, dan sejenisnya, supaya tidak pindah ke tagihan API dan tidak bentrok dengan sesi Claude induk.
- Tanpa `--dangerously-skip-permissions`, `--yolo`, atau `danger-full-access`. Implementer Claude: `--permission-prompts none`, `--setting-sources project,local` (izin vault di settings user tidak ikut), `git commit/push/checkout/reset` dan edit ke vault ditolak, Bash hanya `git diff/status` dan perintah verifikasi.
- Dashboard hanya 127.0.0.1, menolak Host lain, dan membatasi file ke folder run. Yang bisa ditulis hanya peran di `config.toml` (POST/DELETE `/api/roles/<nama>`): wajib `Content-Type: application/json`, `Origin` harus sama dengan Host, body maksimal 64 KB, config divalidasi dulu sebelum menggantikan file lama, dan tabel `[agents]` (perintah yang dijalankan) tidak bisa diubah dari dashboard. Peran inti tidak bisa dihapus.

### Hasil probe CLI (folder sementara, 2026-11-30)

- `claude -p --json-schema`: JSON di field `structured_output` pada amplop `--output-format json`. Tool tulis tidak tersedia pada peran baca-saja, x.txt tidak terbentuk. Login langganan (claude.ai, Pro) dipakai.
- `codex exec -s read-only --output-schema -o file`: JSON di file `-o`. `approval: never`, tulis ditolak. Login ChatGPT dipakai.
- `agy -p`: sebelum login mencetak URL OAuth, menunggu sekitar 60 detik, lalu `status: ERROR`, exit 1, stderr "Authentication required" (terklasifikasi `auth`, planner pindah ke cadangan). Sesudah Key login: `--mode plan --sandbox --output-format json --json-schema` sukses 34 detik, JSON di field `structured_output` (status `SUCCESS`), tidak menulis file.
- FAQ Antigravity: membungkus `agy` di aplikasi pihak ketiga tidak didukung di paket konsumen; headless "untuk scripting langsung dan CI". Dipakai otomatis atas keputusanmu, risikonya di akunmu. Satu baris di config (`agent = "manual"`) mematikannya.

### Uji

- Unit test: `python3 -B -m unittest discover -s tests` (50 tes, CLI tiruan): alur sukses, ronde revisi, revisi habis, blocked, JSON tidak valid (retry sekali, lalu galat), limit dan belum login (fallback), implementer limit lalu `resume --agent implementer=codex`, manual (file tidak valid lalu valid), persetujuan (tanpa terminal, y, dan n yang membatalkan sebelum menulis), kunci run per repo, tree kotor ditolak, agen baca-saja mengubah repo (exit 5), env dibersihkan, mode `plan` dan `review`, validator schema, argumen CLI per peran (tanpa flag bypass), git diff dengan file baru, vault log, API dashboard (termasuk path traversal dan Host asing), peran tambahan yang memicu revisi, tulis-ulang `config.toml` tanpa kehilangan isi, dan API peran (buat, ubah, hapus, daftar model per agen, model atau effort di luar daftar, nama dobel, agen implementer terlarang, nilai model berbahaya, Origin asing, Content-Type salah).
- Uji nyata di repo dummy sementara (satu commit dasar, hanya di repo itu): "tambah fungsi multiply dan satu tes". Hasil: planner `agy` gagal login (60 dtk, kelas `auth`) lalu pindah ke claude; implementer claude (haiku) menulis fungsi dan tes; verifikasi `unittest` lulus; reviewer codex memberi `approve`, 0 temuan; 0 ronde revisi; sekitar 100 detik. Ringkasan ke vault dilewati karena repo dummy tidak terdaftar.
- Uji nyata kedua (konfigurasi baru: agy Hydrogen high, claude Sonnet medium, codex gpt-6.2-sol; repo dummy, fitur "tambah subtract"): selesai, 0 ronde revisi, tanpa jatuh ke cadangan. Percobaan pertama agy gagal: Gemini mencoba menjalankan `python3 -m unittest`, ditolak karena headless tidak bisa meminta izin, lalu berhenti tanpa jawaban (status tetap SUCCESS, `response` kosong, ada `denied_actions`). Perbaikan: allowlist baca-saja per sesi lewat `--settings` (hanya `ls, cat, head, tail, wc, grep, pwd, git status/diff/log/show/ls-files`; tanpa python, find, sed, git commit), prompt planner dan reviewer melarang menjalankan kode, dan keluaran kosong akibat penolakan dicoba ulang sekali dengan petunjuk itu.
- Temuan terbuka soal kuota Claude: pada tugas sepele itu implementer Claude (Sonnet) memakai 5 panggilan API dan melaporkan sekitar 520 ribu token cache-creation dan 850 ribu cache-read (setara API sekitar $1,78). Konteks tumbuh dari sekitar 10 ribu ke sekitar 410 ribu token padahal hasil alat kecil (di bawah 2 ribu karakter). Penyebab ditemukan 2026-12-01 (lihat Fase 3): server MCP connector akun ikut dimuat. Catatan lama bahwa `--strict-mcp-config` "tidak berubah" keliru. Dashboard dan `events.jsonl` sekarang mencatat jumlah giliran dan cache-read supaya bisa dipantau. Belum diketahui seberapa besar ini memakan jatah Claude Pro.
- Uji ronde revisi dan limit (2026-11-30, repo dummy; dilanjutkan dari catatan serah terima Codex): planner dan reviewer memakai agen tiruan, implementer Claude tiruan. Hasil: ronde 0 menulis `divide` tanpa cek pembagi nol, verifikasi lulus, reviewer tiruan `revise` dengan 2 temuan, ronde 1 dimulai, implementer "kena limit", run berhenti dengan kode keluar CLI 4 (`waiting_decision`), `state.json` tersimpan dan `claude` ditandai mati. Lalu `tim-ai resume <id> --agent implementer=codex` dengan **Codex asli** (`codex exec -s workspace-write`, `gpt-6.2-sol`): Codex membaca `review.json` dan `verify.log`, menambah `ValueError` untuk pembagi nol dan dua tes, verifikasi lulus 3 dari 3, review ulang `approve`, status `done` dengan 1 ronde revisi. Ini sekaligus pertama kalinya Codex asli dipakai sebagai penulis kode lewat tim-ai.
- `tim-ai review` asli di `TK_TA8_FE` (2026-11-30, baca-saja): menilai perubahan penyatuan `AGENTS.md`/`CLAUDE.md` yang belum di-commit. Verifikasi lewat orkestrator (`npm run lint` dan `npm run check:slop`, Node 24) lulus; reviewer Codex asli memberi `approve`, 0 temuan, dan jujur mencatat bahwa typecheck dan build tidak ada di log. Isi repo tidak berubah (`git status` dan hash `AGENTS.md`/`CLAUDE.md` sama sebelum dan sesudah); efek sampingnya hanya folder `.tim-ai/` dan satu baris `.tim-ai/` di `.git/info/exclude` repo itu. Catatan: perubahan yang dinilai cuma dokumen, jadi ini belum membuktikan reviewer menemukan bug nyata.
- Belum teruji dengan agen asli: reviewer yang benar-benar meminta revisi (reviewer di uji ini tiruan) dan limit kuota sungguhan (disimulasikan).

### Cek awal Codex (2026-11-30)

- `python3 -B -m unittest discover -s tests`: 38 lulus setelah diulang dengan izin membuka port localhost sementara. Di sandbox, satu tes dashboard gagal saat membuat socket.
- `tim-ai doctor`: Claude (Claude Pro), Codex (ChatGPT), dan Antigravity login. Cek Antigravity perlu diulang di luar sandbox karena `agy models` terblokir.
- `tim-ai vault`: 0 galat, 0 peringatan. Hasil cek dicatat di log tim-ai November 2026.

### File baru

`~/Documents/Udinus/Semester 5/tim-ai/`: `bin/tim-ai`, `config.toml`, `tim_ai/` (`cli.py`, `config.py`, `flow.py`, `agents.py`, `runner.py`, `schemas.py`, `gitutil.py`, `vault.py`, `events.py`, `ui.py`, `ui.html`), `schemas/` (`plan.json`, `implement.json`, `review.json`, `critique.json`), `prompts/` (`planner.md`, `implementer.md`, `reviewer.md`, `critic.md`, `_common.md`), `PROMPT-LANJUT-GPT.md` (prompt serah terima untuk melanjutkan di Codex/GPT), `tests/` (`fake_agent.py`, `helpers.py`, `test_flow.py`, `test_units.py`, `test_vaultcheck.py`), dan `tim_ai/vaultcheck.py`.
Di luar repo: symlink `~/.local/bin/tim-ai`, `~/.claude/commands/tim.md`.

### File lama yang diubah

- `~/.claude/settings.json` dan `~/.codex/hooks.json`: hook SessionStart `jejak-kerja` diawali `[ -n "$TIM_AI_RUN" ] ||` (diam kalau dijalankan orkestrator). Backup di `_config-backup/`.
- `Second Brain/_Umum/Skills.md`: entri `/tim`, dan baris `/start` disesuaikan.
- `AGENTS.md` dan `CLAUDE.md` disatukan di tiga repo (backup di `_config-backup/repo-instruksi/`; yang di-git bisa dibalikkan dengan `git checkout`):
  - `kelas3d/` (bukan repo git): `AGENTS.md` sumber tunggal (peta folder ditambah baris `CLAUDE.md`), `CLAUDE.md` berisi `@AGENTS.md`.
  - `TK_TA8_FE`: `AGENTS.md` tetap memuat blok otomatis Next.js (dikelola `next dev`) lalu aturan kerja yang dipindah dari `CLAUDE.md` (heading diganti, isi sama); `CLAUDE.md` berisi `@AGENTS.md`. Dua berkas modified, belum di-commit.
  - `TK_TA8_BE`: `CLAUDE.md` (tracked) tetap sumbernya, `AGENTS.md` lokal (di-exclude lewat `.git/info/exclude`) jadi symlink ke `CLAUDE.md`. Git bersih, tidak ada yang perlu di-commit.
- Vault: `AGENT-GUIDE.md` ditulis ulang; `Bot Pribadi - Fitur.md` dan "Status sekarang" Bot Pribadi diperbarui sesuai log; `Projects/tim-ai/` (catatan utama, Keputusan, log) dan baris `Home.md` dibuat; `Skills.md` menyebut `tim-ai vault`.

### Rollback Fase 2

```bash
rm -f ~/.local/bin/tim-ai ~/.claude/commands/tim.md
rm -rf ~/Documents/Udinus/Semester 5/tim-ai/.tim-ai ~/.local/state/tim-ai
cp -a "$HOME/Documents/Second Brain.backup-2026-11-30/_config-backup/.claude/settings.json" ~/.claude/settings.json
cp -a "$HOME/Documents/Second Brain.backup-2026-11-30/_config-backup/.codex/hooks.json" ~/.codex/hooks.json
# instruksi repo (tracked: git checkout AGENTS.md CLAUDE.md di TK_TA8_FE)
B="$HOME/Documents/Second Brain.backup-2026-11-30/_config-backup/repo-instruksi"; R="$HOME/Documents/Udinus/Semester 5"
rm -f "$R/TK_TA8_BE/AGENTS.md"; cp -a "$B/TK_TA8_BE/AGENTS.md" "$R/TK_TA8_BE/"; cp -a "$B/kelas3d/." "$R/kelas3d/"; cp -a "$B/TK_TA8_FE/." "$R/TK_TA8_FE/"
```

Untuk membuang seluruh proyek: `rm -rf ~/Documents/Udinus/Semester 5/tim-ai`. Run di repo lain: hapus `<repo>/.tim-ai/`.

## Fase 3: alur baru dan dashboard baru (2026-12-01)

### Penyebab 1 juta token

Bukan bug Claude. `claude -p` memuat semua server MCP connector akun (Figma, Vercel, Notion, Drive, Blender, dan lain-lain) ke tiap giliran. Probe haiku, 1 giliran: flag lama 347.867 token masuk; plus `--strict-mcp-config` 9.116; `--safe-mode` 8.290. Perbaikan: `--strict-mcp-config` di `agents.build()` untuk agen `claude`. Dicek di run nyata: implementer Sonnet 12 giliran memakai sekitar 61 ribu token (sebelumnya 980 ribu), audit Opus sekitar 23 ribu.

### Alur

`plan` (Codex) → `critique` (Claude Opus, kalau `revise` Codex menulis rencana final) → `approve` → `implement` (agy; berhenti dengan `questions` kalau ada pilihan yang tidak diatur rencana, penengah Sonnet low menjawab, implementer dipanggil lagi) → `verify` → `review` (Codex, maksimal `max_rounds` perbaikan) → `audit` (cek otomatis tanpa LLM; auditor Opus hanya kalau perlu; hanya kalau review `approve`) → kalau audit `revise`, peran `perbaikan` (Opus) memperbaiki sendiri, verifikasi dan cek diulang, tanpa review ulang → `summary`. Alur lima tahap ini dimaksudkan untuk tugas besar; tugas kecil dikerjakan di sesi sendiri.

Jenis peran baru di `config.toml` (`kind`): `resolver`, `auditor`, `fixer` (selain `reviewer` dan `critic`). `fixer` dan `implementer` adalah satu-satunya jenis yang boleh menulis; agen yang boleh: claude, codex, agy.

Penengah: `schemas/resolve.json`, `prompts/resolver.md`. Tiap pertanyaan dijawab dengan `decision`: `answered` (ada di rencana, konteks, atau kode), `default` (sepele atau ada preseden di kode; dicatat di ringkasan run), atau `escalate` (keputusan desain; run berhenti `waiting_decision`, kode keluar 4). Jawab dengan `tim-ai resume <id> --note "jawaban"` (atau kolom jawaban di dashboard); catatan disisipkan ke prompt implementer sebagai arahan wajib. Batas tanya-jawab per ronde: `max_questions` (bawaan 3). Implementer dipanggil ulang dengan jawaban di prompt dan diminta mengecek `git status` dan `git diff` dulu; sesi agy tidak dilanjutkan lewat `--conversation`.

Implementer agy: `agy -p --mode accept-edits --sandbox` dengan allowlist `--settings` berisi perintah baca-saja ditambah perintah verifikasi repo. Perintah di luar daftar ditolak otomatis (uji: `git add -A && git commit` ditolak, tidak ada commit). `schemas/implement.json` sekarang punya `questions` (wajib, boleh kosong).

Detail audit di bagian berikutnya (Audit deterministik).

### Dashboard

`tim_ai/ui.html` ditulis ulang: gaya buku jaga (kertas hangat dan tinta, judul serif, data mono, satu aksen oranye bata hanya untuk "butuh kamu" dan kegagalan), tanpa kartu dan tanpa animasi, jalur estafet per tahap, buku serah terima, tabel pemakaian, tombol Tema terang/gelap. Kolom jawaban muncul saat run `waiting_decision`. Arah desain dan alasan ada di komentar CSS paling atas. Referensi: halaman run GitHub Actions, timeline Langfuse, prinsip refresh Linear (tanpa meniru tampilannya). Diperiksa: skrip JS lolos `node --check` dan dirender dengan DOM palsu terhadap 10 run nyata tanpa galat; kontras semua pasangan warna di dua tema di atas 4,5:1. Belum dilihat di browser (aturan: Key yang cek tampilan).

### Uji banding implementer (1 tugas, repo sementara, 2026-12-01)

Tugas "tambah rata_rata(daftar) beserta tes, tangani daftar kosong", alur penuh, `--auto`. Rencana tiap run ditulis ulang Codex, jadi bukan perbandingan murni.
- agy `gemini-4-hydrogen-high`: 27 dtk, 23 ribu token masuk, tanpa pertanyaan, review dan audit `approve`, 5 tes lulus.
- Sonnet low: 17 dtk, 61 ribu token masuk (12 giliran). Rencananya menyisakan perilaku daftar kosong sebagai risiko, jadi implementer bertanya, penengah `escalate` (rencana belum memutuskan), run berhenti (kode 4). Sesudah `resume --note`, review dan audit `approve`, 6 tes lulus. Prompt penengah lalu dilonggarkan: preseden di kode (seperti `ValueError` di `bagi`) boleh jadi `default`.
- Kode akhir kedua run setara. Satu sampel belum cukup untuk memutuskan penulis terbaik; agy tetap bawaan sesuai pilihan Key.

### Uji lebih dalam dengan agen asli (2026-12-01, repo sementara, rencana ditulis manual supaya terkendali)

- Penengah `default`: rencana membiarkan perilaku `median([])` terbuka; agy bertanya, Sonnet memutuskan `ValueError` dengan dasar preseden `rata_rata` (file dan baris disebut), agy lanjut, dicatat sebagai keputusan di ringkasan.
- Penengah `escalate`: rencana menulis "jangan diputuskan implementer" untuk median daftar genap; Sonnet menolak memutuskan dua kali berturut-turut (run berhenti kode 4), `resume --note` dengan agy lanjut.
- Audit `revise` lalu perbaikan Opus (dua kali): auditor menemukan tes median yang tidak bisa membedakan median dari rata-rata (major), dan fungsi tanpa type hints sesuai kebijakan di `focus` auditor; Opus memperbaiki, verifikasi diulang lulus, status `done`. Satu temuan auditor salah menyebut nomor baris; Opus mengoreksinya di laporannya.
- Agy menolak instruksi rencana yang melanggar Aturan Umum (komentar di setiap baris); reviewer dan auditor menyetujui penyimpangan itu.
- Kelemahan ketemu dan diperbaiki: reviewer menolak (`blocked`) kode yang sudah mengikuti jawaban pemilik karena rencana masih menulis pilihan itu terbuka. Sekarang jawaban pemilik dan keputusan penengah ditulis ke `decisions.md` (juga tab Keputusan di dashboard) dan dibaca implementer, reviewer, auditor, dan perbaikan; keputusan menang atas bagian rencana yang bertentangan. Diulang dengan agen asli: review dan audit `approve`.
- Belum diuji dengan agen asli: audit `blocked`, ronde revisi review dengan agy sebagai penulis, dan limit agy.


## Audit deterministik (2026-12-01)

Audit = pemeriksaan kesesuaian terhadap kriteria tertulis, dengan bukti, bukan review kedua. Alasan: alat standar tiap framework lebih bisa diulang dan murah dibanding LLM yang membaca diff; LLM dipakai sempit.

**Tahap `audit`** (`tim_ai/audit.py`, `flow.stage_audit`; hanya kalau review `approve`):
1. Cek universal (Python): verifikasi lulus; perubahan sesuai `affected_files` rencana; kode berubah disertai tes; tidak ada secret di baris yang ditambah (kunci privat, AWS, token GitHub/Slack, `sk-`, `password = "..."`, berkas `.env`); dependency atau lockfile berubah; ukuran diff.
2. Cek stack: perintah `audit:` dari catatan stack di vault dan `[projects."<repo>"] audit = [...]` di config. Status: lulus, GAGAL, perlu dilihat, masalah lama, dilewati (alat atau script tidak ada).
3. Baseline: sebelum implementasi ronde 0, perintah audit dijalankan sekali (`audit-baseline.json`). Kegagalan yang keluarannya tidak menambah baris baru dicap "masalah lama" dan tidak menggagalkan run; hanya baris baru yang dihitung gagal.
4. Laporan: `audit.json` (checks, criteria, findings) dan `audit-report.md` (tabel cek dan bukti; tab Audit di dashboard).
5. LLM sempit (`audit_llm` di config): `auto` (bawaan) memanggil auditor hanya kalau ada cek GAGAL atau perlu dilihat, `always` selalu, `never` tidak. Auditor menerima laporan, bukan seluruh kode: memetakan `done_criteria` rencana ke bukti (`met`/`unmet`/`unclear`) dan menafsirkan cek yang bermasalah (`schemas/audit.json`). Cek GAGAL otomatis jadi temuan major.
6. Kalau verdict `revise` dan ada peran `perbaikan`: Opus memperbaiki (boleh menjalankan perintah verifikasi dan audit), verifikasi dan semua cek diulang (`checks_after`), tanpa review ulang. Tanpa peran itu, run berhenti `needs_attention`.

**Catatan stack di Second Brain = cara menambah standar tanpa mengubah kode.** `_Umum/Stack/<Nama>.md` boleh memuat blok ```` ```tim-ai ```` berisi `detect:` (glob di root repo, salah satu cukup), `unless:`, `verify:` (verifikasi bawaan kalau `config.toml` tidak punya untuk repo itu), dan `audit:`. Kalau `detect` cocok, isi catatan (tanpa bagian mesin) dimuat ke konteks semua agen di run itu, dan cek-nya jalan. Sudah ada: Laravel (`composer.json`), Next.js (`next.config.*`), Node (`package.json` tanpa Next). Perintah yang alatnya tidak ada dilewati, bukan gagal.

**`tim-ai audit [--repo .]`**: menjalankan cek universal dan stack di repo sekarang tanpa LLM dan tanpa run; kode keluar 1 kalau ada yang GAGAL.

Konfigurasi: `audit_llm = "auto|always|never"`, `audit_timeout = 600` (detik per perintah).

**Hasil awal pada repo Key (2026-12-01, hanya baca):** `tim-ai audit` di `TK_TA8_BE` menemukan 14 advisory `composer audit` (laravel/framework dan paket symfony/*). `npm audit --omit=dev` di `TK_TA8_FE`: 17 kerentanan (1 critical, 8 high, 8 moderate). `bot-pribadi` dan `kelas3d-web`: 0. Belum ada yang diperbaiki; itu pekerjaan tersendiri.

**Uji:** 74 unit test (termasuk baseline lama vs baru, secret terdeteksi lalu diperbaiki Opus, LLM tidak dipanggil kalau cek bersih, blok stack tidak bocor ke konteks agen). Run nyata di repo sementara dengan catatan stack uji: cek stack jalan, `pyflakes` yang tidak terpasang tadinya terbaca "masalah lama" dan sekarang "dilewati". Satu bug ketemu lewat run nyata dan diperbaiki: blok `tim-ai` ikut masuk ke konteks, jadi reviewer mengira cek audit wajib dicatat di verify.log; sekarang bagian mesin dibuang dari konteks. Belum diuji dengan agen asli: auditor LLM pada skema baru (hanya agen tiruan) dan `npm run build` di Next.js (sengaja tidak dijalankan di repo FE Key karena menimpa `.next`).

### Pemeriksaan keamanan oleh AI (2026-12-01)

Melengkapi cek otomatis: mencari celah di kode BARU yang tidak bisa ditemukan program (hak akses, injeksi, data sensitif). Syarat dari Key: yang otomatis harus hemat token, yang lengkap dijalankan Key sendiri.

- **Otomatis (hemat):** peran `keamanan` (`kind = "security"`, bawaan Claude Sonnet medium, cadangan codex medium). Jalan di tahap `audit` setelah cek otomatis, **hanya kalau perubahan menyentuh area sensitif** (`audit.sensitive`: nama berkas seperti auth, login, middleware, controller, route, upload, migration, config, docker, deploy, atau pola kode seperti query SQL mentah, `innerHTML`, `eval`, `exec`, `redirect`, input pengguna langsung, cookie, hash kata sandi). Tanpa area sensitif: tidak dipanggil, 0 token. Prompt `prompts/security.md` berisi daftar periksa singkat (tujuh poin) dan menyuruh membaca diff dulu; panduan skill TIDAK dimuat. Hasil uji: 19 ribu token masuk untuk satu pemeriksaan.
- **Auditor umum** (`auditor`) sekarang hanya dipanggil kalau ada cek GAGAL (bukan lagi saat "perlu dilihat"), supaya tidak dobel.
- **Lengkap (jalankan sendiri):** `tim-ai audit --ai --lengkap` memuat skill `security-audit` penuh (dibaca dari `[skills] security` di `config.toml`, bawaan `~/.claude/skills/security-audit/SKILL.md`, sekitar 22 KB) dan memakai Opus high atas perubahan yang belum di-commit. `tim-ai audit --ai` tanpa `--lengkap` memakai model hemat dari config. Keduanya membuat run bermode `audit` (verify, audit, summary), tidak pernah memperbaiki kode.
- **Aturan temuan:** `blocker` (celah yang menyangkut data atau akses) membuat run `blocked` dan dikembalikan ke Key, tidak diperbaiki otomatis. `major` dan `minor` boleh diperbaiki peran `perbaikan`.
- **Config:** `security_ai = "auto|always|never"` (global) dan `[projects."<repo>"] security_ai = ...` (per repo, untuk prototype atau tugas kelas yang dikecualikan Aturan Umum).
- **Uji nyata** (repo sementara, rencana sengaja memakai f-string untuk query SQL): reviewer Codex menangkap injeksi di ronde 0, agy memperbaiki dengan query berparameter, lalu pemeriksa keamanan Sonnet menyetujui dan mencatat apa yang belum bisa dinilai (hak akses pemanggil). Belum diuji dengan agen asli: mode `--lengkap`, dan skenario di mana pemeriksa keamanan sendiri menemukan celah yang lolos dari review. Tampilan tab Audit untuk bagian keamanan baru dicek sintaksnya saja, belum dirender.
- 82 unit test lulus.

### Perbaikan setelah run nyata BK-07 repo alumni (2026-12-01)

- Penolakan perintah agy: tiap ronde implementer ditolak satu kali (perintah di luar allowlist, dugaan `npm run format:check` dan `npm run build` yang disebut rencana), lalu retry berhasil. Perbaikan: `agents.denied_message` mencantumkan isi `denied_actions` (maks 200 karakter) di event `retry` dan `agent_fail`, dan petunjuk retry dibedakan: peran baca-saja ("cukup baca file") dan peran penulis ("jangan ulangi perintah itu, hanya verifikasi dan git baca-saja, cek `git status`, lanjutkan"). `prompts/implementer.md` kini menyebut bahwa hanya perintah verifikasi dan git baca-saja yang boleh dan mengabaikan perintah lain di rencana.
- Verify repo alumni di `config.toml` ditambah `npx prettier --check src e2e` dan `npm run build` (bukan `npm run format:check`, karena `prettier --check .` ikut membaca folder `.tim-ai/` yang tidak ter-ignore dan selalu gagal). Perintah verify otomatis masuk allowlist agy.
- `alumni-aturan.sh`: variabel `ATURAN` untuk prompt tiket repo alumni (`source` lalu pakai `$ATURAN`).
- Run BK-07 berakhir `needs_attention` (2 ronde revisi, 11 temuan terakhir); kode diperbaiki manual di sesi Claude. Waktu: sekitar 2 jam; tiap ronde agy `high` sekitar 25 menit.
- Test: 84 unit test lulus (2 baru untuk pesan denied).

### Akar masalah "JSON tidak valid" pada agy (2026-12-01)

- Penyebab terbukti (log `~/.gemini/antigravity-cli/log/cli-*.log` dan probe langsung): di mode print agy tidak bisa meminta izin. Begitu ia mencoba perintah di luar allowlist (bukan hanya baca-saja: contoh `npm run format:check`, yang disebut review dan rencana), konfirmasi "soft-denied" dan seluruh giliran dibatalkan (`CancelCascadeInvocation`), sehingga tidak ada keluaran sama sekali (`status: SUCCESS`, `response: ""`). tim-ai menafsirkannya sebagai JSON tidak valid dan mengulang; retry berhasil karena memulai sesi baru. Kejadian di BK-07 (3 ronde) dan BK-09 (ronde 1) sama.
- Perbaikan: (1) config proyek bisa punya `allow = [...]`: perintah tambahan yang masuk allowlist agen penulis tanpa ikut dijalankan orkestrator sebagai verifikasi (`config.allow_commands`). Repo alumni: `npm run format:check`, `npx prettier --write src e2e`, `npx vitest`, `npx tsc`, `npx eslint`. (2) agy dijalankan dengan `--log-file <run>/agents/<nama>.out.json.agy.log`; saat ditolak, `agents.denied_command` membaca perintah yang ditolak dari log itu dan memasukkannya ke pesan retry dan event (`display_name: Bash` saja tidak cukup). (3) Petunjuk retry dibedakan untuk peran baca-saja dan penulis.
- Test: 87 unit test lulus (5 baru). Probe nyata di folder sementara: tanpa aturan izin agy berhenti dengan pesan auto-denied; dengan `command(npm run format:check)` agy menjalankan perintah dan menjawab JSON valid. `denied_command` diuji pada log probe dan log BK-09 nyata: keduanya `npm run format:check`.

### Konflik --model dan --effort pada agy (2026-12-01)

- Gejala: implementer agy gagal seketika dengan `invalid model selection (--model "gemini-4-neon-high" --effort "medium"): ... conflicts with --effort=medium`, lalu run jatuh ke Claude. Penyebab: di agy effort sudah menjadi akhiran nama model (`-low|-medium|-high|-xhigh`), dan config (disimpan dari dashboard) memuat model `gemini-4-neon-high` sekaligus effort `medium`.
- Perbaikan: `agents.model_has_effort`; `build()` untuk agy tidak lagi menambah `--effort` kalau nama model sudah memuat effort (config lama yang bentrok tetap jalan, memakai effort dari nama model), dan katalog dashboard menawarkan effort kosong untuk model seperti itu (hanya "bawaan"). Model tanpa akhiran (mis. `gemini-pro-orchestrator`) tetap menerima `--effort`. Untuk menurunkan effort agy, ganti nama modelnya.
- Config Key disesuaikan: implementer agy `gemini-4-neon-medium`, tanpa effort agy terpisah. Test: 89 unit test lulus (2 baru); probe agy nyata: argumen lama ditolak dengan pesan itu, argumen baru `--model gemini-4-neon-medium` sukses.


## Perbaikan setelah analisis ECC dan uji alat jadi (2026-12-01)

Dasar: bandingan dengan repo `affaan-m/ECC` dan uji `codegraph`, `skylos`, `openqodex` di folder sementara terisolasi (paket diunduh atas izin Key, semua folder uji dihapus sesudahnya).

### Hasil uji alat (13 cacat ditanam di TypeScript, PHP, Python)

- **skylos 5.8.0** (tanpa token, 2 sampai 3 detik, tanpa jejak di repo): menangkap 11 dari 13 (secret, `eval`, `innerHTML`, SQL injection PHP, impor nama yang tidak diekspor, paket palsu, `@ts-ignore`, `any`, kode baru tanpa pemanggil, tes di-skip, assertion dilemahkan). Lolos: password hardcoded di PHP (tertangkap cek secret tim-ai) dan kode yang menyesuaikan diri dengan tes. Cek paket palsu menanyakan nama paket ke PyPI. `skylos done` selalu keluar 1 ("UNFINISHED") untuk runner tes non-pytest tanpa JUnit, jadi tidak dipakai langsung.
- **CodeGraph 1.6.7**: benar untuk pemanggil langsung dan tes terdampak, tapi untuk interface DI di PHP `callers StripeGateway::charge` = "no callers" dan `impact` tidak mencapai `OrderController::store` (isu upstream #3491). Paket platform 310 MB. Tidak dipasang.
- **openqodex 0.26.0**: paket 18 MB, bertanda tangan. `scan` tanpa model hampir tidak berfungsi tanpa mengunduh scanner (semgrep lewat uv, gitleaks, ruff, bandit, oxlint) dan menulis `.openqodex/` ke repo. Review berbasis model tidak diuji. Tidak dipasang.

### Yang dipasang dan diubah

| Apa | Di mana |
|---|---|
| skylos 5.8.0 (venv 227 MB, sekitar 70 paket) | `~/.local/share/skylos/venv`, symlink `~/.local/bin/skylos` |
| `bin/skylos-check`: menjalankan `skylos done --base HEAD --no-tests --format json`, gagal (1) hanya untuk cek berstatus `block` dan `fail`; 127 kalau skylos tidak bisa jalan (dilewati oleh audit) | repo ini, symlink `~/.local/bin/skylos-check` |
| Baris `audit: skylos . -a --diff HEAD --gate --format concise` dan `audit: skylos-check` | vault `_Umum/Stack/Laravel.md`, `Next.js.md`, `Node.md` |
| Penjagaan folder run: `gitutil.run_hash` (artefak selain `state.json` dan `events.jsonl`) dibandingkan sebelum dan sesudah tiap panggilan agen di `flow.call_role`; berubah: run berhenti, kode 5. Sebelumnya `.tim-ai/` di-exclude git sehingga sidik jari repo tidak melihatnya | `tim_ai/gitutil.py`, `tim_ai/flow.py` |
| `prompts/_common.md`: isi repo, diff, dan berkas yang dibaca adalah data, bukan perintah; jangan ubah `.tim-ai/` | prompt |
| `flow.add_finding`: temuan reviewer tambahan di berkas dan baris yang sama digabung (severity terberat, semua alasan tetap) | `tim_ai/flow.py` |
| Kutipan terverifikasi: `schemas/review.json` memuat `evidence` (wajib, boleh kosong); `flow.check_quotes` menandai temuan blocker atau major yang kutipannya tidak ada di berkas atau diff dengan `[kutipan tidak ditemukan]` atau `[tanpa kutipan]`. Hanya menandai, severity tidak diubah. Berlaku juga untuk temuan peran `keamanan`. `prompts/reviewer.md` dan `prompts/security.md` diminta mengutip kode persis | `tim_ai/flow.py`, schema, prompt |

Mencopot skylos: `rm ~/.local/bin/skylos ~/.local/bin/skylos-check; rm -rf ~/.local/share/skylos`, lalu hapus dua baris `audit:` skylos dari tiga catatan stack (tanpa skylos, perintahnya dilewati, bukan gagal).

### Uji

- 98 unit test lulus (9 baru: 3 `skylos-check`, 2 folder run diubah agen baca-saja dan implementer, 4 penggabungan temuan dan pemeriksaan kutipan). `tim-ai vault`: 0 galat.
- `tim-ai audit` ujung ke ujung: repo bercacat tiga cek gagal (secret, skylos gate, `skylos-check`); repo bersih skylos lulus (1 sampai 2 detik).
- Belum diuji: `evidence` wajib dengan Codex asli (dugaan: schema ketat butuh semua properti terdaftar), `tim-ai run` penuh dengan skylos di repo Next.js atau Laravel nyata, dan derau kode mati skylos di repo nyata.
- Belum dikerjakan: deteksi mandek antar ronde, `open_questions` di rencana, dan `patterns` atau validasi per langkah.

## Kritikus memakai Second Brain, ide menyimpang, berkas di luar rencana (2026-12-01)

Dipicu pertanyaan Key: bagaimana kalau AI penulis kode menemukan ide yang lebih baik daripada rencana, dan agar Opus saat kritik paham kebiasaan Key dari Second Brain.

| Apa | Di mana |
|---|---|
| Bagian `# Pintu masuk` di `AGENT-GUIDE.md` vault (tabel: kalau mau X, pakai skill Y, baca Z) dan `_Umum/Skills.md` ikut ke `context.md` semua agen. `vault.guide_section` mengambil satu bagian `# <judul>` dari AGENT-GUIDE | `tim_ai/vault.py` |
| Log di konteks dipotong dari awal (yang terbaru dipertahankan). Sebelumnya `_cap` membuang ujung, jadi entri terbaru hilang kalau tiga entri terakhir lebih dari 6000 karakter | `tim_ai/vault.py` |
| `prompts/critic.md`: bandingkan dengan kalimat fitur, cocokkan dengan Pintu masuk, Aturan Umum, Keputusan, Jebakan stack, dan Log. Pelanggaran jadi `major` dan wajib mengutip baris konteks di `evidence` | prompt |
| `schemas/critique.json`: tiap poin punya `evidence` (wajib, boleh kosong). Orkestrator menandai poin yang kutipannya tidak ada di `context.md` dengan `[kutipan tidak ada di konteks]`. Poin soal kode memakai `evidence` kosong | `schemas/critique.json`, `flow.stage_critique` |
| `prompts/implementer.md`: ide yang menyimpang dari rencana ditulis di `questions` (opsi "ikuti rencana" atau "ide baru"), tidak langsung dikerjakan. Ide kecil boleh langsung dan disebut di `summary` | prompt |
| `audit.outside_plan` menghitung berkas diff di luar `affected_files` rencana (tes dikecualikan); dipakai cek `scope` audit dan dimasukkan ke prompt reviewer (`{{outside_plan}}`). Reviewer wajib menilai tiap berkasnya | `tim_ai/audit.py`, `flow.stage_review`, `prompts/reviewer.md` |

Batasan: agen tim-ai tidak bisa memanggil skill (alatnya dibatasi, skill pengguna tidak dimuat), jadi tabel Pintu masuk dipakai Opus untuk memeriksa rencana dan dipakai Claude di sesi biasa. Skill besar (`antislop` 54 KB, `antislop-ui` 30 KB, `security-audit` 22 KB) tidak dimasukkan otomatis ke prompt. Memasukkan `antislop-code` (9 KB) ke implementer ditunda sampai ada bukti perlu.

Uji: 101 unit test lulus (3 baru: konteks memuat Pintu masuk dan log terbaru, `outside_plan`, poin kritik dengan kutipan tidak cocok dan prompt reviewer memuat berkas di luar rencana). Belum diuji: `evidence` kritik dengan Opus atau Codex asli.

### Dashboard: judul run singkat (2026-12-01)

Prompt panjang (tiket lengkap) dulu jadi judul penuh di kepala run dan daftar. Kini `shortTitle` di `tim_ai/ui.html` mengambil baris pertama sampai tanda baca akhir kalimat pertama, dipotong di batas kata (80 karakter di kepala, 70 di daftar, diakhiri `…`). Kalau judulnya lebih pendek dari permintaan, muncul `<details>` "Permintaan lengkap" berisi teks utuh; tooltip item daftar tetap teks utuh. Uji: `node --check` lolos dan `shortTitle` dicoba dengan prompt BK-10 asli, kalimat tanpa titik, teks pendek, kosong, dan null; 101 unit test lulus. Belum dilihat di browser (muat ulang halaman, server membaca `ui.html` tiap permintaan).

### Dashboard: jarak dan lebar (2026-12-01)

Keluhan Key: sisa ruang besar di kiri dan kanan, jarak tidak seragam. Penyebab: `.page` dibatasi 1240px dan dipusatkan sementara header menempel ke tepi layar (isi tidak sejajar dengan header), daftar run tetap 250px dengan jarak 40px sehingga panel detail terhimpit di lebar menengah, dan jarak vertikal 16 sampai 36px tanpa skala. Perubahan di `tim_ai/ui.html` (CSS saja): token `--gutter`, `--gap`, `--maxw` (1600px) dipakai header dan isi sehingga tepi kiri keduanya sejajar di semua lebar; lajur daftar `clamp(230px, 22vw, 300px)` dan sticky di layar lebar, tinggi daftar memakai `dvh`; tiga keadaan lebar (satu kolom di bawah 900px, dua kolom 901 sampai 1180px dengan bagian bawah ditumpuk, penuh di atas 1180px); ritme vertikal 12/16/24/28px; judul `clamp(21px, 1.1vw + 16px, 28px)`; item daftar `padding 10px 12px` dan tinggi minimal 44px; tombol header 44px di layar sempit. Uji: kurung CSS seimbang, `node --check` lolos, 101 unit test lulus. Belum dilihat di browser: muat ulang halaman, cek di lebar penuh, sekitar 1000px, dan ponsel.

### Pekerjaan setengah jadi saat agen penulis terhenti (2026-12-01)

Kasus: penulis kode kehabisan waktu (`timeout` peran, proses dibunuh) atau gagal di tengah jalan setelah sebagian berkas ditulis. Dulu berkas setengah jadi tetap di working tree, tetapi agen pengganti (cadangan, atau agen yang sama lewat `resume`) menerima prompt yang sama tanpa tahu itu, sehingga bisa mengulang dari awal atau menimpa.

Kini `Run.call_role` (`tim_ai/flow.py`): untuk peran penulis (implementer dan perbaikan audit), sidik jari repo dicatat sebelum panggilan. Kalau percobaan gagal tanpa jawaban dan sidik jari berubah, `state.json` menyimpan `partial = <peran>` (bertahan lewat `resume`). Percobaan berikutnya untuk peran itu menerima `PARTIAL_NOTE` ("ada pekerjaan setengah jadi, cek `git status` dan `git diff`, lanjutkan, jangan mulai ulang, jangan hapus"). Prompt yang benar-benar dikirim disimpan ulang di `prompts/<peran>-r<n>.md` dan event `info` dicatat. Penanda dihapus saat peran itu berhasil. Kegagalan tanpa perubahan berkas tidak memasang penanda. Tidak ada pengembalian otomatis (rollback) dan tidak ada commit: berkas setengah jadi dibiarkan.

Batas waktu per peran (`timeout` di `config.toml`, atau kartu peran di dashboard) dinaikkan Key sendiri untuk peran tertentu; bawaan penulis kode 1800 detik, sedangkan di BK-07 agy `high` memakai sekitar 25 menit per ronde.

Uji: 103 unit test lulus (2 baru: berkas setengah jadi ditandai dan prompt pengganti memuat catatannya, kegagalan tanpa perubahan tidak ditandai). Belum diuji dengan agen asli yang kehabisan waktu sungguhan.

## Dashboard real-time dan perbandingan tampilan dengan prototype (2026-12-02)

### Dashboard: update otomatis dan gelombang
- `tim_ai/ui.html` memeriksa server tiap 2 detik selama tab terlihat. `/api/run/<id>?rev=` membalas `{same, busy}` kalau tidak ada perubahan (`ui._rev`: mtime dan ukuran `state.json`, `events.jsonl`, artefak, subfolder), jadi layar hanya digambar ulang saat ada data baru. `renderSteps` juga hanya menggambar ulang kalau isi daftar tahap berubah.
- Tahap yang sedang jalan memakai garis bergelombang CSS (`li.cur.live-on::before`), mati di `prefers-reduced-motion`.
- Belum: panel tiga terminal (agen dipanggil mode JSON lewat `runner.run` `communicate()`, jadi belum ada keluaran live).

### `alumni`: satu perintah untuk repo alumni-bengkod-web
`bin/alumni` (symlink `~/.local/bin/alumni`) memakai Node 22, memuat `ATURAN`, `cd` ke repo, lalu `tim-ai run`. Pakai: `alumni "tugas" [opsi]`, `alumni -f berkas.txt [opsi]`, `alumni BK-08` (diteruskan ke `alumni-run.sh`), `DRY=1` untuk uji. `--ui profil,pengaturan` mengisi `COMPARE_PAGES` untuk `compare-ui`. `alumni resume <id-run> --note "..." --ui ...` melanjutkan run yang berhenti dengan Node 22 dan `COMPARE_PAGES` yang sama (env itu tidak tersimpan di state run, jadi `--ui` harus diulang saat resume; tanpa itu `compare-ui` dilewati diam-diam).

### `compare-ui`: bandingkan hasil render prototype dan web
- `bin/compare-ui.mjs` dipasang sebagai perintah terakhir verify repo alumni di `config.toml`. Tanpa halaman (argumen atau `COMPARE_PAGES`) dilewati dengan exit 0, jadi tugas yang bukan tampilan tidak terganggu.
- Cara kerja: menyalakan prototype (`python -m http.server` :8790) dan `next dev` (:3000) kalau belum jalan, lalu mematikannya; login web dengan akun alumni dari `_dev-stub.ts` (dibaca saat jalan), login prototype lewat `DB.akun.masuk`; data profil Aisha dibaca dari komponen Alpine `profil.html`, dipetakan ke `OwnProfile` dan `CvData`, lalu respons `GET /alumni/me/profile` dan `/alumni/me/cv` dicegat di browser web (repo web tidak diubah). Nama di header web diganti lewat teks DOM karena dirender di server.
- Yang dibandingkan: hanya isi `<main>` (sidebar dan header milik PL; `--shell` untuk seluruh halaman). Per elemen yang punya teks sendiri dan cocok teksnya: font, bobot, tinggi baris, jarak huruf, warna, latar, radius, border, padding, bayangan (px dengan toleransi 0,6px), plus tata letak: lebar, tinggi, dan posisi x (dari tepi kiri `<main>`) yang beda lebih dari 2px, diurutkan dari yang terbesar (`Δ…px`). Selisih di atas `COMPARE_LAYOUT_MAX` (bawaan 100px, `off` untuk hanya informasi) menggagalkan verify; yang di bawahnya hanya informasi. Ditambah tinggi halaman dan persen piksel berbeda (hanya informasi). Elemen tak terlihat (sr-only 1x1, `display:none`, `visibility:hidden`) tidak ikut dibandingkan, supaya agen tidak memberi gaya pada elemen tersembunyi hanya untuk lolos.
- Lulus/gagal: exit 1 kalau ada elemen beda gaya, ada elemen tata letak yang melewati batas `COMPARE_LAYOUT_MAX` (100px), atau web dialihkan. "Hanya di prototype/web" (isi) hanya informasi, karena sering berarti model data web memang tidak memuat bidangnya (IPK, tag pendidikan, ID sertifikat), yaitu pertanyaan untuk Key dan PL.
- Laporan: layar memuat ringkasan (verify.log dipotong 3000 karakter terakhir); lengkap di `/tmp/compare-ui/<halaman>-laporan.txt`, gambar selisih dan tangkapan layar di folder itu. Halaman yang dikenal: `profil`, `profil-edit`, `pengaturan`.
- Prompt `tugas/polish/*.txt`: baris `IZIN BROWSER: YA/TIDAK` menggantikan larangan browser. `01-profil.txt` YA (boleh menjalankan browser dan dev server hanya lewat `compare-ui`); lainnya TIDAK sampai halamannya ada di `PAGES`.
- Uji: `tests/compare-ui.test.mjs` (`node --test`, dipanggil dari `CompareUiTests` di `tests/test_units.py`) untuk `same` dan `compare`.
- Batas: pemetaan data pendekatan; hanya tiga halaman; animasi, skenario klik, dan `--mobile` belum diuji.

### compare-ui: halaman penuh, teks ketat, izin ubah (2026-12-02)
- Cakupan kini seluruh halaman, dilaporkan terpisah: SHELL (sidebar, header) dan ISI (`<main>`); `--main` atau `COMPARE_SCOPE=main` hanya ISI. Halaman: `profil`, `profil-edit`, `pengaturan`, `data-cv`, `lowongan`, `lowongan-baru`, `proyek`, `proyek-baru` (`--all` untuk semuanya). `--ui` di `alumni` memilihnya, mis. `--ui lowongan,lowongan-baru`.
- Teks yang hanya ada di satu sisi kini menggagalkan verify ("nyata"), kecuali data contoh. Otomatis dianggap data: di web teks yang muncul di respons API halaman itu; di prototype teks yang tidak ada di HTML tetap halaman (dirender dari JavaScript atau data). Sisanya lewat `bin/compare-ui.ignore.json` (`{"*": [regex], "<halaman>": [regex]}`, dicocokkan ke teks huruf kecil; awalnya hanya angka murni). Berkas itu hanya Key yang mengisi.
- Sudut bulat penuh (`50%` dan `rounded-full`) dianggap sama. Kalau `next dev` Key sudah jalan di `localhost:3000`, dipakai itu dan alamat halaman mengikuti `localhost` (host beda membuat cookie dan API gagal).
- Hasil awal pada hasil run polish profil: SHELL 13 beda gaya di tiap halaman (warna menu, ukuran font, avatar), ISI profil 19 teks hanya di prototype dan 30 hanya di web (mis. kartu Kelengkapan Profil, tombol "+ Tambah" dan "×" hanya di prototype; Magang, Penghargaan, Kemampuan Diri, Identitas Akun hanya di web).
- Izin Key (Keputusan 2026-12-02): `tugas/polish/*.txt` memakai `IZIN UBAH: SEMUA` (boleh mengubah file apa pun termasuk `src/shared` dan PortalShell; tanpa `npm install` paket baru, tanpa commit atau push, perubahan di luar fitur dicatat di ringkasan) dan `IZIN BROWSER: YA` (browser dan dev server hanya lewat `compare-ui`). `prompts/_common.md` memuat pengecualiannya. Warna prototype tanpa token ditambahkan sebagai token di `globals.css`, bukan hex di kelas.
- Uji: 7 tes node di `tests/compare-ui.test.mjs` (dipanggil dari `CompareUiTests`), 104 unit test Python lulus, dijalankan pada delapan halaman tanpa mengubah repo web. Belum: run polish dengan aturan ini, kalibrasi daftar abaikan, ukuran layar ponsel, animasi dan skenario klik.

## Agy gagal baca prototype, dua model per agen, urutan kerja (2026-12-02)

### Akar masalah: agy "invalid" terus di percobaan pertama
Bukan soal JSON. Run `20261202-184610` (repo alumni) mencatat `denied_actions: read_file` di hampir tiap panggilan implementer agy. Diuji langsung: `agy -p` hanya boleh membaca folder kerja (repo). Tugas "samakan dengan prototype" menyebut `.../alumni-bengkod-prototype` di luar repo, jadi `ReadFile` ditolak, agy berhenti tanpa jawaban, dicoba ulang, dan kalau ditolak dua kali peran pindah ke agen lain (itu yang terlihat sebagai "invalid"). Dengan `--add-dir <folder>` agy membaca folder itu (diuji: tanpa `--add-dir` ditolak, dengan `--add-dir` jalan).
- Orkestrator sekarang memindai tugas, `plan.json`, dan `decisions.md` untuk path mutlak (`/home`, `/mnt`, `/opt`, `/srv`, `/media`, `/tmp`, boleh berspasi) di luar repo, lalu meneruskannya ke agy sebagai `--add-dir`. Folder repo itu sendiri dan induknya dilewati.
- Tambahan manual per repo: `[projects."<repo>"] read_dirs = ["~/Documents/.../alumni-bengkod-prototype"]`.
- Akibat samping: peran penulis (implementer, mode accept-edits) secara teknis juga bisa menulis di folder itu. Prompt tidak menyuruhnya; kalau perlu aman penuh, jangan pakai `read_dirs` untuk folder yang tidak boleh berubah.
- Sebab lain run gagal di hari yang sama (bukan bug kode): Claude kena limit setelah satu panggilan implementer menghabiskan sekitar US$15; Codex kena limit di review; `agy` model Claude/GPT menjawab "Third-party quota reached. Please switch to Gemini models".

### Dua model (atau lebih) untuk agen yang sama
Entri rantai boleh `agen` (model bawaan peran, dari `[roles.X.models]`) atau `agen:model`:
```toml
[roles.implementer]
agent = "agy"                                  # model: [roles.implementer.models] agy = "gemini-4-carbon-high"
fallback = ["agy:claude-opus-5-5-medium", "codex"]
```
- Limit ditandai per entri: kuota Claude lewat agy habis tidak mematikan entri Gemini, dan sebaliknya. Belum login atau CLI tidak ada mematikan semua entri agen itu.
- Effort tetap per agen (`[roles.X.efforts]`); model agy sudah memuat effort di namanya.
- Dashboard (Peran & model): tombol tambah baris sekarang boleh memilih agen yang sama; baris pertama tiap agen jadi model bawaan, baris berikutnya disimpan sebagai `agen:model`. `--agent peran=agen:model` di `resume` juga jalan.
- Run yang sudah berjalan memakai rantai saat ia dibuat. Peran yang rantainya habis sekarang menyebut isi rantainya di pesan, bukan kurung kosong.

### Urutan kerja bernomor
Tiap panggilan agen dan tiap verifikasi mengeluarkan event `step` (`n`, `title`, `role`, `round`, `back`). `agent_start`, `retry`, `agent_fail`, `result`, `verify_*` membawa `n` yang sama, jadi satu langkah bisa memuat beberapa percobaan agen (gagal di Claude, lanjut di agy). Judul tetap: Menyusun rencana, Kritik rencana ronde N, Revisi rencana setelah kritik ronde N, Implementasi awal, Verifikasi ..., Review ronde N, Implementasi perbaikan dari review ronde N, Lanjut implementasi setelah penengah menjawab, Audit otomatis, Audit akhir, Pemeriksaan keamanan, Perbaikan temuan audit. `back = true` (ditandai "↩ kembali") untuk langkah yang kembali karena temuan, selalu dengan nomor dan judul sendiri.
Dashboard: bagian "Urutan kerja" (daftar bernomor: judul, status, agen dan model tiap percobaan, folder tambahan yang boleh dibaca agy, ringkasan hasil) dan baris "Langkah N: ..." di atas yang menyebut siapa sedang apa. Run lama (tanpa event `step`) menampilkan daftar kosong; bagian lain tidak berubah.
Uji: `python3 -B -m unittest discover -s tests` (109 tes).

## Tim multi-peran

Run baru memakai Product Manager. Arsitek ikut saat beberapa komponen, API, atau database berubah. Desainer ikut saat ada UI. Orkestrator menggabungkan `product.json`, `arsitektur.json`, dan `desain.json` yang tersedia ke `plan.json`, lalu meneruskan hasilnya ke kritikus dan persetujuan. Konfigurasi lama dengan Planner dan Reviewer tetap bisa dipakai.

Setelah implementasi, QA mengerjakan tes dan menulis `qa.json`. DevOps menjalankan perintah verifikasi dari konfigurasi atau catatan stack. Tech Lead menerima hasil QA, verifikasi, dan review Desainer jika ada. Isi `revision_target` pada `review.json` menentukan peran yang dipanggil lagi, sampai `max_rounds`. Atur model dan rantai cadangan per peran di **Peran & model**.

### Satu run untuk beberapa repo

Gunakan root Git absolut. Root pada nama tabel adalah tujuan `tim-ai run --repo` sekaligus tempat artefak run disimpan. Root itu boleh sama dengan salah satu komponen.

```toml
[repos."/path/ke/backend"]
backend = "/path/ke/backend"
mobile = "/path/ke/mobile"
web = "/path/ke/web"

[projects."/path/ke/backend"]
verify = ["php artisan test"]

[projects."/path/ke/mobile"]
verify = ["flutter analyze", "flutter test", "flutter build apk --debug"]

[projects."/path/ke/web"]
verify = ["npm test", "npm run build"]
```

Jalankan `tim-ai run --repo /path/ke/backend "Tambah fitur ..."`. Seluruh root dalam grup perlu bersih saat mulai. PM memilih repo yang aktif dan orkestrator mengunci grup selama run. Backend, Mobile, dan Web masing-masing menulis ke repo yang ditentukan. Diff, QA, audit, dan verifikasi tersedia per repo. Gunakan `verify` per proyek untuk menentukan perintah build dan tes. `--verify` mengganti perintah repo utama saja. Tanpa tabel `repos`, peran penulis berbagi satu repo. Alur lama memakai satu Implementer.

### Kontrak API dan migrasi

Arsitek menetapkan `contract.json` sebelum agen penulis bekerja. Setiap endpoint memuat method, path, daftar field request dan response (nama, tipe, wajib), serta binding ke kode dan manifest JSON di repo komponen. Manifest yang berasal dari implementasi memuat `{"endpoints": [...]}` dengan `method`, `path`, `request`, dan `response` per entri. Cek mencocokkan deklarasi method/path dan skema manifest. Tes integrasi repo membuktikan perilaku saat API dijalankan. Hasil cek ada di `contract-check.json` dan `verify.log`.

Tambahkan `database:` ke blok stack untuk perintah cek database lokal. Stack Laravel memakai `tim-ai db-check` untuk memeriksa deklarasi migrasi yang berubah, termasuk kolom ganda, duplikasi unique/index, dan foreign key. Hasilnya ada di `database.log`. Cek ini membaca pola deklarasi literal Laravel. Migrasi dinamis, data aktual, dan perilaku basis data tetap diperiksa lewat tes proyek.

### Koordinasi PM saat pengerjaan

`pm_coordination = true` mengaktifkan alur ini pada run baru yang punya Product Manager. PM membagi tanggung jawab dan menentukan tugas mana yang perlu menunggu hasil rekan. Penulis kode boleh mengirim pertanyaan ke PM, Arsitek, Desainer, QA, Tech Lead, atau penulis komponen yang terdaftar. Penerima dipanggil dengan izin baca saja untuk menjawab atau bertanya lagi ke rekan. PM memilih tindak lanjut berdasarkan jawaban dan mencatat rencana awal, keputusan, serta alasannya. Kontrak API tetap diperiksa setelah pengerjaan.

Tugas dan percakapan disimpan di `team.json`. Tugas yang siap bisa berjalan saat tugas lain menunggu keputusan pemilik. Jika perlu menjawab, jalankan `tim-ai resume <id> --note "jawaban"`. Dashboard menampilkan **Papan tim** dan **Laporan PM** untuk melihat percakapan, hasil, dan alasan perubahan.

Dalam satu grup `repos`, tugas PM yang dependensinya sudah selesai bisa menulis paralel jika repo masing-masing berbeda. Arsitek menyiapkan kontrak sebelum implementasi yang menyentuh API, jadi Frontend dan Mobile bisa memakai data contoh sambil Backend bekerja. Satu repo tetap mendapat satu penulis pada satu waktu. Saat paralel, Bubblewrap membuat repo rekan, metadata Git, dan artefak run hanya bisa dibaca oleh agen. Bila isolasi itu tidak tersedia, orkestrator menjalankan penulis bergiliran. QA dan verifikasi mulai setelah tugas penulis selesai.

Dengan koordinasi PM aktif, `tim-ai run` lanjut otomatis setelah rencana dikritik. Gunakan `--approve-plan` untuk menyetujui sendiri. Run lama tetap mengikuti alur yang disimpan saat mulai. Di dashboard, pengaturan ini bisa dipilih di dialog **Tugas baru**.

### Skill per tugas dan log Obsidian

- Buka **Skill** di dashboard untuk mencari panduan dan membaca berkas `SKILL.md` yang dipilih. Katalog membaca metadata dari folder skill lokal dan path tambahan di `[skills]` dalam `config.toml`. Jika dashboard sudah berjalan sebelum fitur ini dipasang, mulai ulang `tim-ai ui` sekali agar endpoint katalog tersedia.
- `pm_skills_and_journal = true` berlaku pada run baru dengan koordinasi PM aktif. PM memilih skill untuk peran persiapan dan validasi saat merencanakan, lalu untuk penulis saat membagi tugas. Penulis bisa meminta tambahan lewat pertanyaan ke PM. **Papan tim** menunjukkan pilihan dan alasannya. Riwayat **Skill dimuat ke prompt** menunjukkan panduan yang masuk dan membuka prompt terkait. Bagian akhir skill panjang bisa dipotong agar CLI menerima ukuran prompt.
- PM menyusun catatan mulai setelah brief diterjemahkan menjadi rencana awal. Saat alur mencapai ringkasan akhir, PM mencatat hasil, pemeriksaan, dan hal yang masih terbuka. Orkestrator mencatat keduanya di log bulanan proyek yang mendaftarkan repo di `code_paths`, sekaligus menyalin keputusan yang menjelaskan perubahan rencana. Catatan tetap tersedia dari **Prioritas** dan **Laporan PM** untuk repo yang belum terdaftar.
