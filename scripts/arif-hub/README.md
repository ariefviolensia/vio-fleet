# Tab Hub + Hub nyala otomatis (arif11)

Muse Team Hub tampil sebagai tab **Hub** di Diehao, dan Hub menyala sendiri
dalam tiga keadaan: saat logon Windows, saat Diehao dibuka, dan saat tab Hub
diklik. Hub tetap program terpisah; tidak ada kode Hub yang digabung ke sini.

## Kenapa bukan iframe

CSP halaman manager menolak origin Hub (`frame-src 'self' data: blob:`), dan
melonggarkannya berarti melemahkan halaman yang memegang seluruh IPC akun.
Tab ini memakai child webview eksternal, sama seperti webview akun. Capability
manager `local: true` dan hanya untuk webview `manager`, jadi halaman Hub
tidak bisa memanggil command Tauri apa pun. Tautan keluar dibuka di browser,
bukan menimpa Hub.

## Config lokal

Repo ini public, jadi alamat mesin dan folder tidak ada di kode. Diehao dan
skrip autostart membaca file yang sama, dicari berurutan: `$ARIF_HUB_CONFIG`,
`hub-config.json` di folder exe, lalu `%USERPROFILE%\arif-hub\hub-config.json`.
Contohnya di `hub-config.example.json`. Tanpa config, tab Hub bilang terus
terang bahwa Hub belum dikonfigurasi, bukan menampilkan halaman kosong.

## Perilaku start

1. Probe TCP mentah ke `url` (bukan reqwest, supaya proxy sistem tidak ikut).
   Hidup berarti HTTP 200 **dan** isinya Muse Team Hub.
2. Port dipegang program lain: berhenti dan laporkan. Proses asing tidak
   pernah dimatikan.
3. Mati: `pythonw` dijalankan detached tanpa jendela CMD, lalu ditunggu
   sampai HTTP 200. Hub yang keluar cepat dicoba lagi, karena alamat bind-nya
   bisa telat muncul sesudah logon.
4. Satu kunci per proses Diehao, jadi ensure saat aplikasi dibuka dan klik tab
   yang berdekatan tidak start dua kali. Bind port sendiri jadi kunci antar
   proses.

`Diehao-....exe --hub-ensure` dan `--hub-status` menjalankan jalur yang sama
tanpa GUI dan mencetak JSON. Itu cara mengujinya dari SSH.

## Autostart logon

`Arif-Hub.vbs` di folder Startup memanggil `nyalakan-hub.pyw` tersembunyi.
Task Scheduler tidak dipakai: di PC Arif task-nya pernah macet Queued,
sedangkan VBS di Startup sudah terbukti untuk 9Router. Skripnya mencoba sampai
empat menit, menulis `autostart.log`, dan keluar sendiri.

Cabut autostart: hapus `Arif-Hub.vbs` dari folder Startup. Selesai, tidak ada
service atau registry yang perlu dibersihkan.

## Batas yang perlu diketahui

- Login Hub di tab ini sesi WebView2 sendiri, terpisah dari browser. Arif
  perlu masuk sekali di tab Hub; sesudah itu tokennya tersimpan di profil
  webview Diehao.
- Lampiran Hub tetap hanya nama, ukuran, dan hash yang ikut ke akun Vio. Tab
  ini tidak mengubah itu.
