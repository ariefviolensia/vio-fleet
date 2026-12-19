// Tab Hub Arif (arif11): Muse Team Hub di dalam Diehao, bukan gabungan kode.
//
// Hub tetap program terpisah (Python). Modul ini cuma tiga hal:
//   1. memastikan Hub hidup (probe HTTP mentah, start detached bila mati),
//   2. menampilkan Hub sebagai child webview di jendela utama,
//   3. mode CLI `--hub-ensure` / `--hub-status` supaya jalur start yang sama
//      bisa diuji tanpa GUI.
//
// Repo ini public, jadi tidak ada alamat mesin, token, atau path pribadi di
// sini. Semuanya datang dari hub-config.json lokal (lihat `config_candidates`),
// dan tanpa config tab-nya terang-terangan bilang belum dikonfigurasi.
//
// Kenapa child webview, bukan iframe: CSP manager `frame-src 'self' data: blob:`
// menolak origin Hub, dan melonggarkan CSP manager demi iframe akan melemahkan
// halaman yang memegang seluruh IPC akun. Child webview eksternal tidak dapat
// capability apa pun (capabilities/manager.json `local: true`, webview manager
// saja), persis seperti webview akun.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const HUB_WEBVIEW_LABEL: &str = "arif-hub";
const HUB_MARKER: &str = "Muse Team Hub";
const DEFAULT_URL: &str = "http://127.0.0.1:8780";

#[derive(Debug, Clone)]
pub struct HubConfig {
  pub url: String,
  pub folder: Option<PathBuf>,
  pub script: String,
  pub pythonw: Option<String>,
  pub args: Vec<String>,
  pub config_path: Option<PathBuf>,
}

impl Default for HubConfig {
  fn default() -> Self {
    Self {
      url: DEFAULT_URL.to_string(),
      folder: None,
      script: "hub.py".to_string(),
      pythonw: None,
      args: Vec::new(),
      config_path: None,
    }
  }
}

fn config_candidates() -> Vec<PathBuf> {
  let mut out = Vec::new();
  if let Ok(explicit) = std::env::var("ARIF_HUB_CONFIG") {
    if !explicit.trim().is_empty() {
      out.push(PathBuf::from(explicit));
    }
  }
  if let Ok(exe) = std::env::current_exe() {
    if let Some(dir) = exe.parent() {
      out.push(dir.join("hub-config.json"));
    }
  }
  for key in ["USERPROFILE", "HOME"] {
    if let Ok(home) = std::env::var(key) {
      if !home.trim().is_empty() {
        out.push(Path::new(&home).join("arif-hub").join("hub-config.json"));
        break;
      }
    }
  }
  out
}

pub fn load_config() -> HubConfig {
  let mut cfg = HubConfig::default();
  for path in config_candidates() {
    let Ok(raw) = std::fs::read_to_string(&path) else { continue };
    // PowerShell 5.1 suka menulis BOM; tanpa ini serde_json menolak file sehat.
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}'))
    else {
      continue;
    };
    if let Some(url) = value.get("url").and_then(|v| v.as_str()) {
      if !url.trim().is_empty() {
        cfg.url = url.trim().trim_end_matches('/').to_string();
      }
    }
    if let Some(folder) = value.get("folder").and_then(|v| v.as_str()) {
      if !folder.trim().is_empty() {
        cfg.folder = Some(PathBuf::from(folder.trim()));
      }
    }
    if let Some(script) = value.get("script").and_then(|v| v.as_str()) {
      if !script.trim().is_empty() {
        cfg.script = script.trim().to_string();
      }
    }
    if let Some(pythonw) = value.get("pythonw").and_then(|v| v.as_str()) {
      if !pythonw.trim().is_empty() {
        cfg.pythonw = Some(pythonw.trim().to_string());
      }
    }
    if let Some(args) = value.get("args").and_then(|v| v.as_array()) {
      cfg.args = args
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();
    }
    cfg.config_path = Some(path);
    break;
  }
  cfg
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
  /// HTTP 200 dan isinya memang Muse Team Hub.
  Ready,
  /// Koneksi ditolak: tidak ada yang listen, aman untuk start.
  Down,
  /// Ada yang menjawab, tapi bukan Hub. Jangan start, jangan bunuh.
  Foreign(String),
  /// Timeout / alamat belum ada (misalnya Tailscale belum naik saat logon).
  Unreachable(String),
}

