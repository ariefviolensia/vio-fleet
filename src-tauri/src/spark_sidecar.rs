// Tahap 1 gabung muse-web ke VioFleet: model mentah ber-tool.
//
// Gateway menerbitkan `spark-auto` (dan `spark/<akun>`) yang
// mem-proxy Chat Completions ber-tools ke engine muse-web sidecar
// (127.0.0.1:18611, auth engine.key). Engine mewajibkan header
// X-Muse-Account; gateway mengambil daftar akun engine, memilih
// satu, dan failover ke akun berikutnya saat 429 (sibuk/kuota).
//
// Batas tahap 1 (jujur): pemetaan akun VioFleet <-> akun engine
// belum ada (itu tahap 2 satu login), jadi pemilihan akun memakai
// daftar engine sendiri, bukan scheduler kuota VioFleet. Engine
// dijalankan Magpie/plugin seperti sekarang; VioFleet hanya
// health-check + proxy, belum spawn/stop proses engine.
//
// Konfigurasi env:
//   VIO_SPARK_ENGINE_URL       default http://127.0.0.1:18611
//   VIO_SPARK_ENGINE_KEY       engine.key langsung (tidak dicetak)
//   VIO_SPARK_ENGINE_KEY_FILE  path file engine.key; default
//                              %APPDATA%\muse-web\engine.key (Windows)
//                              ~/.local/share/muse-web/engine.key

use serde_json::{json, Value};
use std::time::Duration;

pub const SPARK_AUTO_MODEL: &str = "spark-auto";
pub const SPARK_PREFIX: &str = "spark/";
const ENGINE_MODEL: &str = "muse-spark";

#[derive(Debug, Clone)]
pub struct SparkConfig {
  pub base_url: String,
  pub key: Option<String>,
}

impl SparkConfig {
  pub fn from_env() -> Self {
    let base_url = std::env::var("VIO_SPARK_ENGINE_URL")
      .unwrap_or_else(|_| "http://127.0.0.1:18611".to_string())
      .trim_end_matches('/')
      .to_string();
    let key = std::env::var("VIO_SPARK_ENGINE_KEY")
      .ok()
      .filter(|k| !k.trim().is_empty())
      .or_else(|| {
        let path = std::env::var("VIO_SPARK_ENGINE_KEY_FILE")
          .ok()
          .filter(|p| !p.trim().is_empty())
          .unwrap_or_else(default_key_file);
        std::fs::read_to_string(path)
          .ok()
          .map(|s| s.trim().to_string())
          .filter(|s| !s.is_empty())
      });
    Self { base_url, key }
  }

  pub fn configured(&self) -> bool {
    self.key.is_some()
  }
}

fn default_key_file() -> String {
  if let Ok(appdata) = std::env::var("APPDATA") {
    return format!("{appdata}\\muse-web\\engine.key");
  }
  let home = std::env::var("HOME").unwrap_or_default();
  format!("{home}/.local/share/muse-web/engine.key")
}

pub fn is_spark_model(model: &str) -> bool {
  model == SPARK_AUTO_MODEL || model.starts_with(SPARK_PREFIX)
}

/// Nama akun yang diminta `spark/<akun>`, None untuk spark-auto.
pub fn spark_account_selector(model: &str) -> Option<&str> {
  model
    .strip_prefix(SPARK_PREFIX)
    .map(str::trim)
    .filter(|s| !s.is_empty())
}

fn slug(raw: &str) -> String {
  raw
    .trim()
    .to_ascii_lowercase()
    .chars()
    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
    .collect::<String>()
    .trim_matches('-')
    .to_string()
}

/// Urutan akun yang dicoba: selector cocok id/label dulu, sisanya
/// menyusul untuk failover 429.
pub fn order_accounts(accounts: &[Value], selector: Option<&str>) -> Vec<String> {
  let mut ids: Vec<String> = accounts
    .iter()
    .filter_map(|a| a.get("id").and_then(|v| v.as_str()).map(str::to_string))
    .collect();
  if let Some(sel) = selector {
    let sel_slug = slug(sel);
    let pos = accounts.iter().position(|a| {
      let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("");
      let label = a.get("label").and_then(|v| v.as_str()).unwrap_or("");
      id == sel || slug(label) == sel_slug
    });
    if let Some(p) = pos {
      let chosen = ids.remove(p);
      ids.insert(0, chosen);
    }
  }
  ids
}

