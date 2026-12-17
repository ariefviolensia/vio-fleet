# Perkembangan arif10 — 17 Des 2026

## Status
- Branch `merge-upstream-v0.8.0`, merge `16e7165` (arif9 `0ace2ce` + upstream v0.8.0 `86049d6`), versi `0.8.0-arif10`. Master arif9 tidak ditimpa.
- Portable Windows JADI dan UI jalan di laptop Arif: `Diehao-Arif-portable-arif10.exe` 54.400.000 byte, SHA-256 `72F5C7DFB5B204371BC0DF4292ADD33BC4DA8DDAE2D5D8168E79C5B0BB244709`.
- Build wajib Tauri resmi `npx tauri build --no-bundle` (TAURI:0). Exe copy `cargo build` polos mode dev menunjuk `devUrl http://localhost:1420` dan UI ERR_CONNECTION_REFUSED; jangan rilis exe cargo polos.
- APK arif10 86 MB SHA-256 `6c95dfdc…e2c1`, signing sama APK kecil arif9, overlay bisa, belum tes Poco X6.
- Koneksi GPA laptop tersambung: token gateway GPA disamakan dari database 9Router, Vio 10/10 akun ready, gateway `/v1/models` 200.
- Belum: 4 tes kontrak arif10 (gateway/muse-auto/MCP/GPA) menunggu arif9 berhenti, port 19733 sama. Tes APK di HP.

## Fork vs bawaan Diehao
Bawaan v0.8.0: kandang akun, Liquid Glass UI, SQLite storage, extension overlay, session_manager modular.
Tambahan fork (47 file, +7.085 baris): gateway OpenAI-compatible 19733, muse-auto quota-aware, inject/patch 9Router, Magpie catalog, Direct authorization, cooldown, SSE heartbeat, only-last-user, MCP ask_account/quota_status, Video Factory, Proxy API, WebView answering, identitas Diehao-Arif, APK Android.
Upgrade polos ke bawaan menghilangkan jalur gateway itu; selalu merge, jangan timpa.
