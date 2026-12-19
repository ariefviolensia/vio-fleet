// Cek update fork Arif (arif11).
//
// Updater bawaan upstream menunjuk repo ldjx7 dan, di Windows, menjalankan
// installer unduhannya lalu keluar. Buat fork ini dua-duanya salah: exe
// upstream tidak punya fitur Arif (gateway Vio, GPA, tab Hub), dan mengganti
// exe yang sedang jalan akan mematikan gateway 19733 di tengah kerja.
//
// Jadi jalur yang ada dipakai ulang (command, modal, progress-nya sama),
// tapi sumber dan ujungnya diganti:
//   1. Sumber hanya GitHub Release publik ariefviolensia/vio-fleet bertag
//      `exe-v*`, tanpa token. Rilis lama `v0.7.1-arif9` dan tag upstream
//      tidak ikut, karena isinya bukan exe arif11.
//   2. Belum ada rilis `exe-v*` dikatakan terus terang, bukan "sudah terbaru".
//   3. Unduhan wajib cocok SHA-256 dari SHA256SUMS.txt rilis yang sama.
//      Hash tidak ada atau tidak cocok berarti file dibuang, bukan dipasang.
//   4. Hasilnya exe berversi di Downloads/Diehao-Arif-update/. Exe yang
//      jalan tidak disentuh, aplikasi tidak keluar, tidak ada yang dijalankan.
//      Menukar exe tetap keputusan Arif sesudah uji berdampingan.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use tauri::AppHandle;
#[cfg(desktop)]
use tauri::Emitter;
use url::Url;

const ARIF_REPO: &str = "ariefviolensia/vio-fleet";
const ARIF_RELEASES_API_URL: &str =
  "https://api.github.com/repos/ariefviolensia/vio-fleet/releases?per_page=30";
const RELEASES_PAGE_URL: &str = "https://github.com/ariefviolensia/vio-fleet/releases";
const ARIF_TAG_PREFIX: &str = "exe-v";
const ARIF_PORTABLE_ASSET: &str = "Diehao-Arif-portable.exe";
const ARIF_SUMS_ASSET: &str = "SHA256SUMS.txt";

static UPDATE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct UpdateLockGuard;

impl UpdateLockGuard {
  fn try_acquire() -> Result<Self, String> {
    if UPDATE_IN_FLIGHT
      .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
      .is_err()
    {
      return Err("Unduhan update lain masih berjalan.".to_string());
    }
    Ok(Self)
  }
}

