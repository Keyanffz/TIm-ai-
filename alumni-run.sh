#!/usr/bin/env bash
# Menjalankan tiket NAFI di repo alumni-bengkod-web lewat tim-ai tanpa input apa pun.
# Pakai:   bash alumni-run.sh BK-08            (satu tiket)
#          bash alumni-run.sh BK-08 BK-09      (berurutan, berhenti di tiket pertama yang gagal)
# Uji:     DRY=1 bash alumni-run.sh BK-08      (hanya mencetak rencana, tidak menyentuh git)
# Tiap tiket: cek tree bersih, buat branch bertumpuk di atas branch sekarang, tim-ai run --auto,
# lalu kalau status done: prettier, commit lokal. TIDAK push; push dan PR tetap kamu yang lakukan.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$HOME/Documents/Udinus/Semester 5/alumni-bengkod-web"
TIM="$HERE/target/release/tim-ai"

declare -A BRANCH TEXT MSG

BRANCH[BK-08]=feat/BK-08-data-cv
MSG[BK-08]='feat(data-cv): tambah kelola 8 kategori cv dan cetak cv'
TEXT[BK-08]='Tiket BK-08 (branch feat/BK-08-data-cv): Data CV. Target: src/features/data-cv/, src/app/(portal)/alumni/(shell)/data-cv/page.tsx, data-cv/kategori/page.tsx (kategori dipilih lewat searchParams k; k tidak valid dialihkan ke /alumni/profil). Checklist: (1) CRUD 8 kategori CV (academic, job, project, internship, organization, award, course, skill) dengan field per kategori sesuai docs/FLOW.md bagian Kelola Data CV; kategori skill hanya 1 entri (tombol Tambah hilang setelah terisi); hapus lewat ConfirmDialog. (2) Pratinjau dan cetak/unduh CV (window.print) format ATS Standar dan Modern Clean, dengan toggle bagian yang ditampilkan; Pengalaman Freelance hanya muncul kalau ada proyek dari gig selesai. (3) Tombol pintas Publish ke Beranda/Karya pada proyek yang belum dipublikasikan, berupa link ke /alumni/karya/launch?projectId=ID (halaman itu milik NAIA, cukup link). (4) Unit test schema 8 kategori CV di src/features/data-cv/__tests__/. Catatan: BK-07 sudah ada di branch ini (profil, edit profil, pengaturan, tipe OwnProfile, stub dev src/app/api/v1/alumni/me); pakai ulang, jangan duplikasi, dan buat stub dev baru untuk endpoint CV bila perlu.'

BRANCH[BK-09]=feat/BK-09-lowongan-referral
MSG[BK-09]='feat(lowongan): tambah papan lowongan, referral, dan fast review drawer'
TEXT[BK-09]='Tiket BK-09 (branch feat/BK-09-lowongan-referral): Papan Lowongan dan #Referral. Target: src/features/lowongan/, src/app/(portal)/alumni/(shell)/lowongan/page.tsx, lowongan/baru/page.tsx, lowongan/[id]/page.tsx. Checklist: (1) Papan lowongan dengan filter level pengalaman (freshgrad, junior, mid, senior) dan status aktif/ditutup lewat searchParams. (2) Form Bagikan Lowongan: perusahaan, posisi, level, batas waktu review tidak boleh sebelum hari ini, kriteria ringkas. (3) Pengajuan Review dan Referral: pilih versi CV dari Data CV, pitch maks 250 karakter, dilarang mengajukan ke lowongan sendiri atau setelah deadline. (4) Manajemen pelamar dengan Fast Review Drawer (target tinjau 30 detik): preview CV, tombol WhatsApp atau LinkedIn, atau Beri Masukan 1 baris maks 150 karakter; status pengajuan pending, contacted_via_chat, feedback_given. (5) Unit test schema lowongan dan pengajuan di src/features/lowongan/__tests__/. Catatan: data CV dari BK-08 sudah ada di branch ini; pakai ulang. Buat stub dev di src/app/api/v1/lowongan bila perlu.'

