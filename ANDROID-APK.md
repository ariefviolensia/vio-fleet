# Vio Fleet Android APK — status fork

Branch `android-apk` dari arif9 (`0ace2ce`). Master tidak diubah.

## Kelayakan: tinggi, upstream sudah mobile-aware

- Tauri 2.12.6, `bundle.android.minSdkVersion: 24` sudah ada di `tauri.conf.json`.
- `src-tauri/src/lib.rs` punya `#[cfg_attr(mobile, tauri::mobile_entry_point)]` dan cabang `#[cfg(mobile)]`.
- `Cargo.toml` sudah memisah dependensi desktop vs android/ios (rusqlite/tray/arboard hanya desktop; reqwest rustls untuk mobile).
- Ada `singbox_mobile.rs`. Fitur Windows-only (inject 9Router DB, tray, GPA) harus diguard `cfg(not(mobile))` saat build pertama mengungkap error.

## Penghambat build saat ini (terverifikasi 12 Des 2026)

Tidak ada Android SDK/NDK di tiga mesin:
- VM Muse: tidak ada java/cargo/rustc di PATH, tidak ada SDK. Ada Temurin JDK 25 di `~/workspace/tools/jdk-25` (kemungkinan terlalu baru untuk Gradle/AGP; aman JDK 17/21).
- Laptop grabo: `AppData\Local\Android\Sdk` tidak ada.
- arief-1: SDK dan Android Studio tidak ada; ada Temurin JDK 21.

`npx tauri android init` gagal persis: `failed to run 'cargo metadata' ... No such file or directory`.

## Toolchain yang perlu dipasang (butuh izin Arif, unduhan besar)

Pilihan A — VM Muse (Linux, 146 GB bebas, RAM 7 GB):
1. rustup + target `aarch64-linux-android` (+ `armv7-linux-androideabi`, `x86_64-linux-android` opsional) — ~300 MB.
2. Android cmdline-tools — ~130 MB.
3. SDK packages: platform-tools, platforms;android-35, build-tools;35.0.0 — ~300 MB.
4. NDK 27 LTS — unduhan ~700 MB, terpasang ~2 GB.
5. JDK 21 Temurin — ~200 MB (JDK 25 yang ada dicoba dulu).

Total unduhan ±1,5 GB. Build pertama Rust Android diperkirakan 20–40 menit di VM 4 CPU.

Pilihan B — arief-1 (Windows, JDK 21 sudah ada, mesin build Rust terbukti):
SDK + NDK yang sama ±1,2 GB unduhan, rustup target android. Build kemungkinan lebih cepat.

Rekomendasi: Pilihan A di VM, tidak membebani PC kantor/laptop, APK tinggal dikirim.

## Sesudah toolchain terpasang

```bash
export JAVA_HOME=<jdk21>
export ANDROID_HOME=$HOME/Android/Sdk
export NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018
cd ~/workspace/diehao-arif
npx tauri android init
npx tauri android build --debug --apk
```

APK debug signed siap instal: `src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`.

## Fitur di Android (perkiraan, verifikasi sesudah build)

- Jalan: UI akun, login WebView Muse/Gemini, kuota, chat akun.
- Tidak jalan / perlu adaptasi: inject 9Router (tidak ada 9Router di HP), gateway 19733 hanya localhost HP, tray, GPA-Multi, WebView otomasi desktop.
- Gateway di HP tetap berguna untuk aplikasi lain di HP yang sama via 127.0.0.1:19733.

## Hasil build 12 Des 2026 (VM Muse, izin Arif)

APK debug JADI: `app-universal-debug.apk` 330 MB, package `com.arif.diehaoarif`,
versionName `0.7.1-arif9`, minSdk 24, targetSdk 36, arm64.
SHA-256 `2167167d2986c61b16fa305da77ddc7f04282912b24277b34e84255c262928f1`.
Salinan: `~/workspace/your_files/vio-fleet-android-debug.apk`.

Toolchain terpasang di `~/workspace/tools/`: JDK 21, Android SDK
(platform 35+36, build-tools 35+36), NDK 27.2.12479018, Go 1.25.5,
rustup target android. Env: `source ~/workspace/tools/android-env.sh`.

Jebakan VM (penting untuk build ulang):
- sdkmanager/Gradle tidak bisa lewat egress proxy (auth). SDK diunduh zip
  langsung dl.google.com; dependensi Gradle diprefetch ke file repo lokal
  `~/workspace/tools/maven-cache` + init.gradle di GRADLE_USER_HOME.
- Gradle daemon butuh `-Djava.net.preferIPv4Stack=true` (GRADLE_OPTS),
  tanpa itu "Could not dispatch a message to the daemon".
- compileSdk/targetSdk diturunkan 37 -> 36 (platform 37 belum ada zip publik).
- buildSrc repositories diarahkan ke file repo lokal (gen/ tidak ter-track git).
- SingBox mobile butuh Go di PATH.

Build ulang: `~/workspace/tools/build-apk.sh` (tauri android build --debug --apk --target aarch64).
Belum terverifikasi di HP: login WebView, kuota, gateway localhost, chat akun.