impl Drop for UpdateLockGuard {
  fn drop(&mut self) {
    UPDATE_IN_FLIGHT.store(false, AtomicOrdering::SeqCst);
  }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
  pub current_version: String,
  pub latest_version: String,
  pub has_update: bool,
  pub release_notes: String,
  pub pub_date: Option<String>,
  pub download_url: Option<String>,
  pub sha256: Option<String>,
  pub filename: Option<String>,
  pub size: Option<u64>,
  pub release_page_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateRequest {
  pub version: String,
  pub download_url: String,
  pub sha256: Option<String>,
  pub filename: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateOutcome {
  pub status: String,
  pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
  pub stage: String,
  pub downloaded: u64,
  pub total: Option<u64>,
  pub percent: Option<u8>,
  pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
  tag_name: String,
  #[serde(default)]
  body: Option<String>,
  #[serde(default)]
  published_at: Option<String>,
  #[serde(default)]
  html_url: Option<String>,
  #[serde(default)]
  draft: bool,
  #[serde(default)]
  prerelease: bool,
  #[serde(default)]
  assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
  name: String,
  browser_download_url: String,
  size: u64,
}

fn clean_version(raw: &str) -> &str {
  raw.trim().trim_start_matches(['v', 'V'])
}

/// `exe-v0.9.0-arif12` -> `0.9.0-arif12`. Tag lain bukan rilis exe Arif.
fn arif_release_version(tag: &str) -> Option<String> {
  let version = tag.trim().strip_prefix(ARIF_TAG_PREFIX)?.trim();
  if version.is_empty() {
    return None;
  }
  Some(version.to_string())
}

#[derive(Debug, Eq, PartialEq)]
struct ParsedVersion {
  nums: Vec<u64>,
  suffix: String,
}

fn parse_version(raw: &str) -> ParsedVersion {
  let no_prefix = clean_version(raw);
  let no_build = no_prefix.split('+').next().unwrap_or(no_prefix);
  let (core, suffix) = match no_build.split_once('-') {
    Some((c, pre)) => (c, pre.trim().to_string()),
    None => (no_build, String::new()),
  };
  let nums = core
    .split('.')
    .map(|seg| seg.trim().parse::<u64>().unwrap_or(0))
    .collect();
  ParsedVersion { nums, suffix }
}

/// Bandingkan akhiran seperti `arif9` lawan `arif11`: potongan huruf dan
/// angka bergantian, angka dibandingkan sebagai angka. Urutan huruf polos
/// akan bilang arif9 lebih baru dari arif11, dan semver upstream menganggap
/// semua `-arifN` sama-sama prerelease, jadi arif12 tidak akan pernah
/// terlihat sebagai update dari arif11.
fn compare_suffix(a: &str, b: &str) -> Ordering {
  let chunks = |s: &str| -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for ch in s.chars() {
      let digit = ch.is_ascii_digit();
      match out.last_mut() {
        Some((last_digit, text)) if *last_digit == digit => text.push(ch),
        _ => out.push((digit, ch.to_string())),
      }
    }
    out
  };
  let (left, right) = (chunks(a), chunks(b));
  for i in 0..left.len().max(right.len()) {
    let (Some(l), Some(r)) = (left.get(i), right.get(i)) else {
      return left.len().cmp(&right.len());
    };
    let order = if l.0 && r.0 {
      l.1
        .parse::<u64>()
        .unwrap_or(0)
        .cmp(&r.1.parse::<u64>().unwrap_or(0))
    } else {
      l.1.cmp(&r.1)
    };
    if order != Ordering::Equal {
      return order;
    }
  }
  Ordering::Equal
}

fn compare_versions(a: &str, b: &str) -> Ordering {
  let (left, right) = (parse_version(a), parse_version(b));
  for i in 0..left.nums.len().max(right.nums.len()) {
    let order = left
      .nums
      .get(i)
      .unwrap_or(&0)
      .cmp(right.nums.get(i).unwrap_or(&0));
    if order != Ordering::Equal {
      return order;
    }
  }
  match (left.suffix.is_empty(), right.suffix.is_empty()) {
    (true, true) => Ordering::Equal,
    // Tanpa akhiran berarti rilis penuh, lebih baru dari akhiran apa pun.
    (true, false) => Ordering::Greater,
    (false, true) => Ordering::Less,
    (false, false) => compare_suffix(&left.suffix, &right.suffix),
  }
}

fn is_newer_version(current: &str, latest: &str) -> bool {
  compare_versions(latest, current) == Ordering::Greater
}

/// Rilis exe Arif paling baru menurut versi, bukan menurut urutan API.
/// Draft dan prerelease dilewati: yang belum Arif terbitkan belum jadi update.
fn pick_latest_arif_release(releases: &[GithubRelease]) -> Option<(&GithubRelease, String)> {
  releases
    .iter()
    .filter(|r| !r.draft && !r.prerelease)
    .filter_map(|r| arif_release_version(&r.tag_name).map(|v| (r, v)))
    .max_by(|a, b| compare_versions(&a.1, &b.1))
}

fn portable_asset(release: &GithubRelease) -> Option<&GithubAsset> {
  release
    .assets
    .iter()
    .find(|a| a.name.eq_ignore_ascii_case(ARIF_PORTABLE_ASSET))
}

fn sums_asset(release: &GithubRelease) -> Option<&GithubAsset> {
  release
    .assets
    .iter()
    .find(|a| a.name.eq_ignore_ascii_case(ARIF_SUMS_ASSET))
}

fn is_sha256_hex(raw: &str) -> bool {
  raw.len() == 64 && raw.chars().all(|c| c.is_ascii_hexdigit())
}

/// Baris SHA256SUMS.txt dari CI: `<hash>  <nama>  <byte> bytes`.
/// Nama harus persis sama, supaya hash installer NSIS tidak tertukar
/// dipakai untuk portable.
fn sha256_from_sums(sums: &str, filename: &str) -> Option<String> {
  for line in sums.lines() {
    let mut parts = line.split_whitespace();
    let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
      continue;
    };
    if name.trim_start_matches('*').eq_ignore_ascii_case(filename) && is_sha256_hex(hash) {
      return Some(hash.to_ascii_lowercase());
    }
  }
  None
}

fn verify_sha256(actual: &str, expected: Option<&str>) -> Result<(), String> {
  let Some(want) = expected
    .map(|s| s.trim().to_ascii_lowercase())
    .filter(|s| is_sha256_hex(s))
  else {
    return Err(
      "SHA-256 dari SHA256SUMS.txt tidak ada, jadi unduhan ini tidak bisa dibuktikan utuh. \
       File-nya dibuang, tidak dipasang."
        .to_string(),
    );
  };
  if actual.to_ascii_lowercase() != want {
    return Err(
      "SHA-256 unduhan tidak cocok dengan SHA256SUMS.txt rilisnya. File-nya dibuang, \
       exe yang jalan tidak disentuh. Coba lagi nanti."
        .to_string(),
    );
  }
  Ok(())
}

/// Hanya aset rilis repo Arif. Frontend yang salah atau dimodifikasi tidak
/// bisa menyuruh aplikasi mengunduh exe upstream atau host lain.
fn validate_download_url(raw: &str) -> Result<Url, String> {
  let parsed = Url::parse(raw.trim()).map_err(|_| "Alamat unduhan tidak valid.".to_string())?;
  let prefix = format!("/{ARIF_REPO}/releases/download/");
  if parsed.scheme() != "https"
    || parsed.host_str() != Some("github.com")
    || !parsed.path().starts_with(&prefix)
  {
    return Err(format!(
      "Unduhan ditolak: update hanya boleh datang dari rilis github.com/{ARIF_REPO}."
    ));
  }
  Ok(parsed)
}

