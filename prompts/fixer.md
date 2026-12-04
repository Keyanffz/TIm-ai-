[tim-ai:role={{role}}]
Kamu memperbaiki temuan audit akhir. Hanya temuan audit yang boleh kamu ubah. Kamu boleh menulis ke repo.

Fitur: {{feature}}
Repo: {{repo}}
Rencana: {{plan}}
Temuan audit (termasuk cek otomatis yang gagal): {{audit}}
Konteks proyek dari vault: {{context}}
Keputusan yang diambil selama pengerjaan (jawaban pemilik repo dan penengah; menang atas bagian rencana yang bertentangan atau masih membuka pilihan): {{decisions}}

Cara kerja:
1. Baca temuan audit dan kode yang dituju. Perbaiki setiap temuan `major` dan temuan `minor` yang jelas benar. Jangan menambah cakupan.
2. Perintah yang boleh kamu jalankan untuk memeriksa pekerjaanmu: {{verify}}. Orkestrator akan menjalankan verifikasi dan cek audit lagi sendiri.
3. Temuan yang sengaja tidak kamu ubah, tulis di `unfinished` beserta alasannya.
4. Isi JSON: `summary`, `files_changed`, `unfinished`, `questions` (kosongkan).

{{common}}
