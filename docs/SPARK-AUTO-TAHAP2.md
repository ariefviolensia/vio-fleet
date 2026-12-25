# spark-auto tahap 2 — satu login dua mode

Tanggal: 26 Desember 2026. Cabang `spark-auto-sidecar`.
Tahap 1 terbukti di laptop: gateway VioFleet menerbitkan
`spark-auto`, tes pesan + tool PASS lewat 9Router/Magpie.

## Temuan bedah kode (bukti)

### VioFleet

- `accounts.db` hanya metadata akun (`AccountRecord` tanpa cookie,
  tanpa email): `src-tauri/src/storage.rs:992-1036`. Cookie sesi
  hidup di profil WebView2 per akun
  `app_data_dir/profiles/<uuid>`
  (`session_manager/webview_lifecycle.rs:2343,2010-2013`), binding
  profil diverifikasi anti-串号 (`platform.rs:1685-1785`).
- Cookie bisa dibaca programatik dari Rust termasuk HttpOnly
  (`platform.rs:3525-3622`, `accounts_proxy.rs:1741-1898`) dan
  ditulis balik (`platform.rs:3361-3523`,
  `accounts_proxy.rs:1900-2050`). Secret mentah sudah hidup di
  memori proses pada jalur direct chat
  (`session_manager/direct_chat.rs:343-405`).
- `muse-auto` adalah combo 9Router (`router_inject.rs`), bukan
  pilihan gateway. Gateway menerbitkan model per akun, sibuk =
  antre mutex per `provider/uuid` (`account_gateway.rs:487-500`).
  Dispatch spark tahap 1 melewati mutex itu.
- Pola lifecycle sidecar ada di `singbox_sidecar.rs`: state
  tunggal, spawn `CREATE_NO_WINDOW`, Job Object kill-on-close
  (`platform.rs:4995-5080`), watchdog, `shutdown_all()` di
  `RunEvent::Exit` (`lib.rs:3773-3781`).

### Engine muse-web (MIT v0.8.1)

- Akun disimpan JSON plaintext `<dataDir>/accounts.json`,
  `handle -> {cookies, cookies_exp, label, created, generation,
  vm?}` (`engine/store.mjs:83`), tanpa enkripsi, mode 0600.
  Handle acak, VM ID field terpisah untuk dedup login.
- Engine bisa login dan jalan mandiri tanpa Magpie: entry
  `engine/main.mjs`, konfigurasi env saja, spawn detached,
  `MUSE_WEB_PARENT_PID` membuat engine mati mengikuti induk
  (`engine/parent.mjs:18-32`), stop rapi `POST /v1/shutdown`,
  port bentrok = proses baru exit(0) memakai engine lama
  (`engine/main.mjs:197-205`).
- `engine.key` dibuat engine sendiri di dataDir; klien membaca
  file itu sesudah health OK (`engine/paths.mjs:29-59`).
- `GET /v1/accounts` hanya `{id,label,expires}`; sibuk/kuota
  lewat `GET /v1/usage` per akun, sibuk in-memory, chat kedua
  akun sama = 429 `account_busy` (`engine/server.mjs:141,409-411`).
- Nol dependency npm; runtime Bun atau Node >=22 (WebSocket
  global); browser Chromium terpasang wajib. Bundel = 14 file
  `engine/*.mjs` + `LICENSE` (dua copyright MIT wajib ikut).
- **Tidak ada jalur resmi impor cookie eksternal.** Satu-satunya
  jalan akun masuk adalah login browser engine sendiri
  (`engine/main.mjs:97` satu-satunya pemanggil `store.add`).

## Kesimpulan satu login

Berbagi sesi WebView2 ke Chromium eksternal **tanpa secret
mentah berpindah tidak terbukti dari kode**: profil WebView2
eksklusif, tidak ada CDP eksternal, engine tidak punya impor
cookie. Yang terbukti mekanismenya adalah VioFleet membaca
cookie akunnya sendiri lalu menyuntikkannya ke engine — itu
transfer secret antarproses, hanya bisa dijanjikan tidak
persisten/tidak terlog, bukan "tanpa secret". Menulis
`accounts.json` engine manual di luar kontrak upstream dan
berisiko saling menimpa rotasi cookie; tidak dilakukan.

Pengganti terdekat yang aman dan dikerjakan tahap 2 increment
ini: **login engine sekali dari VioFleet** memakai dataDir
engine yang sama (`%APPDATA%\muse-web`), sehingga login yang
sudah ada tetap terpakai, VioFleet yang spawn/stop engine, dan
akun engine dipetakan ke akun VioFleet. Satu login harfiah
(cookie webview -> engine in-memory) butuh keputusan keamanan
eksplisit Arif + endpoint injeksi baru di engine; dicatat
sebagai increment berikutnya, bukan dikarang sekarang.

## Increment yang diimplementasikan

1. **Bundel engine MIT** di `src-tauri/spark-engine/` (14 file
   `engine/*.mjs` + `LICENSE`), tertanam di binary via
   `include_str!`, dimaterialkan ke
   `%APPDATA%\diehao-spark\engine\` saat spawn pertama.
2. **Lifecycle oleh VioFleet** (`spark_sidecar::ensure_engine`):
   health dulu; engine yang sudah hidup (punya Magpie) diadopsi
   dan tidak dibunuh. Bila mati, VioFleet spawn sendiri:
   runtime dicari dari `VIO_SPARK_RUNTIME`, cache Bun Magpie
   `%USERPROFILE%\.cache\magpie\bun\*\magpie-bun.exe`, lalu
   `bun`/`node` di PATH; tidak ada unduhan diam-diam.
   Env: `MUSE_WEB_PARENT_PID=<pid VioFleet>` (engine mati
   mengikuti VioFleet), `MUSE_WEB_PREWARM=0` (hemat RAM laptop
   2 core), port mengikuti `VIO_SPARK_ENGINE_URL`.
   `shutdown_all()` di `RunEvent::Exit`: hanya engine yang
   di-spawn VioFleet yang di-stop (`POST /v1/shutdown`, lalu
   kill+wait); engine adopsi dibiarkan.
3. **Pemetaan akun**: file `spark-accounts.json` di samping
   `engine.key` (atau `VIO_SPARK_ACCOUNT_MAP`), format
   `{"muse:<uuid-viofleet>": "<handle-engine>"}`. Selector
   `spark/<alias>` dan urutan failover menghormati pemetaan;
   tanpa file, perilaku tahap 1 (id/label engine).
4. **Sibuk gabungan sisi spark**: akun engine yang sedang
   melayani request spark ditandai sibuk in-memory dan
   dilewati urutan failover selama ada akun bebas, mengurangi
   429 `account_busy` antar request spark. Penyatuan penuh
   dengan mutex personal menunggu pemetaan terisi + keputusan
   satu login; tabrakan dengan `muse-web/muse-spark` langsung
   (di luar VioFleet) tetap mungkin karena akun engine sama.

## Belum terbukti / berikutnya

- Build Windows + tes laptop increment ini (spawn saat engine
  mati, adopsi saat engine Magpie hidup, tutup VioFleet engine
  ikut mati, engine adopsi tidak ikut mati).
- Login engine dari UI VioFleet (tombol -> `POST /v1/login` +
  poll) — backend engine sudah mendukung, UI belum dibuat.
- Satu login harfiah via transfer cookie in-memory: keputusan
  keamanan Arif dulu.
- Scheduler kuota gabungan dua mode.