fn sanitize_filename(raw: Option<&str>, fallback: &str) -> String {
  let base = raw
    .unwrap_or("")
    .rsplit(['/', '\\'])
    .next()
    .unwrap_or("")
    .trim();
  let cleaned: String = base
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
        c
      } else {
        '_'
      }
    })
    .collect();
  let trimmed = cleaned.trim_start_matches('.').to_string();
  if trimmed.is_empty() || trimmed == ".." {
    fallback.to_string()
  } else {
    trimmed
  }
}

/// Nama file hasil unduhan membawa versinya, jadi exe baru dan exe yang
/// jalan tidak akan pernah berebut nama yang sama.
fn versioned_filename(version: &str) -> String {
  let clean = sanitize_filename(Some(clean_version(version)), "baru");
  format!("Diehao-Arif-portable-{clean}.exe")
}

fn build_http_client(user_agent: &str, timeout_secs: u64) -> Result<reqwest::Client, String> {
  crate::platform::new_reqwest_client_builder()
    .user_agent(user_agent)
    .connect_timeout(std::time::Duration::from_secs(15))
    .timeout(std::time::Duration::from_secs(timeout_secs))
    .redirect(reqwest::redirect::Policy::limited(10))
    .build()
    .map_err(|e| format!("Gagal menyiapkan koneksi: {e}"))
}

async fn fetch_text_with_status(
  app: &AppHandle,
  url: &str,
  user_agent: &str,
  accept: Option<&str>,
) -> Result<(u16, String), String> {
  #[cfg(desktop)]
  {
    let _ = app;
    let client = build_http_client(user_agent, 25)?;
    let mut req = client.get(url);
    if let Some(acc) = accept {
      req = req.header("Accept", acc);
    }
    let resp = req
      .send()
      .await
      .map_err(|e| format!("Cek update gagal tersambung ke GitHub: {e}"))?;
    if resp.url().scheme() != "https" {
      return Err("GitHub mengalihkan cek update ke alamat bukan HTTPS, jadi dihentikan.".to_string());
    }
    let status = resp.status().as_u16();
    let body = resp
      .text()
      .await
      .map_err(|e| format!("Jawaban GitHub gagal dibaca: {e}"))?;
    Ok((status, body))
  }

  #[cfg(mobile)]
  {
    let res = crate::platform::mobile::fetch_text(app, url, user_agent, accept).await?;
    Ok((res.status, res.body))
  }
}

fn no_release_result(current_version: &str) -> UpdateCheckResult {
  UpdateCheckResult {
    current_version: current_version.to_string(),
    latest_version: current_version.to_string(),
    has_update: false,
    release_notes: format!(
      "Belum ada GitHub Release {ARIF_TAG_PREFIX}* di {ARIF_REPO}, jadi belum ada versi \
       yang bisa dibandingkan atau diunduh. Versi yang jalan ini {current_version}. \
       Artifact Actions bukan Release, dan rilis lama v0.7.1-arif9 lebih tua dari yang jalan."
    ),
    pub_date: None,
    download_url: None,
    sha256: None,
    filename: None,
    size: None,
    release_page_url: RELEASES_PAGE_URL.to_string(),
  }
}

/// Bagian murninya, dipisah supaya bisa diuji dengan JSON contoh tanpa jaringan.
/// `sums` adalah isi SHA256SUMS.txt kalau berhasil diambil.
fn build_update_result(
  current_version: &str,
  platform: &str,
  releases: &[GithubRelease],
  sums: Option<&str>,
) -> UpdateCheckResult {
  let Some((release, latest_version)) = pick_latest_arif_release(releases) else {
    return no_release_result(current_version);
  };
  let has_update = is_newer_version(current_version, &latest_version);
  let mut notes = release.body.clone().unwrap_or_default();
  if !has_update {
    notes = format!(
      "Sudah versi rilis paling baru. Yang jalan {current_version}, rilis {ARIF_TAG_PREFIX}* \
       paling baru {latest_version}."
    );
  }

  let mut download_url = None;
  let mut sha256 = None;
  let mut filename = None;
  let mut size = None;
  if has_update {
    match (platform, portable_asset(release)) {
      ("windows", Some(asset)) => {
        match sums.and_then(|text| sha256_from_sums(text, &asset.name)) {
          Some(hash) => {
            download_url = Some(asset.browser_download_url.clone());
            sha256 = Some(hash);
            filename = Some(versioned_filename(&latest_version));
            size = Some(asset.size);
          }
          None => notes = format!(
            "{notes}\n\nUnduhan tidak ditawarkan: SHA256SUMS.txt rilis ini tidak ada atau \
             tidak memuat {}. Tanpa hash, exe-nya tidak bisa dibuktikan utuh.",
            asset.name
          ),
        }
      }
      ("windows", None) => {
        notes = format!(
          "{notes}\n\nRilis ini belum memuat {ARIF_PORTABLE_ASSET}, jadi tidak ada yang diunduh dari sini."
        )
      }
      _ => {
        notes = format!(
          "{notes}\n\nRilis {ARIF_TAG_PREFIX}* isinya exe Windows saja; di platform ini tidak ada paketnya."
        )
      }
    }
  }

  UpdateCheckResult {
    current_version: current_version.to_string(),
    latest_version,
    has_update,
    release_notes: notes,
    pub_date: release.published_at.clone(),
    download_url,
    sha256,
    filename,
    size,
    release_page_url: release
      .html_url
      .clone()
      .unwrap_or_else(|| RELEASES_PAGE_URL.to_string()),
  }
}

