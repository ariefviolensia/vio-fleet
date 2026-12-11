# Diehao fork Arif

Fork dari Diehao v0.7.0 (`ldjx7/multi-agent-account-manager`,
Apache-2.0, commit upstream `cd2d411`). Tujuan: akun-akun Diehao
bisa dipanggil AI agent lain sebagai model per akun
(`muse-1`..`muse-10`, `gemini-1`..N, `m365-1`..N, `claude-1`..N)
lewat 9Router/Magpie/Hermes/OpenBot, tanpa kehilangan menu tambah
akun, proxy per akun, dan kuota bawaan Diehao.

Commit baseline upstream dan commit patch Arif dipisah agar merge
update upstream tetap mudah.

## Yang ditambah fork ini

1. **Gateway akun OpenAI-compatible** `src-tauri/src/account_gateway.rs`
   - `GET http://127.0.0.1:19733/v1/models` — model per akun urut
     urutan akun, metadata provider/alias/kuota/status login.
     Tanpa cookie/token akun.
   - `POST http://127.0.0.1:19733/v1/chat/completions` — body
     OpenAI biasa (`model`, `messages`), balasan
     `chat.completion` non-stream.
   - Bearer token wajib. Token dibangkitkan saat pertama jalan dan
     disimpan di settings store lokal (`accountGateway.token` di
     `accounts.json` folder data aplikasi). Port dan saklar di
     settings yang sama (`accountGateway.port`, `.enabled`);
     command Tauri `get_account_gateway_status` /
     `update_account_gateway_server` untuk UI.
   - Antrean per akun: satu tugas aktif per akun, akun lain paralel.
   - Timeout default 300 detik, bisa dioverride per request dengan
     field tambahan `diehao_timeout_secs` (10–900).
2. **Tool MCP akun** di server MCP lokal yang sudah ada
   (`http://127.0.0.1:19732/mcp`, token Bearer server MCP):
   `ask_account`, `list_accounts`, `quota_status`, sejajar 9
   desktop tool. Tool akun tidak digerbangi saklar computer-use.
   Server MCP lokal harus diaktifkan dulu di pengaturan Diehao.
3. **Preset situs Copilot M365** di menu tambah akun situs kustom:
   masuk `https://m365.cloud.microsoft/chat`, host login
   Microsoft diizinkan. Akun M365 muncul sebagai model `m365-1`..N.

## Batas jujur tahap ini

- Hanya provider native (Muse, Hark, Cue, ChatGPT Dot, Doubao)
  yang bisa menjawab lewat gateway/MCP, memakai jalur direct chat
  bawaan Diehao. Akun situs kustom (Gemini, Claude, M365,
  ChatGPT web) terdaftar sebagai model dan kuota/login/proxy-nya
  terkelola, tetapi `chat/completions`/`ask_account` menjawab
  **501** sampai jalur otomasi WebView untuk situs kustom dibangun.
- Streaming belum didukung; kirim `stream: false`.
- `messages` diratakan menjadi satu prompt; utas direct chat akun
  bersifat stateful sehingga riwayat menumpuk di utas akun.
- Lampiran/tool-calling OpenAI belum diterjemahkan.
- Approval tool dari akun Muse bisa membuat request menunggu
  sampai timeout; setujui di jendela Diehao atau aktifkan
  auto-approve sesuai kebijakan Arif.
- Gateway hanya bind `127.0.0.1`. Untuk akses dari mesin lain
  pakai Tailscale Serve, jangan buka ke publik.

## Build Windows (laptop/PC Arif)

Prasyarat: Rust stable (rustup), Node.js LTS, Visual Studio Build
Tools (MSVC), WebView2 Runtime.

```bat
cd diehao-arif
npm ci
npm run build
cd src-tauri
cargo build --release
```

Installer Tauri (NSIS) bila Tauri CLI tersedia:

```bat
npm run tauri build
```

Hasil exe di `src-tauri\target\release\`, installer di
`src-tauri\target\release\bundle\nsis\`. Jangan timpa instalasi
Diehao yang sedang dipakai sebelum hasil fork terbukti; jalankan
exe fork terpisah dan login 1 akun uji dulu.

## Injek ke 9Router

1. Jalankan fork, pastikan gateway hidup:
   `GET http://127.0.0.1:19733/v1/models` dengan header
   `Authorization: Bearer <token gateway>`.
2. Di 9Router tambah provider OpenAI-compatible:
   - Base URL: `http://127.0.0.1:19733/v1`
   - API key: token gateway di atas.
   - Model: `muse-1`, `muse-2`, ... sesuai daftar `/v1/models`.
3. Buat combo di 9Router, mis. `muse-auto` berisi
   `muse-1 -> muse-2 -> muse-3` sebagai fallback kuota, dan
   `gemini-video` untuk akun Gemini berkuota Flow (chat gateway
   Gemini masih 501; combo ini untuk tahap otomasi WebView).
4. Magpie: petakan agent ke model/combo itu, mis.
   `magpie <agent> 9router/muse-auto` sesuai sintaks Magpie
   terpasang; simpan sebagai profil snapshot.

Contoh panggilan langsung:

```bat
curl http://127.0.0.1:19733/v1/chat/completions ^
  -H "Authorization: Bearer <token gateway>" ^
  -H "Content-Type: application/json" ^
  -d "{\"model\":\"muse-1\",\"messages\":[{\"role\":\"user\",\"content\":\"balas: muse-1-ok\"}]}"
```

Contoh MCP (Hermes/OpenBot): daftarkan server HTTP
`http://127.0.0.1:19732/mcp` dengan Bearer token MCP lokal,
lalu panggil tool `ask_account` dengan
`{"model":"muse-1","prompt":"balas: muse-1-ok"}`.

## Verifikasi tahap 1

- Frontend: `npm ci` + `npm run build` di VM lulus (exit 0).
- Unit test pemetaan model ada di `account_gateway.rs`
  (`cargo test account_gateway`).
- Compile Rust penuh dan uji akun nyata dilakukan di laptop
  Windows karena VM tidak punya toolchain GUI/WebView2 Windows.

## Tahap 2: tombol Suntik ke 9Router + Patch 9Router

Form provider 9Router menolak Base URL localhost ("URL not allowed"),
jadi aplikasi menyuntik langsung ke database 9Router
(`%APPDATA%\9router\db\data.sqlite`): backup dulu, upsert node
openai-compatible prefix `diehao` + koneksi apikey token gateway,
combo `muse-auto` fallback `diehao/muse-1 -> diehao/muse-2 -> ...`.
Idempotent, model muncul tanpa restart 9Router.

Cara pakai: buka modal Brain tab MCP, bagian "9Router — Suntik &
Patch". Tombol **Suntik ke 9Router** mendaftarkan/memutakhirkan
provider. Tombol **Patch 9Router** untuk sesudah 9Router update:
suntik ulang provider/combo + patch cookie `__Host-*` Muse Web
(port dari patch-muse-host-cookie.ps1), backup dulu, restart 9Router
agar patch cookie aktif. Saklar suntik otomatis default nyala:
saat aplikasi jalan dan 9Router lokal terdeteksi, provider/combo
yang belum mutakhir disuntik diam-diam.