fn engine_error(status: u16, code: &str, message: String) -> (u16, Value) {
  (
    status,
    json!({
      "error": {
        "message": message,
        "type": "diehao_gateway_error",
        "code": code,
        "param": Value::Null,
      }
    }),
  )
}

fn client() -> Result<reqwest::Client, (u16, Value)> {
  reqwest::Client::builder()
    .timeout(Duration::from_secs(300))
    .build()
    .map_err(|e| engine_error(503, "spark_engine_unavailable", format!("spark engine client: {e}")))
}

pub async fn health(cfg: &SparkConfig) -> Value {
  let Some(key) = &cfg.key else {
    return json!({"configured": false, "ok": false, "reason": "engine.key tidak ditemukan"});
  };
  match client() {
    Ok(c) => match c
      .get(format!("{}/v1/health", cfg.base_url))
      .bearer_auth(key)
      .timeout(Duration::from_secs(5))
      .send()
      .await
    {
      Ok(r) => {
        let status = r.status().as_u16();
        let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
        json!({"configured": true, "ok": status == 200, "status": status, "engine": body})
      }
      Err(e) => json!({"configured": true, "ok": false, "reason": e.to_string()}),
    },
    Err((_, v)) => json!({"configured": true, "ok": false, "reason": v["error"]["message"]}),
  }
}