pub async fn check_for_updates(app: &AppHandle) -> Result<UpdateCheckResult, String> {
  let current_version = app.package_info().version.to_string();
  let platform = crate::platform::current_platform_name();
  let user_agent = format!("diehao-arif/{current_version}");

  // Repo publik, jadi tanpa token. Batas anonim GitHub 60 permintaan per jam
  // per IP; cek otomatis aplikasi ini paling sering setengah jam sekali.
  let (status, body) = fetch_text_with_status(
    app,
    ARIF_RELEASES_API_URL,
    &user_agent,
    Some("application/vnd.github+json"),
  )
  .await?;
  if status == 404 {
    return Ok(no_release_result(&current_version));
  }
  if status == 403 || status == 429 {
    return Err(
      "GitHub sedang membatasi permintaan anonim dari jaringan ini (HTTP 403/429). \
       Coba lagi beberapa menit lagi; ini bukan tanda tidak ada update."
        .to_string(),
    );
  }
  if !(200..=299).contains(&status) {
    return Err(format!("Cek update gagal: GitHub API menjawab HTTP {status}."));
  }
  let releases: Vec<GithubRelease> =
    serde_json::from_str(&body).map_err(|e| format!("Daftar rilis GitHub gagal dibaca: {e}"))?;

  // SHA256SUMS cuma diambil kalau memang ada versi lebih baru yang bisa
  // diunduh di sini, supaya cek rutin tidak boros permintaan.
  let mut sums = None;
  if platform == "windows" {
    if let Some((release, latest)) = pick_latest_arif_release(&releases) {
      if is_newer_version(&current_version, &latest) {
        if let Some(asset) = sums_asset(release) {
          if let Ok(url) = validate_download_url(&asset.browser_download_url) {
            if let Ok((200..=299, text)) =
              fetch_text_with_status(app, url.as_str(), &user_agent, None).await
            {
              sums = Some(text);
            }
          }
        }
      }
    }
  }
  Ok(build_update_result(&current_version, platform, &releases, sums.as_deref()))
}

#[cfg(desktop)]
fn emit_progress(
  app: &AppHandle,
  stage: &str,
  downloaded: u64,
  total: Option<u64>,
  percent: Option<u8>,
  message: &str,
) {
  let _ = app.emit(
    "update-progress",
    UpdateProgressEvent {
      stage: stage.to_string(),
      downloaded,
      total,
      percent,
      message: message.to_string(),
    },
  );
}

/// Folder yang jelas dan gampang Arif temukan, bukan cache tersembunyi.
/// Kalau Downloads tidak ketemu, barulah cache aplikasi.
#[cfg(desktop)]
fn update_download_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
  use tauri::Manager;
  let root = app
    .path()
    .download_dir()
    .or_else(|_| app.path().app_cache_dir())
    .map_err(|e| format!("Folder unduhan tidak ketemu: {e}"))?;
  let dir = root.join("Diehao-Arif-update");
  std::fs::create_dir_all(&dir)
    .map_err(|e| format!("Folder {} gagal dibuat: {e}", dir.display()))?;
  Ok(dir)
}

