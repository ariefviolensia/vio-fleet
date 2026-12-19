# Riwayat Vio Fleet (fork Arif)

Dokumen ini mencatat apa yang berubah di Vio Fleet, bukti yang sudah ada, dan
apa yang belum terbukti. Terakhir diperbarui 19 Desember 2026.

Vio Fleet adalah fork pribadi dari
[Diehao / multi-agent-account-manager](https://github.com/ldjx7/multi-agent-account-manager)
karya **ldjx7**, berlisensi Apache-2.0. Semua kemampuan bawaan — kandang akun
AI yang terisolasi, proxy per akun, pelacakan kuota, antarmuka desktop dan
mobile — berasal dari proyek upstream itu. Tambahan di fork ini terutama
gateway lokal yang kompatibel dengan OpenAI, supaya akun-akun di dalam kandang
bisa dipakai alat lain di mesin yang sama, plus integrasi di sekitarnya.
Kredit penuh untuk ldjx7; fork ini tidak mengklaim pekerjaan upstream.

Aturan tetap fork ini: selalu merge upstream, jangan upgrade polos. Upgrade
polos ke versi bawaan akan menghilangkan jalur gateway dan integrasi fork.

## Versi mana yang dipakai

| Versi | Branch | Commit ujung | Status |
|---|---|---|---|
| `0.7.1-arif9` | `master` | `0ace2ce` | Rollback. Tidak diubah lagi. |
| `0.8.0-arif10` | `merge-upstream-v0.8.0` | `c88aaf6` | Selesai digantikan arif11. APK Android-nya terbukti jalan di HP. |
| `0.9.0-arif11` | `merge-upstream-v0.9.0` | `6fa4215` | **Dipakai sekarang** sebagai gateway di laptop. |
| APK awal | `android-apk` | `eb8dc43` | Jejak build APK pertama dari arif9. |

arif9 dan arif11 tidak boleh jalan bersamaan. Format penyimpanannya beda
(`accounts.json` melawan `accounts.db`) sehingga datanya akan bercabang, dan
keduanya juga berebut port gateway yang sama.

## Riwayat

### 11 Desember 2026 — fork dimulai, arif1 sampai arif7

Baseline-nya Diehao v0.7.0 (`cd2d411`, dicatat sebagai `98f47dd`). Hari yang
sama masuk tujuh tahap:

1. **Gateway akun** (`b246882`): model `muse-1..N` lewat gateway lokal, tool
   MCP `ask_account`, preset M365. Identitas aplikasi dipisah jadi
   `Diehao-Arif` (`fa26aa2`) supaya tidak menimpa instalasi upstream.
2. **Integrasi 9Router** (`43874e4`): tombol Suntik ke 9Router, patch
   9Router, dan suntik otomatis.
3. **Menu Proxy API** (`70b7731`): ambil, tes, dan connect proxy dari
   ProxyScrape, plus pendaftaran enam command gateway/router ke ACL Tauri.
4. **arif4** (`31bbb83`, `389e95d`): UI bahasa Inggris, streaming SSE,
   lampiran, task events, penerusan approval, sesi, dan pesan error upstream
   diterjemahkan. Routing mendahulukan akun yang sudah terautentikasi,
   melewati akun `logged_out`, dan menandai alias ganda.
5. **arif5** (`dc4430f`): chat Gemini, M365, dan Claude lewat WebView bisa
   diakses dari gateway.
6. **arif6** (`7f65d02`): antrean Video Factory, penjadwal kuota Flow, dan
   tool MCP video.
7. **arif7** (`8456203`): combo berlapis yang sadar kuota, katalog Magpie,
   dan pemetaan agent.

Repo GitHub disiapkan hari itu juga, dengan CI Windows dan audit rahasia yang
bersih (`0622199`).

### 12 Desember 2026 — arif8, arif9, APK pertama

- **arif8** (`ad21905`): gateway hanya mengirim pesan user terakhir, cooldown
  akun yang kena limit, timeout 75 detik.
- **arif9** (`0ace2ce`, versi `0.7.1-arif9`): heartbeat SSE supaya koneksi
  panjang tidak putus, dan `tools` dikunci keluar dari prompt gateway.
- **APK Android** (branch `android-apk`, `eb8dc43`): APK debug pertama jadi
  dari arif9, lengkap dengan catatan toolchain-nya.

Bukti di tahap ini: gateway menjawab, otorisasi Direct per akun berjalan
(tombol Direct di kartu akun sampai hijau — login web saja tidak cukup), dan
Inject ke 9Router terbukti di mesin kantor pada 14 Desember 2026.

### 16 Desember 2026 — merge upstream v0.8.0 jadi arif10

Merge `16e7165` menggabungkan arif9 (`0ace2ce`) dengan upstream v0.8.0
(`86049d6`), hasilnya `0.8.0-arif10`. Master arif9 tidak ditimpa. Dari
upstream masuk Liquid Glass UI, penyimpanan SQLite, dan extension overlay.
Analisa upstream dan SOP pasang berdampingan plus rollback ditulis di
`ANALISA-REA-V080.md` dan `SOP-PASANG-BERDAMPINGAN-ARIF10.md`.

Selisih fork terhadap bawaan saat itu sekitar 47 file, lebih dari 7.000 baris:
gateway yang kompatibel dengan OpenAI, `muse-auto` yang sadar kuota,
inject/patch 9Router, katalog Magpie, otorisasi Direct, cooldown, heartbeat
SSE, only-last-user, tool MCP `ask_account` dan `quota_status`, Video Factory,
menu Proxy API, jawaban lewat WebView, identitas `Diehao-Arif`, dan APK
Android.

### 17 Desember 2026 — portable arif10, APK di HP, merge v0.9.0 jadi arif11

- **Portable Windows arif10 jadi dan UI-nya jalan** di laptop. Pelajaran yang
  dibayar mahal: build wajib lewat Tauri resmi (`npx tauri build --no-bundle`)
  supaya UI tertanam di exe. Exe hasil `cargo build` polos masih mode dev dan
  menunjuk dev server lokal, jadi UI-nya gagal dimuat. Jangan rilis exe cargo
  polos.
- **APK arif10 aman di HP**: terpasang overlay, bisa dipakai mengetik
  langsung dari ponsel. Tes HP pertama lulus.
- **Koneksi ke GPA-Multi tersambung** di laptop: semua akun siap dan endpoint
  `/v1/models` gateway membalas 200.
- **Merge upstream v0.9.0** (`e0238c1`): arif10 (`c88aaf6`) digabung dengan
  upstream v0.9.0, hasilnya `0.9.0-arif11`. Tujuh konflik diselesaikan union
  supaya command fork dan upstream sama-sama terdaftar; `tsc` bersih dan ACL
  lolos. Dari upstream masuk ekstraksi dokumen, perbaikan protokol dan group
  chat, hook ekstensi Pro (plugin Pro-nya sendiri tidak open-source), dan
  pengelolaan perangkat akun. Perbaikan build-nya `7ebe491`
  (`extracted_text` di gateway).
- **Portable arif11 jadi** lewat Tauri `--no-bundle`, prosesnya hidup tanpa
  koneksi ke dev server.
- **Fix `localGateway`** (`a08cba5`): data akun lama yang belum punya field
  `localGateway` membuat arif11 gagal memuat akun (`missing field
  localGateway`). Sekarang field itu punya nilai default, dan sesudah backup
  database semua akun termuat lagi.
- **CI portable Windows** (`6fa4215`): workflow GitHub Actions
  `.github/workflows/build-windows.yml`.

Malam itu arif11 mengambil alih gateway di laptop, dan `muse-auto` terbukti
membalas chat lewat klien OpenCode. Pagi 18 Desember 2026 exe arif11 yang
sudah diperbaiki terbukti jalan memegang gateway.

### 19 Desember 2026 — label akun, tab Hub sedang dikerjakan

- **Dua entri akun labelnya tertukar** di database. Labelnya ditukar langsung
  di database sesudah backup ber-hash, sesi login tidak disentuh. Sesudahnya
  semua akun unik, tidak ada yang kembar. Catatan jujur: tukar label ini
  belum membuktikan pemetaan peserta di aplikasi pendamping sudah beres;
  verifikasi dua arah masih perlu sebelum jalur itu dipercaya penuh.
- **Tab Hub di dalam arif11 dan nyala otomatis sesudah logon sedang
  dikerjakan.** Belum terbukti, belum masuk branch mana pun saat dokumen ini
  ditulis. Jangan anggap fitur ini ada sampai ada bukti jalan dari layar.

## Yang belum terbukti

Bagian ini sengaja ditulis terang, supaya dokumen ini tidak jadi klaim kosong.

- **Tes `muse-auto` exact, MCP, dan kontrak GPA khusus arif11 belum tuntas.**
  Yang terbukti baru chat `muse-auto` membalas. Tes kontrak penuhnya menunggu
  jendela saat gateway boleh diganggu.
- **Nyala otomatis sesudah logon belum terbukti.** arif11 dan pendampingnya
  belum terbukti naik sendiri sesudah restart atau logon nyata. File exe ada
  bukan bukti autostart jalan.
- **Ceklis manual 63 item GPA dan Vio Fleet belum selesai.** Installer bersih
  gabungan sengaja ditahan sampai ceklis itu beres.
- **Tool calling native dari klien tidak jalan lewat gateway.** Gateway
  membuang field `tools` (memang dikunci keluar sejak arif9), jadi klien
  coding tidak bisa menjalankan loop tool-nya sendiri lewat `muse-auto`.
  Pembagiannya sekarang: `muse-auto` untuk tugas utuh, API lain untuk coding
  loop native.
- **Tab Hub dan autostart arif11 belum ada buktinya** (lihat 19 Desember di
  atas).
- **Fitur visual v0.9.0 belum dites satu-satu.** Yang lulus baru compile dan
  ACL; plugin Pro tidak open-source, jadi bagian itu tidak bisa dites di sini.

## Dokumen lain di repo

- `README-ARIF.md` — gambaran fork.
- `PERKEMBANGAN-ARIF10.md` — catatan perkembangan 17 Desember 2026, termasuk
  arif11.
- `ANALISA-REA-V080.md` — analisa upstream v0.8.0 sebelum merge.
- `SOP-PASANG-BERDAMPINGAN-ARIF10.md` — cara pasang berdampingan dan rollback
  ke arif9.