/// Proxy satu request Chat Completions ke engine. Body diteruskan
/// utuh (tools, tool_choice, messages) kecuali model diganti
/// muse-spark dan stream dimatikan (gateway yang membungkus SSE).
/// Status dan body engine diteruskan apa adanya, termasuk 429
/// sesudah semua akun dicoba.
pub async fn forward_chat(cfg_in: &SparkConfig, req: &Value) -> (u16, Value) {
  // Tahap 2: VioFleet memastikan engine hidup (adopsi yang sudah
  // jalan, spawn bundel bila mati), lalu baca ulang engine.key
  // karena engine baru membuatnya sendiri.
  ensure_engine(cfg_in).await;
  let refreshed;
  let cfg = if cfg_in.key.is_none() {
    refreshed = SparkConfig::from_env();
    &refreshed
  } else {
    cfg_in
  };
  let Some(key) = &cfg.key else {
    return engine_error(
      503,
      "spark_engine_unconfigured",
      "spark-auto belum dikonfigurasi: engine.key muse-web tidak ditemukan \
       (set VIO_SPARK_ENGINE_KEY atau VIO_SPARK_ENGINE_KEY_FILE)"
        .to_string(),
    );
  };
  let model = req.get("model").and_then(|v| v.as_str()).unwrap_or("");
  let selector = spark_account_selector(model);
  let c = match client() {
    Ok(c) => c,
    Err(e) => return e,
  };
  let accounts = match c
    .get(format!("{}/v1/accounts", cfg.base_url))
    .bearer_auth(key)
    .timeout(Duration::from_secs(10))
    .send()
    .await
  {
    Ok(r) if r.status().is_success() => {
      let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
      body
        .get("accounts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
    }
    Ok(r) => {
      let status = r.status().as_u16();
      let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
      return (status, body);
    }
    Err(e) => {
      return engine_error(
        503,
        "spark_engine_unavailable",
        format!("engine muse-web tidak menjawab di {}: {e}", cfg.base_url),
      );
    }
  };
  let map = account_map();
  let mapped = selector.and_then(|sel| mapped_handle(sel, &map));
  let order = order_by_busy(order_accounts(
    &accounts,
    mapped.as_deref().or(selector),
  ));
  if order.is_empty() {
    return engine_error(
      503,
      "spark_no_account",
      "engine muse-web belum punya akun login; login dulu lewat plugin muse-web".to_string(),
    );
  }
  if selector.is_some() && order.len() == accounts.len() {
    // Selector tidak cocok akun mana pun: tetap coba semua akun
    // (failover), tetapi catat di respons akhir bila gagal.
  }
  let mut payload = req.clone();
  if let Some(obj) = payload.as_object_mut() {
    obj.insert("model".to_string(), json!(ENGINE_MODEL));
    obj.insert("stream".to_string(), json!(false));
    obj.remove("diehao_timeout_secs");
    obj.remove("diehao_session");
    obj.remove("diehao_request_id");
    obj.remove("diehao_async");
  }
  let mut last: Option<(u16, Value)> = None;
  for account_id in &order {
    let _busy = mark_busy(account_id);
    match c
      .post(format!("{}/v1/chat/completions", cfg.base_url))
      .bearer_auth(key)
      .header("x-muse-account", account_id)
      .json(&payload)
      .send()
      .await
    {
      Ok(r) => {
        let status = r.status().as_u16();
        let retry_after = r
          .headers()
          .get(reqwest::header::RETRY_AFTER)
          .and_then(|v| v.to_str().ok())
          .map(str::to_string);
        let mut body: Value = r.json().await.unwrap_or_else(|_| json!({}));
        if status == 200 {
          if let Some(obj) = body.as_object_mut() {
            obj.insert("model".to_string(), json!(model));
          }
          return (200, body);
        }
        if let (Some(ra), Some(obj)) = (retry_after, body.as_object_mut()) {
          obj.insert("retry_after".to_string(), json!(ra));
        }
        let retryable = status == 429 || status == 503;
        last = Some((status, body));
        if !retryable {
          break;
        }
      }
      Err(e) => {
        last = Some(engine_error(
          503,
          "spark_engine_unavailable",
          format!("engine muse-web putus saat request: {e}"),
        ));
        break;
      }
    }
  }
  last.unwrap_or_else(|| engine_error(503, "spark_engine_unavailable", "engine tidak menjawab".into()))
}

// ----------------------------------------------------------------
// Tahap 2: lifecycle engine oleh VioFleet + pemetaan akun + sibuk.
//
// Engine muse-web (MIT, lihat spark-engine/LICENSE) tertanam di
// binary dan dimaterialkan saat spawn pertama. Engine yang sudah
// hidup (mis. punya Magpie) diadopsi dan tidak dibunuh; hanya
// engine yang di-spawn VioFleet yang di-stop saat VioFleet tutup.
// MUSE_WEB_PARENT_PID membuat engine ikut mati bila VioFleet
// crash/terbunuh, jadi tidak ada proses yatim.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex as StdMutex2, OnceLock};

const ENGINE_FILES: &[(&str, &str)] = &[
  ("browser.mjs", include_str!("../spark-engine/engine/browser.mjs")),
  ("cdp.mjs", include_str!("../spark-engine/engine/cdp.mjs")),
  ("login.mjs", include_str!("../spark-engine/engine/login.mjs")),
  ("macos-app.mjs", include_str!("../spark-engine/engine/macos-app.mjs")),
  ("main.mjs", include_str!("../spark-engine/engine/main.mjs")),
  ("muse.mjs", include_str!("../spark-engine/engine/muse.mjs")),
  ("net.mjs", include_str!("../spark-engine/engine/net.mjs")),
  ("parent.mjs", include_str!("../spark-engine/engine/parent.mjs")),
  ("paths.mjs", include_str!("../spark-engine/engine/paths.mjs")),
  ("prompt.mjs", include_str!("../spark-engine/engine/prompt.mjs")),
  ("server.mjs", include_str!("../spark-engine/engine/server.mjs")),
  ("store.mjs", include_str!("../spark-engine/engine/store.mjs")),
  ("tools.mjs", include_str!("../spark-engine/engine/tools.mjs")),
  ("version.mjs", include_str!("../spark-engine/engine/version.mjs")),
  ("../LICENSE", include_str!("../spark-engine/LICENSE")),
];

fn owned_child() -> &'static StdMutex2<Option<std::process::Child>> {
  static CHILD: OnceLock<StdMutex2<Option<std::process::Child>>> = OnceLock::new();
  CHILD.get_or_init(|| StdMutex2::new(None))
}

fn busy_accounts() -> &'static StdMutex2<HashSet<String>> {
  static BUSY: OnceLock<StdMutex2<HashSet<String>>> = OnceLock::new();
  BUSY.get_or_init(|| StdMutex2::new(HashSet::new()))
}

/// Tandai akun engine sibuk selama request spark berjalan;
/// dilepas otomatis saat guard dibuang.
pub struct BusyGuard(String);
impl Drop for BusyGuard {
  fn drop(&mut self) {
    if let Ok(mut set) = busy_accounts().lock() {
      set.remove(&self.0);
    }
  }
}
pub fn mark_busy(account_id: &str) -> BusyGuard {
  if let Ok(mut set) = busy_accounts().lock() {
    set.insert(account_id.to_string());
  }
  BusyGuard(account_id.to_string())
}
pub fn is_busy(account_id: &str) -> bool {
  busy_accounts()
    .lock()
    .map(|set| set.contains(account_id))
    .unwrap_or(false)
}