#[cfg(desktop)]
async fn download_verified(
  app: &AppHandle,
  url: &str,
  expected_sha256: Option<&str>,
  filename: &str,
  user_agent: &str,
) -> Result<(std::path::PathBuf, u64), String> {
  use sha2::{Digest, Sha256};
  use std::io::Write;

  // Hash diperiksa sebelum satu byte pun diunduh: tanpa hash dari
  // SHA256SUMS.txt, unduhannya memang tidak akan pernah bisa diterima.
  let want = expected_sha256
    .map(|s| s.trim().to_ascii_lowercase())
    .filter(|s| is_sha256_hex(s))
    .ok_or_else(|| {
      "SHA-256 dari SHA256SUMS.txt tidak ada, jadi update ini tidak diunduh.".to_string()
    })?;

  let dir = update_download_dir(app)?;
  let dest_path = dir.join(filename);

  // Exe yang sedang jalan tidak boleh jadi tujuan, walau namanya kebetulan sama.
  if let Ok(current) = std::env::current_exe() {
    let same = std::fs::canonicalize(&dest_path)
      .ok()
      .zip(std::fs::canonicalize(&current).ok())
      .map(|(a, b)| a == b)
      .unwrap_or(dest_path == current);
    if same {
      return Err(
        "Tujuan unduhan ternyata exe yang sedang jalan, jadi dihentikan. \
         Pindahkan exe ini keluar dari Downloads/Diehao-Arif-update dulu."
          .to_string(),
      );
    }
  }

  if dest_path.is_file() {
    if let Ok(actual) = compute_file_sha256_hex(&dest_path) {
      if actual == want {
        let len = std::fs::metadata(&dest_path).map(|m| m.len()).unwrap_or(0);
        return Ok((dest_path, len));
      }
    }
  }

  let part_path = dir.join(format!("{filename}.part"));
  let _ = std::fs::remove_file(&part_path);
  emit_progress(app, "downloading", 0, None, Some(0), "Menyambung ke GitHub…");

  let client = build_http_client(user_agent, 600)?;
  let mut resp = client
    .get(url)
    .send()
    .await
    .map_err(|e| format!("Unduhan gagal tersambung: {e}"))?;
  if resp.url().scheme() != "https" {
    return Err("Unduhan dialihkan ke alamat bukan HTTPS, jadi dihentikan.".to_string());
  }
  if !resp.status().is_success() {
    return Err(format!("Unduhan gagal: GitHub menjawab HTTP {}.", resp.status().as_u16()));
  }

  let total = resp.content_length().filter(|&n| n > 0);
  let mut file = std::fs::File::create(&part_path)
    .map_err(|e| format!("File sementara gagal dibuat: {e}"))?;
  let mut hasher = Sha256::new();
  let mut downloaded: u64 = 0;
  let mut last_emit = std::time::Instant::now();
  let mut last_percent: Option<u8> = None;

  while let Some(chunk) = resp.chunk().await.map_err(|e| {
    let _ = std::fs::remove_file(&part_path);
    format!("Unduhan terputus di tengah: {e}")
  })? {
    file.write_all(&chunk).map_err(|e| {
      let _ = std::fs::remove_file(&part_path);
      format!("Gagal menulis file sementara: {e}")
    })?;
    hasher.update(&chunk);
    downloaded = downloaded.saturating_add(chunk.len() as u64);
    let pct = total.map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
    if last_emit.elapsed() >= std::time::Duration::from_millis(150)
      || (pct.is_some() && pct != last_percent)
    {
      last_emit = std::time::Instant::now();
      last_percent = pct;
      emit_progress(app, "downloading", downloaded, total, pct, "Mengunduh exe baru…");
    }
  }
  file.flush().map_err(|e| format!("Gagal menyelesaikan file: {e}"))?;
  drop(file);

  emit_progress(
    app,
    "verifying",
    downloaded,
    total.or(Some(downloaded)),
    Some(100),
    "Mencocokkan SHA-256 dengan SHA256SUMS.txt…",
  );
  let actual_hex = format!("{:x}", hasher.finalize());
  if let Err(err) = verify_sha256(&actual_hex, Some(&want)) {
    let _ = std::fs::remove_file(&part_path);
    return Err(err);
  }

  if dest_path.exists() {
    let _ = std::fs::remove_file(&dest_path);
  }
  std::fs::rename(&part_path, &dest_path).map_err(|e| {
    let _ = std::fs::remove_file(&part_path);
    format!("Exe baru gagal disimpan: {e}")
  })?;
  // Upstream membersihkan sisa isi folder update di sini. Folder ini ada di
  // Downloads Arif dan memuat exe versi lain yang mungkin masih dia butuhkan
  // buat rollback, jadi tidak ada yang dihapus.
  Ok((dest_path, downloaded))
}

#[cfg(desktop)]
fn compute_file_sha256_hex(path: &std::path::Path) -> Result<String, std::io::Error> {
  use sha2::{Digest, Sha256};
  use std::io::Read;

  let mut file = std::fs::File::open(path)?;
  let mut hasher = Sha256::new();
  let mut buf = [0u8; 16 * 1024];
  loop {
    let n = file.read(&mut buf)?;
    if n == 0 {
      break;
    }
    hasher.update(&buf[..n]);
  }
  Ok(format!("{:x}", hasher.finalize()))
}