/// Probe TCP mentah, bukan reqwest: reqwest di sini membawa system-proxy, dan
/// alamat tailnet tidak boleh ikut lewat proxy mana pun.
pub fn probe(url: &str, timeout: Duration) -> Probe {
  let Ok(parsed) = url::Url::parse(url) else {
    return Probe::Foreign(format!("URL Hub di config tidak valid: {url}"));
  };
  let Some(host) = parsed.host_str() else {
    return Probe::Foreign(format!("URL Hub di config tanpa host: {url}"));
  };
  let port = parsed.port_or_known_default().unwrap_or(8780);
  let addrs: Vec<_> = match (host, port).to_socket_addrs() {
    Ok(iter) => iter.collect(),
    Err(err) => return Probe::Unreachable(format!("alamat {host}:{port} belum bisa dicari: {err}")),
  };
  if addrs.is_empty() {
    return Probe::Unreachable(format!("alamat {host}:{port} kosong"));
  }

  let mut last_err = String::new();
  let mut refused = false;
  for addr in &addrs {
    match TcpStream::connect_timeout(addr, timeout) {
      Ok(mut stream) => {
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let request = format!(
          "GET / HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nUser-Agent: diehao-arif-hub-probe\r\n\r\n"
        );
        if let Err(err) = stream.write_all(request.as_bytes()) {
          return Probe::Foreign(format!("port {port} menerima koneksi tapi gagal dibaca: {err}"));
        }
        let mut buf = Vec::with_capacity(16_384);
        let mut chunk = [0u8; 4096];
        while buf.len() < 16_384 {
          match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
          }
        }
        let text = String::from_utf8_lossy(&buf);
        let status_line = text.lines().next().unwrap_or("").trim().to_string();
        if status_line.contains(" 200") && text.contains(HUB_MARKER) {
          return Probe::Ready;
        }
        return Probe::Foreign(format!(
          "port {port} dipegang proses lain (jawaban: {}). Proses itu tidak dimatikan.",
          if status_line.is_empty() { "bukan HTTP".to_string() } else { status_line }
        ));
      }
      Err(err) => {
        if err.kind() == std::io::ErrorKind::ConnectionRefused {
          refused = true;
        }
        last_err = err.to_string();
      }
    }
  }
  if refused {
    Probe::Down
  } else {
    Probe::Unreachable(format!("{host}:{port} belum terjangkau: {last_err}"))
  }
}

fn spawn_hub(cfg: &HubConfig) -> Result<std::process::Child, String> {
  let folder = cfg.folder.as_ref().ok_or_else(|| {
    "Hub belum dikonfigurasi di PC ini. Isi hub-config.json (url, folder, args) \
     di folder exe atau di %USERPROFILE%\\arif-hub\\, lalu coba lagi."
      .to_string()
  })?;
  let script = folder.join(&cfg.script);
  if !script.is_file() {
    return Err(format!("{} tidak ada, jadi Hub tidak bisa dinyalakan.", script.display()));
  }
  let pythonw = cfg
    .pythonw
    .clone()
    .filter(|p| Path::new(p).is_file())
    .unwrap_or_else(|| if cfg!(windows) { "pythonw.exe".to_string() } else { "python3".to_string() });

  let mut cmd = std::process::Command::new(&pythonw);
  cmd.arg(&script).args(&cfg.args).current_dir(folder);
  cmd.stdin(std::process::Stdio::null());
  // Log di samping config, bukan di folder Hub: deploy Hub menimpa foldernya,
  // dan jejak gagal start justru dibutuhkan sesudah deploy.
  let log_path = cfg
    .config_path
    .as_ref()
    .and_then(|p| p.parent().map(|d| d.join("hub-proses.log")));
  match log_path.and_then(|p| {
    std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
  }) {
    Some(file) => match file.try_clone() {
      Ok(clone) => {
        cmd.stdout(file).stderr(clone);
      }
      Err(_) => {
        cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
      }
    },
    None => {
      cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    }
  }
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: Hub hidup terus sesudah
    // Diehao ditutup, dan pythonw memang tidak punya jendela CMD.
    cmd.creation_flags(0x0000_0008 | 0x0000_0200);
  }
  #[cfg(unix)]
  {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
  }
  cmd.spawn()
    .map_err(|err| format!("gagal menjalankan {pythonw}: {err}"))
}