/// Urutan failover: akun bebas dulu (urutan selector dipertahankan),
/// akun sibuk menyusul. Mengurangi 429 account_busy antar request
/// spark; engine tetap penjaga konkurensi terakhir.
pub fn order_by_busy(ids: Vec<String>) -> Vec<String> {
  let (free, busy): (Vec<String>, Vec<String>) =
    ids.into_iter().partition(|id| !is_busy(id));
  free.into_iter().chain(busy).collect()
}

/// Pemetaan akun VioFleet -> handle engine dari spark-accounts.json
/// di samping engine.key (atau VIO_SPARK_ACCOUNT_MAP).
/// Format: {"muse:<uuid>": "<handle>", ...}. Tanpa file: kosong.
pub fn account_map() -> HashMap<String, String> {
  let path = std::env::var("VIO_SPARK_ACCOUNT_MAP")
    .ok()
    .filter(|p| !p.trim().is_empty())
    .unwrap_or_else(|| {
      let key_file = std::env::var("VIO_SPARK_ENGINE_KEY_FILE")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(default_key_file);
      let dir = PathBuf::from(&key_file)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
      dir.join("spark-accounts.json").to_string_lossy().to_string()
    });
  let Ok(text) = std::fs::read_to_string(&path) else {
    return HashMap::new();
  };
  let Ok(value) = serde_json::from_str::<Value>(&text) else {
    return HashMap::new();
  };
  value
    .as_object()
    .map(|obj| {
      obj
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect()
    })
    .unwrap_or_default()
}

/// Selector spark/<akun> yang cocok kunci pemetaan VioFleet
/// (uuid penuh atau slug alias) diterjemahkan ke handle engine.
pub fn mapped_handle(selector: &str, map: &HashMap<String, String>) -> Option<String> {
  let sel_slug = slug(selector);
  map.iter()
    .find(|(k, _)| {
      let bare = k.strip_prefix("muse:").unwrap_or(k);
      bare == selector || slug(bare) == sel_slug
    })
    .map(|(_, v)| v.clone())
}

fn engine_home() -> PathBuf {
  if let Ok(appdata) = std::env::var("APPDATA") {
    return PathBuf::from(appdata).join("diehao-spark").join("engine");
  }
  let home = std::env::var("HOME").unwrap_or_default();
  PathBuf::from(home).join(".local/share/diehao-spark/engine")
}

/// Tulis file engine tertanam ke disk (idempoten, hanya bila isi
/// berubah). Mengembalikan path main.mjs.
pub fn materialize_engine() -> std::io::Result<PathBuf> {
  let dir = engine_home();
  std::fs::create_dir_all(&dir)?;
  for (name, content) in ENGINE_FILES {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
      std::fs::create_dir_all(parent)?;
    }
    let same = std::fs::read_to_string(&path)
      .map(|old| old == *content)
      .unwrap_or(false);
    if !same {
      std::fs::write(&path, content)?;
    }
  }
  Ok(dir.join("main.mjs"))
}

/// Kandidat runtime JS: env eksplisit, cache Bun Magpie, PATH.
/// Tidak ada unduhan diam-diam.
pub fn runtime_candidates() -> Vec<PathBuf> {
  let mut out: Vec<PathBuf> = Vec::new();
  if let Ok(p) = std::env::var("VIO_SPARK_RUNTIME") {
    if !p.trim().is_empty() {
      out.push(PathBuf::from(p));
    }
  }
  if let Ok(profile) = std::env::var("USERPROFILE") {
    let bun_dir = PathBuf::from(&profile).join(".cache/magpie/bun");
    if let Ok(entries) = std::fs::read_dir(&bun_dir) {
      let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
      versions.sort();
      for v in versions.into_iter().rev() {
        out.push(v.join("magpie-bun.exe"));
      }
    }
  }
  out.push(PathBuf::from("bun"));
  out.push(PathBuf::from("node"));
  out
}

fn engine_port(base_url: &str) -> Option<u16> {
  base_url.rsplit(':').next()?.trim_end_matches('/').parse().ok()
}