/// Namanya peninggalan upstream dan dipertahankan supaya command serta
/// capability-nya tidak berubah. Isinya sekarang unduh saja: tidak ada
/// installer yang dijalankan, aplikasi tidak keluar, exe yang jalan dan
/// gateway 19733 tidak disentuh.
pub async fn download_and_install_update(
  app: &AppHandle,
  req: InstallUpdateRequest,
) -> Result<InstallUpdateOutcome, String> {
  let validated_url = validate_download_url(&req.download_url)?;
  let _guard = UpdateLockGuard::try_acquire()?;
  let current_version = app.package_info().version.to_string();
  if !is_newer_version(&current_version, &req.version) {
    return Err(format!(
      "Versi {} tidak lebih baru dari yang jalan ({current_version}), jadi tidak diunduh.",
      req.version
    ));
  }
  let user_agent = format!("diehao-arif/{current_version}");
  let filename = sanitize_filename(req.filename.as_deref(), &versioned_filename(&req.version));

  #[cfg(mobile)]
  {
    let _ = (filename, user_agent, validated_url);
    Err("Rilis exe-v* isinya exe Windows saja; di HP tidak ada paketnya.".to_string())
  }

  #[cfg(desktop)]
  {
    let (dest_path, downloaded) = match download_verified(
      app,
      validated_url.as_str(),
      req.sha256.as_deref(),
      &filename,
      &user_agent,
    )
    .await
    {
      Ok(pair) => pair,
      Err(err) => {
        emit_progress(app, "error", 0, None, None, &err);
        return Err(err);
      }
    };
    let message = format!(
      "Exe {} sudah diunduh dan SHA-256-nya cocok dengan SHA256SUMS.txt: {}\n\
       Exe yang jalan tidak diganti dan gateway tetap hidup. Uji exe baru ini \
       berdampingan dulu; arif9 dan arif11 jangan jalan bersamaan, dan \
       menukar exe tetap langkah manual sesudah Arif yakin.",
      req.version,
      dest_path.display()
    );
    emit_progress(app, "ready", downloaded, Some(downloaded), Some(100), &message);
    if let Some(parent) = dest_path.parent() {
      let _ = open::that_detached(parent);
    }
    Ok(InstallUpdateOutcome {
      status: "downloaded".to_string(),
      message,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const PORTABLE_HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
  const NSIS_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

  fn release(tag: &str, assets: serde_json::Value) -> GithubRelease {
    serde_json::from_value(serde_json::json!({
      "tag_name": tag,
      "body": "catatan rilis",
      "published_at": "2026-12-20T00:00:00Z",
      "html_url": format!("https://github.com/ariefviolensia/vio-fleet/releases/tag/{tag}"),
      "draft": false,
      "prerelease": false,
      "assets": assets,
    }))
    .unwrap()
  }

  fn exe_assets(tag: &str) -> serde_json::Value {
    serde_json::json!([
      {"name": "Diehao-Arif-portable.exe", "size": 58097152,
       "browser_download_url": format!("https://github.com/ariefviolensia/vio-fleet/releases/download/{tag}/Diehao-Arif-portable.exe")},
      {"name": "SHA256SUMS.txt", "size": 200,
       "browser_download_url": format!("https://github.com/ariefviolensia/vio-fleet/releases/download/{tag}/SHA256SUMS.txt")},
    ])
  }

  fn sums() -> String {
    format!(
      "{PORTABLE_HASH}  Diehao-Arif-portable.exe  58097152 bytes\n\
       {NSIS_HASH}  Diehao-Arif_0.9.0_x64-setup.exe  40000000 bytes\n"
    )
  }

  #[test]
  fn arif_suffix_compares_as_number_not_text() {
    assert!(is_newer_version("0.9.0-arif11", "0.9.0-arif12"));
    assert!(is_newer_version("0.9.0-arif9", "0.9.0-arif11"));
    assert!(!is_newer_version("0.9.0-arif11", "0.9.0-arif11"));
    assert!(!is_newer_version("0.9.0-arif11", "0.7.1-arif9"));
    assert!(is_newer_version("0.9.0-arif11", "0.10.0-arif1"));
  }

  #[test]
  fn new_exe_release_offers_verified_portable() {
    let releases = vec![
      release("v0.7.1-arif9", exe_assets("v0.7.1-arif9")),
      release("exe-v0.9.0-arif12", exe_assets("exe-v0.9.0-arif12")),
      release("exe-v0.9.0-arif11", exe_assets("exe-v0.9.0-arif11")),
    ];
    let res = build_update_result("0.9.0-arif11", "windows", &releases, Some(&sums()));
    assert!(res.has_update);
    assert_eq!(res.latest_version, "0.9.0-arif12");
    assert_eq!(res.sha256.as_deref(), Some(PORTABLE_HASH));
    assert_eq!(res.filename.as_deref(), Some("Diehao-Arif-portable-0.9.0-arif12.exe"));
    assert!(res.download_url.unwrap().contains("exe-v0.9.0-arif12/Diehao-Arif-portable.exe"));
  }

  #[test]
  fn upstream_and_old_tags_are_not_updates() {
    // Bentuk nyata repo ini hari ini: satu rilis arif9 lama, plus tag upstream.
    let releases = vec![
      release("v0.7.1-arif9", exe_assets("v0.7.1-arif9")),
      release("v0.9.4", exe_assets("v0.9.4")),
    ];
    let res = build_update_result("0.9.0-arif11", "windows", &releases, Some(&sums()));
    assert!(!res.has_update);
    assert!(res.download_url.is_none());
    assert!(res.release_notes.contains("Belum ada GitHub Release"), "{}", res.release_notes);
  }

  #[test]
  fn no_releases_at_all_says_so_instead_of_up_to_date() {
    let res = build_update_result("0.9.0-arif11", "windows", &[], None);
    assert!(!res.has_update);
    assert_eq!(res.latest_version, "0.9.0-arif11");
    assert!(res.release_notes.contains("Belum ada GitHub Release exe-v*"));
    assert!(!res.release_notes.contains("Sudah versi rilis paling baru"));
  }

  #[test]
  fn draft_and_prerelease_do_not_count() {
    let mut draft = release("exe-v0.9.0-arif99", exe_assets("exe-v0.9.0-arif99"));
    draft.draft = true;
    let mut pre = release("exe-v0.9.0-arif98", exe_assets("exe-v0.9.0-arif98"));
    pre.prerelease = true;
    let res = build_update_result("0.9.0-arif11", "windows", &[draft, pre], Some(&sums()));
    assert!(!res.has_update);
  }

  #[test]
  fn same_version_is_not_an_update() {
    let releases = vec![release("exe-v0.9.0-arif11", exe_assets("exe-v0.9.0-arif11"))];
    let res = build_update_result("0.9.0-arif11", "windows", &releases, Some(&sums()));
    assert!(!res.has_update);
    assert!(res.download_url.is_none());
    assert!(res.release_notes.contains("Sudah versi rilis paling baru"));
  }

  #[test]
  fn missing_sums_means_no_download_offer() {
    let releases = vec![release("exe-v0.9.0-arif12", exe_assets("exe-v0.9.0-arif12"))];
    let res = build_update_result("0.9.0-arif11", "windows", &releases, None);
    assert!(res.has_update);
    assert!(res.download_url.is_none());
    assert!(res.release_notes.contains("SHA256SUMS.txt"), "{}", res.release_notes);
    // Hash installer NSIS tidak boleh tertukar jadi hash portable.
    let only_nsis = format!("{NSIS_HASH}  Diehao-Arif_0.9.0_x64-setup.exe  1 bytes\n");
    let res = build_update_result("0.9.0-arif11", "windows", &releases, Some(&only_nsis));
    assert!(res.download_url.is_none());
  }

  #[test]
  fn wrong_hash_is_rejected() {
    assert!(verify_sha256(PORTABLE_HASH, Some(PORTABLE_HASH)).is_ok());
    assert!(verify_sha256(&PORTABLE_HASH.to_uppercase(), Some(PORTABLE_HASH)).is_ok());
    let err = verify_sha256(NSIS_HASH, Some(PORTABLE_HASH)).unwrap_err();
    assert!(err.contains("tidak cocok"), "{err}");
    assert!(verify_sha256(PORTABLE_HASH, None).is_err());
    assert!(verify_sha256(PORTABLE_HASH, Some("bukan-hash")).is_err());
  }

  #[test]
  fn only_arif_release_assets_can_be_downloaded() {
    assert!(validate_download_url(
      "https://github.com/ariefviolensia/vio-fleet/releases/download/exe-v0.9.0-arif12/Diehao-Arif-portable.exe"
    )
    .is_ok());
    for bad in [
      "https://github.com/ldjx7/multi-agent-account-manager/releases/download/v0.9.4/setup.exe",
      "https://github.com/ariefviolensia/vio-fleet/releases/download/../x.exe",
      "http://github.com/ariefviolensia/vio-fleet/releases/download/exe-v1/a.exe",
      "https://contoh.invalid/a.exe",
    ] {
      // URL dengan `..` dinormalkan parser lebih dulu, jadi prefix-nya
      // tidak cocok lagi dan ikut tertolak.
      assert!(validate_download_url(bad).is_err(), "{bad}");
    }
  }
}

pub async fn open_external_url(app: &AppHandle, raw_url: &str) -> Result<(), String> {
  let parsed = Url::parse(raw_url.trim()).map_err(|_| "无效的链接地址".to_string())?;
  if parsed.scheme() != "https" {
    return Err("仅支持打开 HTTPS 链接".to_string());
  }

  #[cfg(desktop)]
  {
    let _ = app;
    crate::platform::open_external_browser(parsed.as_str())
  }

  #[cfg(mobile)]
  {
    crate::platform::mobile::open_external_url(app, parsed.as_str()).await
  }
}

const COMMUNITY_QR_JSON_URL: &str =
  "https://raw.githubusercontent.com/ldjx7/multi-agent-account-manager/main/community.json";
const COMMUNITY_DISCUSSIONS_URL: &str =
  "https://github.com/ldjx7/multi-agent-account-manager/discussions";
const COMMUNITY_TELEGRAM_URL: &str = "https://t.me/+MvesIGdQFGxiODk9";
const MAX_QR_IMAGE_BYTES: usize = 2 * 1024 * 1024;
static COMMUNITY_QR_CACHE: tokio::sync::OnceCell<
  tokio::sync::Mutex<Option<(std::time::Instant, CommunityQrInfo)>>,
> = tokio::sync::OnceCell::const_new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityQrInfo {
  pub title: String,
  pub subtitle: String,
  pub qr_data_url: Option<String>,
  pub wechat_qr_data_url: Option<String>,
  pub wechat_id: String,
  pub telegram_url: String,
  pub group_tip: String,
  pub github_url: String,
  pub updated_at: Option<String>,
  pub source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCommunityConfig {
  title: Option<String>,
  subtitle: Option<String>,
  qr_url: Option<String>,
  wechat_qr_url: Option<String>,
  wechat_id: Option<String>,
  telegram_url: Option<String>,
  group_tip: Option<String>,
  github_url: Option<String>,
  updated_at: Option<String>,
}

fn fallback_community_qr() -> CommunityQrInfo {
  CommunityQrInfo {
    title: "加入「叠号」AI交流群".to_string(),
    subtitle: "问题反馈 · 许愿新 AI 平台适配 · 交流多账号玩法".to_string(),
    qr_data_url: None,
    wechat_qr_data_url: None,
    wechat_id: "1134249277".to_string(),
    telegram_url: COMMUNITY_TELEGRAM_URL.to_string(),
    group_tip: "可扫码加入 QQ 群（群号 1134249277）或微信群，也可直接加入 Telegram 群组。".to_string(),
    github_url: COMMUNITY_DISCUSSIONS_URL.to_string(),
    updated_at: None,
    source: "fallback".to_string(),
  }
}

fn detect_qr_mime(content_type: Option<&str>, bytes: &[u8]) -> Option<&'static str> {
  if let Some(ct) = content_type {
    let lower = ct.to_ascii_lowercase();
    if lower.contains("image/png") {
      return Some("image/png");
    }
    if lower.contains("image/jpeg") || lower.contains("image/jpg") {
      return Some("image/jpeg");
    }
    if lower.contains("image/webp") {
      return Some("image/webp");
    }
    if lower.contains("image/svg+xml") {
      return Some("image/svg+xml");
    }
  }
  if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
    return Some("image/png");
  }
  if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
    return Some("image/jpeg");
  }
  if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    return Some("image/webp");
  }
  None
}

