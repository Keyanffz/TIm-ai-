# Lanjutkan penyamaan tampilan alumni-bengkod-web dengan prototype

Kamu (Claude Code atau Codex) melanjutkan pekerjaan yang sebelumnya dijalankan lewat orkestrator `tim-ai` dan berhenti di tengah. Jawab dan tulis dalam Bahasa Indonesia santai. Kerjakan langsung di sesi ini, jangan memakai `tim-ai`.

## Tugas satu kalimat
Samakan tampilan, struktur, isi, urutan bagian, dan perilaku halaman alumni di web dengan prototype statis (kecuali data contoh), lalu buktikan dengan angka dari `compare-ui`, bukan dengan klaim "sudah mirip".

## Tempat kerja
- Repo web: `/home/keynaffz/Documents/Udinus/Semester 5/alumni-bengkod-web`, branch `fix/BK-07-samakan-ui-profil-pengaturan`.
- Prototype (acuan, hanya baca, jangan diubah): `/home/keynaffz/Documents/Udinus/Semester 5/alumni-bengkod-prototype`. Halaman di `alumni/*.html`, aset di `alumni/assets/` dan `assets/`, aturan di `DESIGN.md`, `SPEC.md`, `FLOW.md`.
- Aturan repo web: `AGENTS.md` dan `docs/DESIGN.md`. Baca keduanya dulu.
- Node: `source ~/.nvm/nvm.sh && nvm use 22` sebelum perintah npm atau compare-ui (Node bawaan 20 tidak cocok).

Pemetaan halaman web ke prototype (semua di `alumni/` prototype):

| Web | Prototype | compare-ui |
|---|---|---|
| `/alumni/profil` | `profil.html` | `profil` |
| `/alumni/profil/edit` | `edit-profil.html` | `profil-edit` |
| `/alumni/pengaturan` | `pengaturan.html` | `pengaturan` |
| `/alumni/data-cv` | `data-cv.html` | `data-cv` |
| `/alumni/data-cv/kategori` | `kategori-cv.html` | belum dicakup |
| `/alumni/lowongan` | `lowongan.html` | `lowongan` |
| `/alumni/lowongan/baru` | `bagikan-lowongan.html` | `lowongan-baru` |
| `/alumni/lowongan/[id]` | `detail-lowongan.html` | belum dicakup |
| `/alumni/proyek` | `proyek.html` | `proyek` |
| `/alumni/proyek/baru` | `lempar-proyek.html` | `proyek-baru` |
| `/alumni/proyek/[id]` | `detail-proyek.html` | belum dicakup |

Halaman yang "belum dicakup" tidak bisa diukur compare-ui. Bandingkan dengan membaca HTML dan CSS prototype lalu komponen React-nya.

## Kondisi sekarang (fakta, diperiksa 2026-12-02 malam)
1. Tiga commit terakhir adalah hasil run sebelumnya: profil, edit profil, pengaturan (`f220748`, `f69112e`, `8479a7f`). Run itu memakai aturan lama yang lebih longgar.
2. Sesudah itu run baru (`20261202-184610`, aturan lebih ketat: tata letak melewati 100px dan teks nyata di satu sisi juga menggagalkan) mengubah working tree dan **belum di-commit**: 32 berkas berubah (+4092/-3215) dan beberapa berkas baru (`login-sessions-card.tsx`, `profile-dialog.tsx`, `profile-dialogs.tsx`, `src/app/api/v1/alumni/me/sessions/`, tes baru). `profile-view.tsx` dan `edit-profile-form.tsx` hampir ditulis ulang, dan komponen bersama ikut berubah (`portal-shell`, `portal-sidebar`, `portal-topbar`, `notification-popover`, `navigation.ts`, `globals.css`).
3. Run itu berhenti di tahap review ronde 1 karena Codex kena limit. Ronde 1 belum pernah direview. Sebelumnya review ronde 0 menemukan 8 temuan (validasi urutan tahun pendidikan, pindah kategori kerja dan magang, tanggal pekerjaan lama hilang, dialog avatar bisa ditutup saat membaca berkas, berkas gambar terpotong lolos validasi, panel notifikasi terpotong di lebar sekitar 640px, tahun proyek dan sertifikasi tidak sinkron, pesan error sesi hilang). Implementer mengaku semuanya selesai. Itu belum diperiksa pihak lain.
4. Verifikasi ronde 1: `npm run lint`, `typecheck`, `npm test`, `prettier --check`, dan `npm run build` exit 0. Tetapi `compare-ui` **dilewati** ("tidak ada halaman": variabel `COMPARE_PAGES` tidak terbawa saat resume). Jadi kondisi tampilan setelah ronde 1 belum diukur sama sekali.
5. Angka terakhir yang diketahui (dari review ronde 0, sebelum perbaikan ronde 1): SHELL nol di profil, profil-edit, pengaturan; ISI pengaturan nol; ISI profil masih 6 selisih tata letak di atas 100px, 2 teks hanya di prototype, 1 hanya di web; ISI profil-edit 1 teks hanya di web.
6. Halaman data-cv, data-cv/kategori, lowongan, proyek: run pagi memakai aturan longgar (lowongan 5 ronde dan proyek 2 ronde berakhir `needs_attention`). Hasilnya sudah di-commit untuk lowongan dan proyek, tetapi belum pernah diukur dengan aturan ketat. Pemilik repo bilang halaman data CV masih banyak yang salah. Jangan percaya laporan lama, ukur ulang.