async fn engine_alive(cfg: &SparkConfig) -> bool {
  let Ok(c) = client() else { return false };
  matches!(
    c.get(format!("{}/v1/health", cfg.base_url))
      .timeout(Duration::from_secs(2))
      .send()
      .await,
    Ok(r) if r.status().is_success()
  )
}

/// Pastikan engine hidup sebelum forward. Engine yang sudah jalan
/// diadopsi apa adanya. Bila mati dan runtime ketemu, VioFleet
/// spawn engine bundel dengan dataDir default muse-web (login
/// yang sudah ada tetap terpakai) dan parent-watch ke VioFleet.
/// Kegagalan spawn tidak fatal di sini: forward_chat akan
/// melaporkan 503 yang jujur.
pub async fn ensure_engine(cfg: &SparkConfig) {
  if std::env::var("VIO_SPARK_NO_SPAWN").is_ok_and(|v| v == "1") {
    return;
  }
  if engine_alive(cfg).await {
    return;
  }
  {
    let guard = owned_child().lock();
    if let Ok(mut slot) = guard {
      if let Some(child) = slot.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
          return; // sudah spawn, mungkin masih warming
        }
      }
      *slot = None;
    }
  }
  let Ok(main_js) = materialize_engine() else { return };
  for runtime in runtime_candidates() {
    let mut cmd = std::process::Command::new(&runtime);
    cmd.arg(&main_js)
      .stdin(std::process::Stdio::null())
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .env("MUSE_WEB_PARENT_PID", std::process::id().to_string())
      .env("MUSE_WEB_PREWARM", "0")
      .env("NO_PROXY", "127.0.0.1,localhost")
      .env("no_proxy", "127.0.0.1,localhost")
      .env("NODE_USE_ENV_PROXY", "1");
    if let Some(port) = engine_port(&cfg.base_url) {
      cmd.env("MUSE_WEB_ENGINE_PORT", port.to_string());
    }
    #[cfg(windows)]
    {
      use std::os::windows::process::CommandExt;
      cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.spawn() {
      Ok(child) => {
        if let Ok(mut slot) = owned_child().lock() {
          *slot = Some(child);
        }
        break;
      }
      Err(_) => continue,
    }
  }
  // Tunggu health sebentar; warming browser urusan engine.
  for _ in 0..40 {
    if engine_alive(cfg).await {
      return;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
  }
}

/// Stop engine hanya bila VioFleet yang spawn. Dipanggil sinkron
/// dari RunEvent::Exit sejajar singbox_sidecar::shutdown_all.
pub fn shutdown_all() {
  let child = owned_child().lock().ok().and_then(|mut slot| slot.take());
  let Some(mut child) = child else { return };
  // Minta stop rapi dulu lewat HTTP loopback mentah (tanpa runtime
  // async di jalur exit), lalu kill+wait sebagai backstop.
  let cfg = SparkConfig::from_env();
  if let (Some(key), Some(port)) = (&cfg.key, engine_port(&cfg.base_url)) {
    use std::io::Write;
    if let Ok(mut stream) =
      std::net::TcpStream::connect(("127.0.0.1", port))
    {
      let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
      let req = format!(
        "POST /v1/shutdown HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
      );
      let _ = stream.write_all(req.as_bytes());
    }
  }
  for _ in 0..20 {
    if matches!(child.try_wait(), Ok(Some(_))) {
      return;
    }
    std::thread::sleep(Duration::from_millis(100));
  }
  let _ = child.kill();
  let _ = child.wait();
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::{Arc, Mutex as StdMutex};
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpListener;

  #[test]
  fn spark_model_detection() {
    assert!(is_spark_model("spark-auto"));
    assert!(is_spark_model("spark/leader"));
    assert!(!is_spark_model("muse-auto"));
    assert!(!is_spark_model("muse-1"));
    assert_eq!(spark_account_selector("spark/leader"), Some("leader"));
    assert_eq!(spark_account_selector("spark-auto"), None);
  }

  #[test]
  fn order_accounts_selector_first() {
    let accounts = vec![
      json!({"id": "a1", "label": "muse.ai 2026-12-25 login"}),
      json!({"id": "a2", "label": "Leader"}),
    ];
    assert_eq!(order_accounts(&accounts, Some("leader")), vec!["a2", "a1"]);
    assert_eq!(order_accounts(&accounts, Some("a1")), vec!["a1", "a2"]);
    assert_eq!(order_accounts(&accounts, None), vec!["a1", "a2"]);
  }

  /// Mock engine: akun pertama 429, kedua membalas tool_calls.
  /// Membuktikan tools diteruskan dan failover 429 jalan.
  #[tokio::test]
  async fn forward_chat_tools_and_429_failover() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(StdMutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);
    tokio::spawn(async move {
      loop {
        let Ok((mut stream, _)) = listener.accept().await else { break };
        let seen = Arc::clone(&seen2);
        tokio::spawn(async move {
          let mut buf = vec![0u8; 65536];
          let n = stream.read(&mut buf).await.unwrap_or(0);
          let raw = String::from_utf8_lossy(&buf[..n]).to_string();
          seen.lock().unwrap().push(raw.clone());
          let (status, body) = if raw.contains("GET /v1/accounts") {
            (
              "200 OK",
              json!({"accounts": [{"id": "a1", "label": "satu"}, {"id": "a2", "label": "dua"}]}),
            )
          } else if raw.contains("x-muse-account: a1") {
            (
              "429 Too Many Requests",
              json!({"error": {"message": "account busy", "code": "account_busy"}}),
            )
          } else {
            (
              "200 OK",
              json!({
                "id": "chatcmpl-x", "object": "chat.completion", "model": "muse-spark",
                "choices": [{"index": 0, "finish_reason": "tool_calls",
                  "message": {"role": "assistant", "content": null,
                    "tool_calls": [{"id": "call_1", "type": "function",
                      "function": {"name": "cek_status", "arguments": "{\"target\":\"laptop\"}"}}]}}]
              }),
            )
          };
          let text = body.to_string();
          let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
          );
          let _ = stream.write_all(resp.as_bytes()).await;
        });
      }
    });
    let cfg = SparkConfig {
      base_url: format!("http://{addr}"),
      key: Some("test-key".to_string()),
    };
    let req = json!({
      "model": "spark-auto",
      "messages": [{"role": "user", "content": "cek laptop"}],
      "tools": [{"type": "function", "function": {"name": "cek_status",
        "parameters": {"type": "object", "properties": {"target": {"type": "string"}}}}}],
      "tool_choice": "required",
      "stream": true
    });
    let (status, body) = forward_chat(&cfg, &req).await;
    assert_eq!(status, 200, "body: {body}");
    assert_eq!(body["model"], "spark-auto");
    assert_eq!(
      body["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
      "cek_status"
    );
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|r| r.contains("cek_status")), "tools harus diteruskan");
    assert!(seen.iter().any(|r| r.contains("x-muse-account: a1")));
    assert!(seen.iter().any(|r| r.contains("x-muse-account: a2")), "failover 429 ke akun kedua");
    assert!(seen.iter().all(|r| !r.contains("test-key") || r.contains("Bearer test-key")));
  }

  #[tokio::test]
  async fn forward_chat_unconfigured_is_503() {
    std::env::set_var("VIO_SPARK_NO_SPAWN", "1");
    std::env::set_var("VIO_SPARK_ENGINE_KEY_FILE", "/nonexistent/engine.key");
    let cfg = SparkConfig { base_url: "http://127.0.0.1:1".into(), key: None };
    let (status, body) = forward_chat(&cfg, &json!({"model": "spark-auto", "messages": []})).await;
    assert_eq!(status, 503);
    assert_eq!(body["error"]["code"], "spark_engine_unconfigured");
  }
  #[test]
  fn mapped_handle_and_busy_order() {
    let mut map = HashMap::new();
    map.insert("muse:abc-123".to_string(), "muse-deadbeef".to_string());
    assert_eq!(mapped_handle("abc-123", &map).as_deref(), Some("muse-deadbeef"));
    assert_eq!(mapped_handle("lain", &map), None);
    let _g = mark_busy("sibuk-1");
    assert!(is_busy("sibuk-1"));
    assert_eq!(
      order_by_busy(vec!["sibuk-1".into(), "bebas-1".into()]),
      vec!["bebas-1", "sibuk-1"]
    );
    drop(_g);
    assert!(!is_busy("sibuk-1"));
  }

  #[test]
  fn engine_bundle_complete() {
    assert_eq!(ENGINE_FILES.len(), 15);
    assert!(ENGINE_FILES.iter().any(|(n, _)| *n == "main.mjs"));
    assert!(ENGINE_FILES
      .iter()
      .any(|(n, c)| *n == "../LICENSE" && c.contains("MIT")));
  }
}