#[derive(Debug, Clone)]
pub struct EnsureResult {
  pub state: &'static str,
  pub started: bool,
  pub detail: String,
  pub waited_ms: u128,
}

/// Satu ensure sekali jalan. Tanpa kunci ini, ensure saat aplikasi dibuka dan
/// klik tab yang berdekatan bisa sama-sama melihat port mati lalu start dua kali.
static ENSURE_LOCK: Mutex<()> = Mutex::new(());

pub fn ensure_hub(cfg: &HubConfig, budget: Duration) -> EnsureResult {
  let _guard = ENSURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
  let started_at = Instant::now();
  let done = |state, started, detail: String| EnsureResult {
    state,
    started,
    detail,
    waited_ms: started_at.elapsed().as_millis(),
  };

  match probe(&cfg.url, Duration::from_millis(900)) {
    Probe::Ready => return done("ready", false, "Hub sudah hidup.".to_string()),
    Probe::Foreign(detail) => return done("foreign", false, detail),
    Probe::Down | Probe::Unreachable(_) => {}
  }

  let mut attempts = 0u32;
  let mut last = String::new();
  while started_at.elapsed() < budget {
    attempts += 1;
    let mut child = match spawn_hub(cfg) {
      Ok(child) => child,
      Err(err) => return done("error", false, err),
    };
    // Tunggu proses ini sampai menjawab, keluar, atau anggaran habis. Hub
    // yang keluar cepat biasanya alamat bind-nya belum ada (Tailscale telat
    // naik sesudah logon), jadi itu layak dicoba lagi, bukan vonis mati.
    loop {
      std::thread::sleep(Duration::from_millis(250));
      match probe(&cfg.url, Duration::from_millis(700)) {
        Probe::Ready => {
          return done(
            "ready",
            true,
            format!("Hub dinyalakan (percobaan {attempts}, PID {}).", child.id()),
          )
        }
        Probe::Foreign(detail) => return done("foreign", false, detail),
        Probe::Down => {}
        Probe::Unreachable(detail) => last = detail,
      }
      if let Ok(Some(status)) = child.try_wait() {
        last = format!("proses Hub keluar dengan {status}");
        break;
      }
      if started_at.elapsed() >= budget {
        return done(
          "error",
          false,
          format!(
            "Hub dinyalakan (PID {}) tapi belum menjawab HTTP 200 dalam {} detik. \
             Prosesnya dibiarkan hidup; cek hub-proses.log di samping hub-config.json.",
            child.id(),
            budget.as_secs()
          ),
        );
      }
    }
    if started_at.elapsed() < budget {
      std::thread::sleep(Duration::from_millis(1200));
    }
  }
  done(
    "error",
    false,
    format!(
      "Hub belum naik sesudah {attempts} percobaan dalam {} detik: {last}. \
       Cek hub-proses.log di samping hub-config.json.",
      budget.as_secs()
    ),
  )
}

pub fn status_json(cfg: &HubConfig) -> serde_json::Value {
  let (state, detail) = match probe(&cfg.url, Duration::from_millis(900)) {
    Probe::Ready => ("ready", "Hub hidup.".to_string()),
    Probe::Down => ("down", "Hub mati, portnya kosong.".to_string()),
    Probe::Foreign(detail) => ("foreign", detail),
    Probe::Unreachable(detail) => ("unreachable", detail),
  };
  serde_json::json!({
    "state": state,
    "detail": detail,
    "url": cfg.url,
    "configured": cfg.config_path.is_some() && cfg.folder.is_some(),
    "configPath": cfg.config_path.as_ref().map(|p| p.display().to_string()),
  })
}

pub fn ensure_json(cfg: &HubConfig, budget: Duration) -> serde_json::Value {
  let result = ensure_hub(cfg, budget);
  serde_json::json!({
    "state": result.state,
    "started": result.started,
    "detail": result.detail,
    "waitedMs": result.waited_ms,
    "url": cfg.url,
    "configured": cfg.config_path.is_some() && cfg.folder.is_some(),
    "configPath": cfg.config_path.as_ref().map(|p| p.display().to_string()),
  })
}