async fn fetch_qr_image_data_url(
  client: &reqwest::Client,
  raw_url: Option<String>,
) -> Option<String> {
  let qr_url_raw = raw_url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
  let qr_url = Url::parse(&qr_url_raw).ok()?;
  if qr_url.scheme() != "https" {
    return None;
  }
  let img_resp = client.get(qr_url).send().await.ok()?;
  if !img_resp.status().is_success() {
    return None;
  }
  let ct = img_resp
    .headers()
    .get(reqwest::header::CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .map(|s| s.to_string());
  let bytes = img_resp.bytes().await.ok()?;
  if bytes.is_empty() || bytes.len() > MAX_QR_IMAGE_BYTES {
    return None;
  }
  let mime = detect_qr_mime(ct.as_deref(), &bytes)?;
  use base64::Engine as _;
  let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
  Some(format!("data:{mime};base64,{encoded}"))
}

async fn load_remote_community_qr() -> Result<CommunityQrInfo, String> {
  let config_url = std::env::var("MAAM_COMMUNITY_QR_URL")
    .ok()
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| COMMUNITY_QR_JSON_URL.to_string());
  let parsed = Url::parse(&config_url).map_err(|_| "无效的交流群配置地址".to_string())?;
  if parsed.scheme() != "https" {
    return Err("仅支持 HTTPS 远程配置".to_string());
  }

  let client = build_http_client(&format!("multi-agent-account-manager/{}", env!("CARGO_PKG_VERSION")), 5)?;
  let resp = client
    .get(parsed)
    .send()
    .await
    .map_err(|e| format!("拉取交流群配置失败: {e}"))?;
  if !resp.status().is_success() {
    return Err(format!("拉取交流群配置返回 {}", resp.status()));
  }
  let cfg = resp
    .json::<RemoteCommunityConfig>()
    .await
    .map_err(|e| format!("解析交流群配置失败: {e}"))?;

  let mut info = fallback_community_qr();
  if let Some(v) = cfg.title.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.title = v;
  }
  if let Some(v) = cfg.subtitle.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.subtitle = v;
  }
  if let Some(v) = cfg.wechat_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.wechat_id = v;
  }
  if let Some(v) = cfg
    .telegram_url
    .map(|s| s.trim().to_string())
    .filter(|s| Url::parse(s).is_ok_and(|u| u.scheme() == "https"))
  {
    info.telegram_url = v;
  }
  if let Some(v) = cfg.group_tip.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.group_tip = v;
  }
  if let Some(v) = cfg
    .github_url
    .map(|s| s.trim().to_string())
    .filter(|s| Url::parse(s).is_ok_and(|u| u.scheme() == "https"))
  {
    info.github_url = v;
  }
  info.updated_at = cfg.updated_at.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

  info.qr_data_url = fetch_qr_image_data_url(&client, cfg.qr_url).await;
  info.wechat_qr_data_url = fetch_qr_image_data_url(&client, cfg.wechat_qr_url).await;
  info.source = "remote".to_string();
  Ok(info)
}

pub async fn fetch_community_qr(force: bool) -> Result<CommunityQrInfo, String> {
  let cache_lock = COMMUNITY_QR_CACHE
    .get_or_init(|| async { tokio::sync::Mutex::new(None) })
    .await;
  if !force {
    let guard = cache_lock.lock().await;
    if let Some((fetched_at, ref cached)) = *guard {
      if fetched_at.elapsed() < std::time::Duration::from_secs(600) {
        return Ok(cached.clone());
      }
    }
  }

  let info = match load_remote_community_qr().await {
    Ok(remote) => remote,
    Err(_) => fallback_community_qr(),
  };
  let mut guard = cache_lock.lock().await;
  *guard = Some((std::time::Instant::now(), info.clone()));
  Ok(info)
}
