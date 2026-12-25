# spark-auto — Muse Spark mentah ber-tool (tahap 1 sidecar)

Tanggal: 25 Desember 2026. Cabang fitur `spark-auto-sidecar`, basis `merge-upstream-v0.9.0` b62b8ca. Master arif9 tidak disentuh.

## Apa ini

Gateway VioFleet (19733) menerbitkan model baru:

- `spark-auto` — akun engine dipilih gateway, failover saat 429.
- `spark/<akun>` — akun engine tertentu (cocok id atau label), sisanya failover.

Request Chat Completions diteruskan utuh ke engine muse-web sidecar
(`127.0.0.1:18611`, plugin magpie-muse-web v0.8.1 MIT), termasuk
`tools`/`tool_choice`. Engine mewajibkan header `X-Muse-Account`;
gateway mengambil `GET /v1/accounts`, memilih akun, mencoba akun
berikutnya saat 429/503. Status dan body engine diteruskan apa
adanya. Streaming dibungkus SSE satu chunk (content/tool_calls utuh);
streaming token-per-token belum di tahap 1.

Beda dengan `muse-auto`: muse-auto dijawab Muse personal utuh dan
tool agent diabaikan. spark-auto dijawab Spark mentah dan tool agent
(Claude Code/OpenCode/Hermes) dieksekusi agent itu sendiri.

## Konfigurasi

| Env | Default |
|---|---|
| `VIO_SPARK_ENGINE_URL` | `http://127.0.0.1:18611` |
| `VIO_SPARK_ENGINE_KEY` | — (tidak dicetak di log) |
| `VIO_SPARK_ENGINE_KEY_FILE` | `%APPDATA%\muse-web\engine.key` / `~/.local/share/muse-web/engine.key` |

`spark-auto` hanya muncul di `GET /v1/models` bila engine.key
ditemukan. Lewat 9Router namanya `diehao/spark-auto` sesudah inject
provider diehao membaca ulang daftar model gateway.

## Batas tahap 1

- Engine masih dijalankan Magpie/plugin; VioFleet belum spawn/stop
  proses engine, hanya health-check (`spark_sidecar::health`) + proxy.
- Pemetaan akun VioFleet <-> akun engine belum ada (tahap 2 satu
  login), jadi pemilihan akun memakai daftar engine, bukan scheduler
  kuota VioFleet. Kuota yang sama dipakai dua mode belum dihitung
  gabungan.
- Teks saja, konteks 128K, konkurensi 1 per akun, tool call
  prompt-based (kadang meleset, repair turn di engine).

## Tes

Modul `spark_sidecar` dites sebagai crate mandiri di VM Linux
(mock engine HTTP dummy): 4/4 PASS — deteksi model, urutan akun
selector, 503 belum terkonfigurasi, dan forward tools + failover
429 ke akun kedua membalas `tool_calls` cek_status.

`cargo check` crate penuh di VM gagal di dependensi sistem Tauri
(`gdk-3.0` tidak ada), bukan di kode ini. Build Windows + tes
kontrak gateway tetap wajib sebelum pasang ke laptop.

## Pasang dan rollback

Pasang: build cabang ini (GitHub Actions Windows), jalankan
berdampingan sesuai SOP arif10, pastikan plugin muse-web login dan
engine hidup, lalu tes `diehao/spark-auto` dari 9Router/Magpie dan
tool round trip di Claude Code. Empat tes kontrak lama + gate
kelima spark-auto tool_use harus PASS sebelum mengganti yang jalan.

Rollback: kembali ke exe arif11-fixed/arif9; tidak ada perubahan
data/accounts.db di tahap ini, spark-auto hilang dari /v1/models
dan jalur muse-auto tidak berubah.