/// Mode CLI tanpa GUI. Ini jalur start yang persis sama dengan tab-nya, jadi
/// hasilnya bukti untuk fungsi start, bukan tiruannya.
pub fn run_cli_if_requested() -> Option<i32> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let mode = args.iter().find(|a| a.as_str() == "--hub-ensure" || a.as_str() == "--hub-status")?;
  let cfg = load_config();
  let value = if mode == "--hub-ensure" {
    ensure_json(&cfg, Duration::from_secs(30))
  } else {
    status_json(&cfg)
  };
  println!("{value}");
  Some(if value.get("state").and_then(|v| v.as_str()) == Some("ready") { 0 } else { 1 })
}

/// Webview Hub sedang seharusnya tampil? Layout desktop menaikkan manager ke
/// depan setiap kali modal aktif (tab Hub memang menyembunyikan webview akun),
/// jadi sesudah layout, Hub harus dinaikkan lagi kalau memang sedang tampil.
static HUB_VISIBLE: Mutex<bool> = Mutex::new(false);

pub fn set_visible(visible: bool) {
  *HUB_VISIBLE.lock().unwrap_or_else(|e| e.into_inner()) = visible;
}

#[cfg(desktop)]
pub fn reapply_after_layout(app: &tauri::AppHandle) {
  use tauri::Manager;
  if !*HUB_VISIBLE.lock().unwrap_or_else(|e| e.into_inner()) {
    return;
  }
  if let Some(wv) = app.get_webview(HUB_WEBVIEW_LABEL) {
    let _ = wv.show();
    crate::platform::raise_desktop_webview_to_front(&wv);
    let _ = wv.set_focus();
  }
}

#[cfg(not(desktop))]
pub fn reapply_after_layout(_app: &tauri::AppHandle) {}

#[cfg(desktop)]
pub fn show(
  app: &tauri::AppHandle,
  x: f64,
  y: f64,
  width: f64,
  height: f64,
  viewport_width: f64,
  viewport_height: f64,
) -> Result<(), String> {
  use tauri::Manager;
  let cfg = load_config();
  let main_win = app
    .get_window("main")
    .ok_or_else(|| "jendela utama belum ada".to_string())?;
  let phys_size = main_win.inner_size().map_err(|e| e.to_string())?;
  let scale = main_win.scale_factor().map_err(|e| e.to_string())?;
  if phys_size.width == 0 || phys_size.height == 0 {
    return Ok(());
  }
  // Konversi yang sama dengan webview akun: rect CSS dari manager, zoom =
  // ukuran jendela logis dibagi viewport CSS, lalu ke piksel fisik.
  let win_w = phys_size.width as f64 / scale;
  let win_h = phys_size.height as f64 / scale;
  let zoom_x = if viewport_width > 100.0 { (win_w / viewport_width).clamp(0.5, 3.0) } else { 1.0 };
  let zoom_y = if viewport_height > 100.0 { (win_h / viewport_height).clamp(0.5, 3.0) } else { 1.0 };
  let px = ((x * zoom_x * scale).round().max(0.0) as u32).min(phys_size.width);
  let py = ((y * zoom_y * scale).round().max(0.0) as u32).min(phys_size.height);
  let pw = ((width * zoom_x * scale).round().max(0.0) as u32)
    .min(phys_size.width.saturating_sub(px));
  let ph = ((height * zoom_y * scale).round().max(0.0) as u32)
    .min(phys_size.height.saturating_sub(py));
  if pw <= 1 || ph <= 1 {
    return Ok(());
  }

  let webview = match app.get_webview(HUB_WEBVIEW_LABEL) {
    Some(existing) => existing,
    None => {
      let parsed = url::Url::parse(&cfg.url)
        .map_err(|_| format!("URL Hub di config tidak valid: {}", cfg.url))?;
      let origin_host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
      let origin_port = parsed.port_or_known_default();
      let same_origin = move |candidate: &url::Url| {
        candidate.as_str() == "about:blank"
          || (candidate.host_str().map(|h| h.to_ascii_lowercase()).as_deref()
            == Some(origin_host.as_str())
            && candidate.port_or_known_default() == origin_port)
      };
      let nav_check = same_origin.clone();
      let builder = tauri::webview::WebviewBuilder::new(
        HUB_WEBVIEW_LABEL,
        tauri::WebviewUrl::External(parsed),
      )
      .disable_drag_drop_handler()
      .zoom_hotkeys_enabled(true)
      .focused(true)
      .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
      .on_navigation(move |url| {
        if nav_check(url) {
          return true;
        }
        // Tautan keluar (misalnya dari isi pesan) dibuka di browser Arif,
        // bukan menimpa Hub di dalam tab.
        if matches!(url.scheme(), "http" | "https") {
          let _ = crate::platform::open_external_browser(url.as_str());
        }
        false
      })
      .on_new_window(move |url, _features| {
        if matches!(url.scheme(), "http" | "https") {
          let _ = crate::platform::open_external_browser(url.as_str());
        }
        tauri::webview::NewWindowResponse::Deny
      });
      main_win
        .add_child(
          builder,
          tauri::LogicalPosition::new(px as f64 / scale, py as f64 / scale),
          tauri::LogicalSize::new(pw as f64 / scale, ph as f64 / scale),
        )
        .map_err(|e| format!("gagal membuat webview Hub: {e}"))?
    }
  };

  webview
    .set_bounds(tauri::Rect {
      position: tauri::PhysicalPosition::new(px as i32, py as i32).into(),
      size: tauri::PhysicalSize::new(pw, ph).into(),
    })
    .map_err(|e| e.to_string())?;
  set_visible(true);
  let _ = webview.show();
  crate::platform::raise_desktop_webview_to_front(&webview);
  let _ = webview.set_focus();
  Ok(())
}

