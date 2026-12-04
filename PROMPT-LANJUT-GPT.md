# Lanjutkan proyek tim-ai (serah terima dari Claude ke GPT/Codex)

Kamu melanjutkan pekerjaan yang dikerjakan Claude Code di sesi sebelumnya. Jawab dan tulis dalam Bahasa Indonesia santai. Mulai dari bagian "Langkah pertama".

## Apa ini

`tim-ai` adalah orkestrator Python (stdlib saja) yang menjalankan tiga agen AI bergantian dari folder repo: planner (Antigravity `agy`), implementer (Claude Code `claude -p`), reviewer (Codex `codex exec`). Alur diatur kode: rencana, persetujuan, kode, verifikasi, review, perbaikan (maksimal 2 ronde), ringkasan ke log vault. Ada dashboard lokal untuk melihat alur dan serah terima antar-AI.

Pemilik: Key. OS Arch Linux + Hyprland.

## Letak folder

- Proyek: `/home/keynaffz/Documents/Udinus/Semester 5/tim-ai` (belum ada commit, `git init` saja)
  - `dokumentasi.md`: sumber kebenaran teknis (cara pakai, kode keluar, file baru/diubah, hasil uji, rollback). **Baca ini dulu.**
  - `config.toml`: peran, agen, cadangan, model/effort per agen, perintah verifikasi per repo
  - `tim_ai/`: `cli.py`, `flow.py` (state machine), `agents.py` (adapter tiap CLI), `runner.py`, `schemas.py`, `gitutil.py`, `vault.py`, `vaultcheck.py`, `events.py`, `ui.py`, `ui.html`, `config.py`
  - `schemas/`, `prompts/`, `tests/` (`fake_agent.py` meniru ketiga CLI)
  - perintah: `tim-ai` (symlink di `~/.local/bin`), subperintah `run, plan, review, resume, status, ui, doctor, vault`
- Vault Second Brain (Obsidian, hanya Markdown): `/home/keynaffz/Documents/Second Brain`
  - aturan baca/tulis vault: `AGENT-GUIDE.md` di akar vault (baca bagian "Membaca" dulu)
  - catatan proyek ini: `Projects/tim-ai/` (`tim-ai.md`, `tim-ai - Keputusan.md`, `Log/tim-ai - Log 2026-11.md`)
- Backup (untuk rollback): `/home/keynaffz/Documents/Second Brain.backup-2026-11-30` (isi vault asli dan `_config-backup/` berisi salinan file config yang pernah diubah)
- Command Claude: `/home/keynaffz/.claude/commands/` (`tim.md`, `start.md`, `done.md`, dst). Prompt Codex di `~/.codex/prompts/` adalah symlink ke sana.
- Hook auto-log: `/home/keynaffz/.claude/hooks/brain-autolog.sh` (Claude Code saja; Codex tidak punya hook Stop terpasang, jadi **kamu harus memperbarui log vault sendiri** setelah mengubah kode)
- Skrip scratch dan repo dummy uji: `/tmp/claude-1000/-home-keynaffz/4f0e8072-72e2-4821-ade6-e3e5fe281b30/scratchpad/` (sementara, boleh hilang)

## Aturan wajib (dari Key)

- Dilarang mengambil screenshot atau menjalankan browser otomatis. Tampilan dicek Key sendiri.
- Dilarang `git commit` dan `git push` di repo mana pun milik Key (commit hanya boleh di repo dummy sementara untuk uji). Key yang commit.
- Dilarang memakai `--dangerously-skip-permissions`, `--yolo`, `--dangerously-bypass-approvals-and-sandbox`, atau sandbox `danger-full-access`.
- Jangan menebak flag CLI. Cek `claude --help`, `codex exec --help`, `agy --help`, atau dokumentasi resminya.
- Jangan membaca, menyalin, atau menulis token, API key, atau file kredensial ketiga CLI (`~/.claude/.credentials.json`, `~/.codex/auth.json`, `~/.gemini/oauth_creds.json`, dll). Jangan menulis secret ke vault.
- Berikan file lengkap, bukan potongan diff. Kode bersih, komentar seminimal mungkin, tanpa fitur yang tidak diminta. TypeScript: tanpa `any`.
- Tes hanya bagian yang baru atau diubah dan yang terkait langsung. Jalankan dengan `python3 -B -m unittest discover -s tests` dari folder proyek.
- Perbarui `dokumentasi.md` untuk setiap file baru atau file lama yang diubah.
- Perubahan di vault selain log minta persetujuan Key. Log (`Projects/tim-ai/Log/...`) diperbarui tanpa minta izin: satu entri per hari (`- YYYY-MM-DD: ...`), gabungkan kalau entri hari ini sudah ada, hanya catat test yang benar-benar dijalankan. Setelah mengubah vault jalankan `tim-ai vault` (harus 0 galat).
- Jangan menyalakan dev server atau dashboard dan membiarkannya hidup.

## Keadaan sekarang (2026-11-30)

