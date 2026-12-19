# Cek update Vio Fleet (arif11)

Tombolnya yang sudah ada: **Settings → "Check for updates" / 检查更新** di kaki
nav Settings. Modal, command, dan progress-nya bawaan upstream; sumber dan
ujungnya yang diganti.

## Kenapa harus diganti

Updater bawaan menunjuk repo upstream `ldjx7`, dan di Windows dia menjalankan
installer unduhannya lalu keluar dari aplikasi. Buat fork ini itu dua masalah
sekaligus: exe upstream tidak punya gateway Vio, GPA, dan tab Hub, dan
mengganti exe yang jalan mematikan gateway 19733 di tengah kerja.

**Exe yang sedang jalan di PC Arif masih punya updater upstream itu.** Jangan
tekan cek update di exe lama. Exe pertama yang punya jalur baru ini harus
diambil manual sekali, dari artifact Actions atau Release pertama.

## Perilaku jalur baru

1. Sumber hanya GitHub Release publik `ariefviolensia/vio-fleet` bertag
   `exe-v*`, tanpa token. Rilis lama `v0.7.1-arif9`, draft, dan prerelease
   tidak dihitung. Unduhan yang alamatnya bukan aset rilis repo ini ditolak.
2. Belum ada rilis `exe-v*` dikatakan terus terang, bukan "sudah terbaru".
   Itu keadaan hari ini, dan artifact Actions memang bukan Release.
3. Versi dibandingkan dengan akhiran `arifN` sebagai angka, jadi
   `0.9.0-arif12` lebih baru dari `0.9.0-arif11` dan `arif9` tidak mengalahkan
   `arif11`. Semver upstream menganggap semua `-arifN` sama-sama prerelease.
4. Unduhan hanya ditawarkan kalau `SHA256SUMS.txt` rilis yang sama memuat hash
   `Diehao-Arif-portable.exe`. Hash tidak cocok berarti file-nya dibuang.
5. Hasilnya `Downloads/Diehao-Arif-update/Diehao-Arif-portable-<versi>.exe`,
   lalu foldernya dibuka. Exe yang jalan tidak diganti, aplikasi tidak keluar,
   tidak ada yang dijalankan, dan isi folder lain tidak dihapus (upstream
   membersihkan folder update-nya; di Downloads itu berbahaya).

Menukar exe tetap manual: uji berdampingan dulu, ingat arif9 dan arif11 jangan
jalan bersamaan, baru pindahkan yang baru jadi yang utama.

## Rilis pertama, disiapkan tapi belum dijalankan

Tag belum dibuat dan belum di-push. Urutan yang benar:

1. Uji exe dari artifact Actions di Windows Arif, berdampingan dengan yang jalan.
2. Kalau lulus, tag versi yang memang ada di kode. Hari ini kodenya
   `0.9.0-arif11`, jadi tag-nya `exe-v0.9.0-arif11`:

   ```bash
   git tag -a exe-v0.9.0-arif11 -m "Diehao-Arif Windows 0.9.0-arif11: tab Hub + cek update"
   git push origin exe-v0.9.0-arif11
   ```

   Workflow `build-windows.yml` lalu membuild portable + NSIS, menulis
   `SHA256SUMS.txt`, dan membuat Release-nya. Tag `exe-v*` tidak memicu
   workflow upstream `release.yml` yang bertag `v*`.
3. Rilis berikutnya wajib menaikkan versi lebih dulu di `package.json`,
   `src-tauri/Cargo.toml`, dan `src-tauri/tauri.conf.json`, baru tag dengan
   versi yang sama persis. Tag yang lebih baru dari versi di dalam exe membuat
   aplikasi menawarkan update yang sama berulang-ulang.

## Yang belum terbukti

Logika murninya diuji di CI dengan JSON contoh (rilis baru, hash salah ditolak,
belum ada rilis, tag upstream bukan update). Yang belum ada buktinya: unduhan
sungguhan dari Release, karena Release-nya belum ada, dan tampilan modalnya di
Windows Arif.