#[cfg(desktop)]
pub fn hide(app: &tauri::AppHandle) {
  use tauri::Manager;
  set_visible(false);
  if let Some(wv) = app.get_webview(HUB_WEBVIEW_LABEL) {
    let _ = wv.hide();
  }
}

#[cfg(desktop)]
pub fn reload(app: &tauri::AppHandle) -> Result<(), String> {
  use tauri::Manager;
  let cfg = load_config();
  if let Some(wv) = app.get_webview(HUB_WEBVIEW_LABEL) {
    let parsed = url::Url::parse(&cfg.url).map_err(|e| e.to_string())?;
    wv.navigate(parsed).map_err(|e| e.to_string())?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::net::TcpListener;

  fn serve_once(response: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
      if let Ok((mut stream, _)) = listener.accept() {
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        let _ = stream.write_all(response.as_bytes());
      }
    });
    format!("http://127.0.0.1:{port}")
  }

  #[test]
  fn probe_ready_only_for_hub_200() {
    let url = serve_once("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<title>Muse Team Hub</title>");
    assert_eq!(probe(&url, Duration::from_secs(2)), Probe::Ready);
  }

  #[test]
  fn probe_foreign_for_other_process_on_port() {
    let url = serve_once("HTTP/1.1 200 OK\r\n\r\naplikasi lain");
    assert!(matches!(probe(&url, Duration::from_secs(2)), Probe::Foreign(_)));
  }

  #[test]
  fn probe_down_when_nothing_listens() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    // Runner Windows GitHub membuang SYN ke port kosong, jadi jawabannya
    // timeout, bukan connection refused (run 50492444158). ensure_hub
    // memang memperlakukan Down dan Unreachable sama: coba nyalakan.
    let hasil = probe(&format!("http://127.0.0.1:{port}"), Duration::from_secs(2));
    assert!(
      matches!(hasil, Probe::Down | Probe::Unreachable(_)),
      "{hasil:?}"
    );
  }

  #[test]
  fn ensure_refuses_to_start_over_foreign_process() {
    let url = serve_once("HTTP/1.1 404 Not Found\r\n\r\nbukan hub");
    let cfg = HubConfig { url, ..Default::default() };
    let result = ensure_hub(&cfg, Duration::from_secs(2));
    assert_eq!(result.state, "foreign");
    assert!(!result.started);
  }

  #[test]
  fn ensure_without_config_says_so() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let cfg = HubConfig { url: format!("http://127.0.0.1:{port}"), ..Default::default() };
    let result = ensure_hub(&cfg, Duration::from_secs(2));
    assert_eq!(result.state, "error");
    assert!(result.detail.contains("belum dikonfigurasi"), "{}", result.detail);
  }
}