Sudah jadi dan teruji:
- Fase 1: vault dirapikan ke `Projects/<Nama>/` (catatan utama, pecahan, log per bulan), `Home.md`, `AGENT-GUIDE.md`, command dan hook disesuaikan. Backup ada.
- Fase 2: orkestrator lengkap, `/tim`, dashboard, `tim-ai vault`, `tim-ai doctor`.
- 38 unit test lulus. Dua uji nyata di repo dummy lulus (agy planner, claude implementer, codex reviewer).
- Peran default: planner `agy` model `gemini-4-hydrogen-high` (cadangan codex lalu manual), implementer `claude` Sonnet medium (tanpa cadangan otomatis, berhenti dan tanya), reviewer `codex` `gpt-6.2-sol` (cadangan agy, claude, manual).
- Env anak dibersihkan (variabel API key dan `CLAUDE_CODE_*` dibuang) dan `TIM_AI_RUN=1` diset.
- `AGENTS.md` jadi sumber tunggal aturan di `kelas3d/`, `TK_TA8_FE`; `TK_TA8_BE` memakai `CLAUDE.md` sebagai sumber dengan `AGENTS.md` lokal berupa symlink.

Langganan Key: Claude Pro (kuota hampir habis hari ini), ChatGPT dengan Codex (login ChatGPT), paket Google murah (Antigravity hanya Gemini 4 Hydrogen dan 3.8 Flash; Argon, Carbon, Neon terkunci Paid Pro; kuota Gemini lega).

## Temuan dan jebakan yang sudah diketahui

- `agy -p` headless menolak perintah shell yang butuh izin dan berhenti tanpa jawaban (status tetap SUCCESS, `response` kosong, ada `denied_actions`). Sudah diatasi dengan `--settings` berisi allowlist baca-saja, larangan di prompt, dan retry dengan petunjuk. Jangan melonggarkan allowlist itu.
- `agy` butuh login lewat OAuth di terminal pengguna (sudah login). Kalau gagal login, kelas galatnya `auth` dan planner jatuh ke cadangan setelah menunggu sekitar 60 detik.
- Penulis kode Claude melaporkan konteks yang sangat besar untuk tugas sepele (sekitar 520 ribu token cache-creation dan 850 ribu cache-read dalam 5 panggilan, setara API sekitar $1,78; konteks tumbuh dari sekitar 10 ribu ke sekitar 410 ribu token padahal hasil alat kecil). Bukan karena MCP atau skill (sudah diuji). **Penyebab belum ditemukan.** Setiap percobaan memakai kuota Claude Key yang hampir habis, jadi jangan menyelidiki dengan `claude -p` sungguhan tanpa tanya Key.
- Pemeriksa keamanan di tool Bash Claude pernah menolak perintah panjang dengan heredoc Python; pecah menjadi langkah sederhana kalau itu terjadi di sesi Claude. Tidak relevan untuk Codex.
- FAQ Google menyebut membungkus `agy` di aplikasi pihak ketiga tidak didukung di paket konsumen. Key sadar dan memilih tetap otomatis. Mematikannya: `agent = "manual"` untuk planner di `config.toml`.

## Pekerjaan yang tersisa (urut prioritas, tanya Key sebelum yang berisiko)

1. Pastikan semuanya sehat: jalankan `python3 -B -m unittest discover -s tests` dan `tim-ai vault` dari `/home/keynaffz/Documents/Udinus/Semester 5/tim-ai`. Jalankan `tim-ai doctor` untuk cek login ketiga CLI.
2. SELESAI (2026-11-30): ronde revisi dan limit sudah diuji di repo dummy dengan agen tiruan, lalu dilanjutkan dengan Codex asli sebagai implementer (lihat `dokumentasi.md`). Yang masih belum: reviewer asli yang benar-benar meminta revisi pada tugas nyata.
3. Cek keandalan peran di luar uji sepele: coba satu tugas kecil nyata di salah satu repo Key. **Tanyakan dulu repo dan tugasnya**; repo harus working tree bersih. Jangan commit.
4. Selidiki penyebab konteks Claude yang besar, tapi hanya setelah Key setuju dan kuota Claude pulih. Petunjuk: lonjakan terjadi di panggilan API ke-2 dan ke-3 (dari sekitar 10 ribu ke 113 ribu, lalu 403 ribu token baru-ke-cache) sementara hasil alat kecil; coba bandingkan dengan `claude -p` di luar tim-ai, dan periksa apa yang dimuat Claude Code (plugin 4, skill 18, agen 6 terdeteksi di event `init` walau `--setting-sources project,local`).
5. Opsional, hanya kalau Key minta: uji izin tulis `agy` supaya Gemini bisa jadi implementer (adapter sekarang menolak `agy` untuk peran itu). Perbandingan penulis kode antar-model ditunda sampai ada data pemakaian nyata dari dashboard.
6. Dashboard (`tim-ai ui`, http://127.0.0.1:8765) belum dicek tampilannya oleh Key. Jangan membukanya sendiri; tunggu masukan Key.
7. Perubahan `AGENTS.md`/`CLAUDE.md` di `TK_TA8_FE` belum di-commit (Key yang memutuskan).

## Langkah pertama

1. Baca `/home/keynaffz/Documents/Udinus/Semester 5/tim-ai/dokumentasi.md`, lalu `/home/keynaffz/Documents/Second Brain/AGENT-GUIDE.md` (bagian "Membaca"), lalu `Projects/tim-ai/tim-ai.md` dan 3 entri terakhir `Log/tim-ai - Log 2026-11.md` (baca dari bawah, jangan seluruh file).
2. Jalankan pemeriksaan sehat (butir 1 di atas) dan laporkan hasilnya.
3. Tanyakan ke Key mau mulai dari butir mana. Jangan mengerjakan butir 3, 4, atau 5 tanpa persetujuan.
4. Di akhir sesi: perbarui log vault dan `dokumentasi.md`, jalankan `tim-ai vault`, lalu ingatkan Key menjalankan `/done` untuk konteks non-kode.