BRANCH[BK-10]=feat/BK-10-proyek-gigs
MSG[BK-10]='feat(proyek): tambah papan proyek, lamaran, dan manajemen pelamar'
TEXT[BK-10]='Tiket BK-10 (branch feat/BK-10-proyek-gigs): Papan Proyek (gigs P2P). Lanjutkan src/features/proyek/schemas/proyek-schema.ts yang sudah ada dan jangan hapus export yang ada. Target: src/features/proyek/, src/app/(portal)/alumni/(shell)/proyek/page.tsx, proyek/baru/page.tsx, proyek/[id]/page.tsx. Checklist: (1) 3 tab Papan Proyek, Proyek Saya, Lamaran Saya dengan filter searchParams (peran, tech stack, budget, status; bawaan status open). (2) Form Publikasikan Proyek: judul min 10 karakter, budget Transparent Range, kuota 1 sampai 10, deadline tidak boleh lewat. (3) Quick Apply: pitch maks 250 karakter plus 1 sampai 2 portofolio, tidak boleh melamar proyek sendiri atau dua kali. (4) Manajemen pelamar: Terima/Tolak; otomatis in_progress saat kuota penuh dan pelamar yang masih menunggu otomatis ditolak; Mulai Pengerjaan lebih awal jika minimal 1 diterima; Tandai Selesai dengan endorsement skill; Batalkan Proyek lewat ConfirmDialog; kontak WhatsApp hanya untuk pelamar yang diterima. (5) State machine open, in_progress, completed atau cancelled sebagai fungsi murni di service dengan unit test di src/features/proyek/__tests__/. Catatan: portofolio dari data CV sudah ada di branch ini; pakai ulang. Buat stub dev di src/app/api/v1/proyek bila perlu.'

[ $# -ge 1 ] || { echo "Pakai: bash alumni-run.sh BK-08 [BK-09 ...]"; exit 2; }
for t in "$@"; do
  [ -n "${BRANCH[$t]:-}" ] || { echo "Tiket tidak dikenal: $t (pilihan: BK-08 BK-09 BK-10)"; exit 2; }
done

# shellcheck disable=SC1090
source "$HOME/.nvm/nvm.sh" >/dev/null 2>&1 && nvm use 22 >/dev/null || { echo "Gagal memakai Node 22 lewat nvm."; exit 1; }
# shellcheck disable=SC1091
source "$HERE/alumni-aturan.sh"
cd "$REPO" || exit 1

for t in "$@"; do
  branch="${BRANCH[$t]}"
  echo "=== $t: $branch (Node $(node -v), dari branch $(git branch --show-current))"

  if [ -n "$(git status --porcelain)" ]; then
    echo "Tree tidak bersih, berhenti. Commit atau buang perubahan dulu:"; git status --short; exit 1
  fi

  if [ "${DRY:-0}" = "1" ]; then
    echo "[DRY] git checkout -b $branch; $TIM run --auto <${#TEXT[$t]} karakter tiket + ${#ATURAN} karakter aturan>; prettier; commit \"${MSG[$t]}\""
    continue
  fi

  if [ "$(git branch --show-current)" != "$branch" ]; then
    if git show-ref --verify --quiet "refs/heads/$branch"; then git checkout "$branch" || exit 1
    else git checkout -b "$branch" || exit 1; fi
  fi

  "$TIM" run --auto "${TEXT[$t]} Aturan: $ATURAN"
  code=$?
  if [ $code -ne 0 ]; then
    echo "tim-ai berhenti dengan kode $code (4 = menunggu keputusanmu: tim-ai resume <id> --note ...; 6 = butuh perhatian; 3 = manual)."
    echo "Tidak ada commit. Cek: $TIM status"
    exit $code
  fi

  npx prettier --write src e2e >/dev/null
  git add -A src e2e
  if git diff --cached --quiet; then echo "Tidak ada perubahan untuk di-commit."; exit 1; fi
  git commit -q -m "${MSG[$t]}" || { echo "Commit ditolak (husky/commitlint). Periksa pesan di atas."; exit 1; }
  echo "Commit lokal selesai untuk $t. Push sendiri: git push -u origin $branch"
done