## Cara kerja (urut, jangan melompat)
**Langkah 0: pengaman dan baseline.**
- Jalankan `git status` dan `git diff --stat`. Jangan commit apa pun. Kalau working tree masih berisi perubahan run lama, anggap itu titik awal yang sah dan jangan dibuang atau di-reset.
- Ukur baseline semua halaman yang dicakup:
  `node '/home/keynaffz/Documents/Udinus/Semester 5/tim-ai/bin/compare-ui.mjs' profil profil-edit pengaturan data-cv lowongan lowongan-baru proyek proyek-baru`
  Laporan lengkap tiap halaman ada di `/tmp/compare-ui/<halaman>-laporan.txt`, baca dengan Read. compare-ui menyalakan dan mematikan prototype dan `next dev` sendiri. Kalau `next dev` pemilik repo sudah jalan di `localhost:3000`, yang itu dipakai.
- Tulis tabel baseline: per halaman, jumlah beda gaya, tata letak melewati batas, teks hanya di prototype, teks hanya di web (SHELL dan ISI terpisah). **Berhenti dan tunjukkan tabel itu** sebelum mengubah kode.

**Tahap 1: selesaikan profil, profil-edit, pengaturan** (sudah dikerjakan, tinggal angka nol).
**Tahap 2: data-cv dan data-cv/kategori** (paling bermasalah).
**Tahap 3: lowongan, lowongan-baru, lowongan/[id], proyek, proyek-baru, proyek/[id].**
Berhenti di akhir tiap tahap, laporkan, dan tunggu konfirmasi sebelum tahap berikutnya.

**Untuk tiap halaman**, ulangi:
1. Baca laporan compare-ui halaman itu dan HTML serta CSS prototype-nya.
2. Ambil selisih terbesar dulu (tata letak melewati batas, lalu teks yang hilang atau berlebih, lalu gaya). Perbaiki di komponen yang benar. Komponen bersama (SHELL) diubah sekali di `portal-shell`, `portal-sidebar`, `portal-topbar`.
3. Jalankan compare-ui untuk halaman itu lagi. Lanjut sampai nol atau sampai sisa selisih jelas di luar kendali (data contoh, kontrak backend). Maksimal sekitar 6 putaran per halaman. Kalau macet di angka yang sama dua putaran, berhenti dan jelaskan kenapa, jangan mengulang tebakan.
4. Sesudah menyentuh komponen bersama, jalankan seluruh tes dan ukur ulang halaman yang sudah nol di tahap sebelumnya, supaya tidak ada yang rusak.

Untuk halaman yang belum dicakup compare-ui, bandingkan: urutan section, label dan teks, warna dan token, tipografi, spacing, radius, border, shadow, grid dan breakpoint, serta state hover, focus, disabled, empty, dan skeleton. Catat bahwa ini hanya hasil membaca kode.

## Aturan
- **Jangan commit, push, atau reset.** Pemilik repo yang commit.
- Jangan `npm install` paket baru. Lockfile tidak boleh berubah.
- Izin ubah: semua berkas di repo yang dibutuhkan, termasuk `src/shared/**`, PortalShell, komponen ui, stub dev, schema. Semua perubahan di luar folder fitur dan halaman terkait wajib dicatat di laporan (berkas dan alasan). Jangan mengubah fitur atau halaman tim lain kecuali lewat komponen bersama (beranda, karya, direktori, tracer, koordinator, auth, landing, notifikasi, pengumuman).
- Jangan mengedit `bin/compare-ui.mjs` atau `bin/compare-ui.ignore.json`, dan jangan mengakali pengukuran (mis. memberi kelas teks pada elemen `sr-only` hanya agar lolos).
- Jangan mengambil screenshot sendiri dan jangan menjalankan browser di luar compare-ui.
- Ikuti `AGENTS.md`: fetch hanya lewat `services/`, TanStack Query, validasi zod, tanpa `any`, tanpa data mock di runtime, tanpa `nim` dan `whatsappNumber` publik. Warna prototype yang belum punya token: tambahkan token di `globals.css`, jangan menulis hex langsung di kelas. Pakai komponen yang ada (Button, FormInput, Alert, Card) bila hasilnya sama dengan prototype, kalau tidak ubah komponennya. Tetap aksesibel (label, fokus keyboard, kontras, aria pada dialog dan drawer).
- Perubahan logika atau schema wajib punya tes Vitest di `__tests__/`. Tes yang perilakunya memang berubah boleh diubah, dengan alasan.
- Kontrak backend sungguhan tidak bisa diubah dari repo ini: catat sebagai usulan di "Pertanyaan terbuka", jangan dipaksa.
- Jangan menyatakan "sama" atau "selesai" kalau angkanya belum nol. Laporkan angka sisa apa adanya.

## Kriteria selesai per tahap
- compare-ui nol di SHELL dan ISI untuk halaman tahap itu: beda gaya, tata letak melewati 100px, teks hanya di prototype, teks hanya di web (data contoh diabaikan otomatis).
- `npm run lint`, `npm run typecheck`, `npm test`, `npx prettier --check src e2e`, dan `npm run build` lulus tanpa warning baru.
- Tidak ada perubahan di `package.json`, lockfile, atau berkas tim lain di luar yang dicatat.

## Format laporan tiap tahap
1. Tabel angka compare-ui sebelum dan sesudah, per halaman, SHELL dan ISI.
2. Berkas yang berubah, dikelompokkan, dengan alasan untuk yang di luar folder fitur.
3. Perintah verifikasi yang dijalankan dan hasilnya (exit code).
4. Selisih yang tersisa dan sebabnya.
5. Pertanyaan terbuka untuk pemilik repo.
6. Yang tidak sempat atau tidak bisa kamu periksa.

## Setelah semua tahap
Sarankan pemilik repo meminta review independen dari agen lain atas `git diff` (mis. `tim-ai review` di folder repo dengan Codex), karena perubahan besar dan ronde 1 dari run lama belum pernah direview.
