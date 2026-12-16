# SOP Pasang Berdampingan arif10 + Rollback arif9
Tanggal: 16 Des 2026. Branch merge-upstream-v0.8.0, merge 16e7165, laporan REA fee0238.

Fitur arif9 utuh: gateway muse-auto/diehao, inject+patch 9Router, Direct auth, cooldown, heartbeat SSE, only-last-user, Video Factory, Proxy API, WebView chat Gemini/M365/Claude, identitas com.arif.diehaoarif.
Bentrok SQLite/UI: storage JSON lama ke SQLite rusqlite, session_manager pecah 13 modul, Liquid Glass UI, extension overlay. Risiko: akun lama tidak terbaca, sesi login hilang, gateway method pindah arif_gateway.rs.

Checkpoint:
1. Backup data arif9 + catat versi/hash portable dan APK lama. Jangan uninstall, jangan clear data.
2. Pasang berdampingan: portable arif10 folder terpisah, gateway port sama jangan jalan bersamaan. APK overlay signing sama.
3. Tes akun lama terbaca, login WebView, kuota, chat exact arif10-ok, restart uji SQLite.
4. Tes Direct hijau, inject 9Router, muse-auto exact, cooldown/heartbeat.
5. Lulus semua: jadikan utama. Gagal: rollback tutup arif10, jalankan portable arif9 lama, APK install ulang arif9 kecil, data backup dipulihkan, catat item gagal + screenshot.

Tanpa secret, tanpa keystore di dokumen ini.
