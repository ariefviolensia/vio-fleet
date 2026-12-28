// Fork Arif tahap 2: suntik provider diehao ke 9Router + patch 9Router.
//
// Form provider 9Router menolak Base URL localhost ("URL not allowed",
// pagar SSRF), jadi provider didaftarkan langsung ke database 9Router
// (%APPDATA%\9router\db\data.sqlite) dengan pola yang sama seperti
// suntik gpa/* GPA-Multi: backup DB dulu, upsert node
// openai-compatible + koneksi apikey, model langsung muncul tanpa
// restart 9Router. Ditambah combo muse-auto dan patch cookie
// __Host-* Muse Web (dari patch-muse-host-cookie.ps1 Arif AI
// Installer DR v7) yang idempotent untuk sesudah 9Router update.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ROUTER_PREFIX: &str = "diehao";
pub const ROUTER_NODE_NAME: &str = "Diehao-Arif";
pub const COMBO_NAME: &str = "muse-auto";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterInjectStatus {
  pub detected: bool,
  pub db_path: String,
  pub provider_registered: bool,
  pub models: Vec<String>,
  /// Model diehao yang benar-benar ada di katalog 9Router
  /// (kv.customModels milik node diehao), nama polos tanpa prefix.
  /// Kosong berarti katalog belum sinkron walau combo sudah.
  pub catalog_models: Vec<String>,
  pub combo_models: Vec<String>,
  pub auto_inject: bool,
  pub last_inject_at: Option<String>,
  pub patch_status: String,
  pub router_version: Option<String>,
  pub notes: Vec<String>,
  /// Tahap 7: kesehatan akun + rencana combo berlapis + Magpie.
  pub account_health: Vec<AccountHealth>,
  pub combos: Vec<ComboPlan>,
  pub gpa_models: Vec<String>,
  pub fallback_models: Vec<String>,
  pub magpie: MagpieStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountHealth {
  pub model: String,
  pub alias: String,
  pub auth_state: String,
  pub quota_percent: Option<u8>,
  pub quota_text: Option<String>,
  pub last_direct_ok_ms: Option<u64>,
  pub last_error: Option<String>,
  pub ready: bool,
  pub score: i32,
  pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComboPlan {
  pub name: String,
  /// Rantai yang akan disuntik (urutan = urutan fallback 9Router).
  pub models: Vec<String>,
  /// Rantai yang sekarang ada di DB 9Router (kosong = belum ada).
  pub current_models: Vec<String>,
  pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagpieStatus {
  pub detected: bool,
  pub version: Option<String>,
  pub catalog_count: usize,
  pub muse_auto_in_catalog: bool,
  pub diehao_in_catalog: Vec<String>,
  pub notes: Vec<String>,
  /// Pemetaan agent -> model siap salin (JSON), tidak mengubah
  /// agent live Arif.
  pub export_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterActionResult {
  pub ok: bool,
  pub action: String,
  pub notes: Vec<String>,
  pub status: RouterInjectStatus,
}

fn now_stamp() -> String {
  let secs = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_secs())
    .unwrap_or(0);
  // ISO kasar UTC tanpa dependensi chrono: cukup untuk stempel.
  let days = secs / 86400;
  let rem = secs % 86400;
  let (y, m, d) = civil_from_days(days as i64);
  format!(
    "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
    rem / 3600,
    (rem % 3600) / 60,
    rem % 60
  )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
  let z = z + 719468;
  let era = if z >= 0 { z } else { z - 146096 } / 146097;
  let doe = (z - era * 146097) as u64;
  let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
  let y = yoe as i64 + era * 400;
  let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  let mp = (5 * doy + 2) / 153;
  let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
  let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
  (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn inject_stamp() -> String {
  now_stamp()
}

fn stamp_compact() -> String {
  now_stamp().replace(['-', ':', 'T', 'Z'], "")
}

pub fn router_db_path() -> Option<PathBuf> {
  if let Ok(appdata) = std::env::var("APPDATA") {
    let p = PathBuf::from(appdata).join("9router").join("db").join("data.sqlite");
    return Some(p);
  }
  std::env::var_os("HOME").map(|h| {
    PathBuf::from(h)
      .join(".config")
      .join("9router")
      .join("db")
      .join("data.sqlite")
  })
}

fn router_install_roots() -> Vec<PathBuf> {
  let mut roots = Vec::new();
  for var in ["LOCALAPPDATA", "APPDATA"] {
    if let Ok(base) = std::env::var(var) {
      let base = PathBuf::from(base);
      roots.push(base.join("hermes").join("npm-global").join("node_modules").join("9router"));
      roots.push(base.join("npm").join("node_modules").join("9router"));
    }
  }
  roots
}

pub fn router_version() -> Option<String> {
  for root in router_install_roots() {
    let pkg = root.join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&pkg) {
      if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        if let Some(ver) = v.get("version").and_then(|x| x.as_str()) {
          return Some(ver.to_string());
        }
      }
    }
  }
  None
}

/// Model combo muse-auto: hanya model muse-* dari daftar gateway,
/// diberi prefix provider 9Router.
pub fn combo_models_for(models: &[String]) -> Vec<String> {
  models
    .iter()
    .filter(|m| m.strip_prefix("muse-").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())))
    .map(|m| format!("{ROUTER_PREFIX}/{m}"))
    .collect()
}


// --- Tahap 7: combo sadar kuota berlapis + Magpie ---

pub fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0)
}

/// Skor kesehatan 0..100: auth (40) + sisa kuota (40) +
/// kebaruan balasan direct sukses (20) - error terakhir (25).
/// Akun tidak siap (logged_out dsb) skor 0 dan tidak masuk combo.
pub fn health_score(h: &AccountHealth, now: u64) -> i32 {
  if !h.ready {
    return 0;
  }
  let auth = match h.auth_state.as_str() {
    "authenticated" => 40,
    "unknown" => 15,
    _ => 0,
  };
  let quota = (h.quota_percent.unwrap_or(50) as i32) * 40 / 100;
  let recency = match h.last_direct_ok_ms {
    Some(t) if now.saturating_sub(t) <= 3_600_000 => 20,
    Some(t) if now.saturating_sub(t) <= 86_400_000 => 12,
    Some(_) => 6,
    None => 0,
  };
  let penalty = if h.last_error.is_some() { 25 } else { 0 };
  (auth + quota + recency - penalty).clamp(0, 100)
}

pub fn health_reason(h: &AccountHealth) -> String {
  if !h.ready {
    return format!("skipped: {} (not ready)", h.auth_state);
  }
  let quota = h
    .quota_percent
    .map(|q| format!("quota {q}% left"))
    .unwrap_or_else(|| "quota unknown".to_string());
  let mut parts = vec![h.auth_state.clone(), quota, format!("score {}", h.score)];
  if h.last_direct_ok_ms.is_some() {
    parts.push("direct reply OK before".to_string());
  }
  if h.last_error.is_some() {
    parts.push("recent error (-25)".to_string());
  }
  parts.join(", ")
}

/// Akun siap untuk satu slug (muse/gemini/m365/claude), urut skor
/// tertinggi; seri -> sisa kuota terbanyak -> nama model.
pub fn ready_sorted<'a>(health: &'a [AccountHealth], slug: &str) -> Vec<&'a AccountHealth> {
  let mut v: Vec<&AccountHealth> = health
    .iter()
    .filter(|h| {
      h.ready
        && h.model
          .strip_prefix(&format!("{slug}-"))
          .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    })
    .collect();
  v.sort_by(|a, b| {
    b.score
      .cmp(&a.score)
      .then(b.quota_percent.unwrap_or(50).cmp(&a.quota_percent.unwrap_or(50)))
      .then(a.model.cmp(&b.model))
  });
  v
}

fn diehao_models(health: &[AccountHealth], slug: &str) -> Vec<String> {
  ready_sorted(health, slug)
    .iter()
    .map(|h| format!("{ROUTER_PREFIX}/{}", h.model))
    .collect()
}

/// Model pendukung yang benar-benar terdeteksi di 9Router lokal.
/// Tidak pernah mengarang kredensial/model baru.
#[derive(Debug, Clone, Default)]
pub struct DetectedCatalog {
  pub gpa_models: Vec<String>,
  pub fallback_models: Vec<String>,
  pub cheap_models: Vec<String>,
}

const FALLBACK_CANDIDATES: &[&str] = &[
  "ds/deepseek-v4-flash",
  "ds/deepseek-v4.1-flash",
  "ds/deepseek-chat",
];
const CHEAP_CANDIDATES: &[&str] = &[
  "th/deepseek-v4.1-flash:free",
  "th/deepseek-v4-flash:free",
  "ds/deepseek-v4-flash",
];

/// Rencana combo berlapis. Combo turunan hanya dibuat bila model
/// pendukungnya terdeteksi; rantai kosong tidak disuntik.
pub fn build_combos(health: &[AccountHealth], cat: &DetectedCatalog) -> Vec<ComboPlan> {
  let muse = diehao_models(health, "muse");
  let m365 = diehao_models(health, "m365");
  let gemini = diehao_models(health, "gemini");
  let gpa = |id: &str| -> Vec<String> {
    cat.gpa_models
      .iter()
      .filter(|m| m.as_str() == id)
      .cloned()
      .collect()
  };
  let mut out: Vec<ComboPlan> = Vec::new();
  let mut push = |name: &str, mut models: Vec<String>, reason: String| {
    models.dedup();
    if !models.is_empty() {
      out.push(ComboPlan {
        name: name.to_string(),
        models,
        current_models: Vec::new(),
        reason,
      });
    }
  };
  // muse-auto: akun Muse siap (kuota/skor) -> GPA muse-web ->
  // fallback API DeepSeek yang sudah ada.
  let mut chain = muse.clone();
  chain.extend(gpa("gpa/muse-web"));
  chain.extend(cat.fallback_models.iter().cloned());
  push(
    COMBO_NAME,
    chain,
    "Ready Muse accounts first (highest health score / most quota left), then GPA muse-web if registered, then existing DeepSeek API fallback.".to_string(),
  );
  // riset: Muse + Gemini web + fallback; butuh pendukung non-Muse.
  if !gpa("gpa/gemini-web").is_empty() || !cat.fallback_models.is_empty() {
    let mut chain = muse.clone();
    chain.extend(gpa("gpa/gemini-web"));
    chain.extend(cat.fallback_models.iter().cloned());
    push(
      "riset",
      chain,
      "Research: Muse accounts, then GPA gemini-web, then DeepSeek fallback.".to_string(),
    );
  }
  // dokumen-bpk: M365 dulu.
  if !m365.is_empty() || !gpa("gpa/copilot-m365").is_empty() {
    let mut chain = m365.clone();
    chain.extend(gpa("gpa/copilot-m365"));
    chain.extend(muse.clone());
    chain.extend(cat.fallback_models.iter().cloned());
    push(
      "dokumen-bpk",
      chain,
      "BPK documents: M365 accounts / GPA copilot-m365 first, then Muse, then DeepSeek fallback.".to_string(),
    );
  }
  // gemini-video: naskah/storyboard video lewat Gemini.
  if !gemini.is_empty() || !gpa("gpa/gemini-web").is_empty() {
    let mut chain = gemini.clone();
    chain.extend(gpa("gpa/gemini-web"));
    chain.extend(muse.clone());
    push(
      "gemini-video",
      chain,
      "Video scripts/storyboards: Gemini accounts / GPA gemini-web first, then Muse. Flow render quota stays in Video Factory.".to_string(),
    );
  }
  // murah: model murah/gratis terdeteksi, hemat kuota Muse.
  if !cat.cheap_models.is_empty() {
    push(
      "murah",
      cat.cheap_models.clone(),
      "Cheap/free models already in 9Router; Muse quota is not spent here.".to_string(),
    );
  }
  out
}

/// GET http://127.0.0.1 sederhana (probe katalog lokal saja).
fn http_get_local(url: &str) -> Option<String> {
  use std::io::{Read, Write};
  let rest = url.strip_prefix("http://")?;
  let (hostport, path) = match rest.find('/') {
    Some(i) => (&rest[..i], &rest[i..]),
    None => (rest, "/"),
  };
  if !(hostport.starts_with("127.0.0.1") || hostport.starts_with("localhost")) {
    return None;
  }
  let mut stream = std::net::TcpStream::connect(hostport).ok()?;
  stream
    .set_read_timeout(Some(std::time::Duration::from_millis(1500)))
    .ok()?;
  let req = format!(
    "GET {path} HTTP/1.1\r\nhost: {hostport}\r\naccept: application/json\r\nconnection: close\r\n\r\n"
  );
  stream.write_all(req.as_bytes()).ok()?;
  let mut raw = String::new();
  stream.read_to_string(&mut raw).ok()?;
  let (head, body) = raw.split_once("\r\n\r\n")?;
  if !head.contains(" 200") {
    return None;
  }
  if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
    let mut out = String::new();
    let mut rest = body;
    loop {
      let (size_line, after) = rest.split_once("\r\n")?;
      let size = usize::from_str_radix(size_line.trim(), 16).ok()?;
      if size == 0 {
        break;
      }
      out.push_str(after.get(..size)?);
      rest = after.get(size + 2..)?;
    }
    Some(out)
  } else {
    Some(body.to_string())
  }
}

fn probe_model_ids(base_url: &str) -> Vec<String> {
  let url = format!("{}/models", base_url.trim_end_matches('/'));
  http_get_local(&url)
    .and_then(|b| serde_json::from_str::<Value>(&b).ok())
    .and_then(|v| {
      v.get("data")?.as_array().map(|arr| {
        arr.iter()
          .filter_map(|m| m.get("id")?.as_str().map(|s| s.to_string()))
          .collect()
      })
    })
    .unwrap_or_default()
}

/// Deteksi katalog pendukung dari DB 9Router (read-only di sini).
fn detect_catalog(con: &rusqlite::Connection) -> DetectedCatalog {
  let mut cat = DetectedCatalog::default();
  // Node GPA: probe /models shim-nya; gagal -> defaultModel koneksi.
  let mut gpa_base: Option<String> = None;
  if let Ok(mut stmt) =
    con.prepare("SELECT data FROM providerNodes WHERE type='openai-compatible'")
  {
    if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
      for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
          if v.get("prefix").and_then(|x| x.as_str()) == Some("gpa") {
            gpa_base = v
              .get("baseUrl")
              .and_then(|x| x.as_str())
              .map(|s| s.to_string());
          }
        }
      }
    }
  }
  if let Some(base) = &gpa_base {
    cat.gpa_models = probe_model_ids(base)
      .into_iter()
      .map(|id| format!("gpa/{id}"))
      .collect();
    if cat.gpa_models.is_empty() {
      if let Ok(mut stmt) = con.prepare(
        "SELECT data FROM providerConnections WHERE isActive=1",
      ) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
          for row in rows.flatten() {
            if let Ok(v) = serde_json::from_str::<Value>(&row) {
              let prefix = v
                .pointer("/providerSpecificData/prefix")
                .and_then(|x| x.as_str());
              if prefix == Some("gpa") {
                if let Some(dm) = v.get("defaultModel").and_then(|x| x.as_str()) {
                  cat.gpa_models.push(format!("gpa/{dm}"));
                }
              }
            }
          }
        }
      }
    }
  }
  // Fallback/murah: hanya id yang sudah dirujuk combo Arif yang
  // ada, atau koneksi DeepSeek aktif untuk ds/*.
  let mut referenced: Vec<String> = Vec::new();
  if let Ok(mut stmt) = con.prepare("SELECT models FROM combos") {
    if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
      for row in rows.flatten() {
        if let Ok(models) = serde_json::from_str::<Vec<String>>(&row) {
          referenced.extend(models);
        }
      }
    }
  }
  let deepseek_active: bool = con
    .query_row(
      "SELECT COUNT(*) FROM providerConnections WHERE provider='deepseek' AND isActive=1",
      [],
      |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false);
  cat.fallback_models = FALLBACK_CANDIDATES
    .iter()
    .filter(|id| referenced.iter().any(|m| m == *id) || deepseek_active)
    .take(2)
    .map(|s| s.to_string())
    .collect();
  cat.cheap_models = CHEAP_CANDIDATES
    .iter()
    .filter(|id| referenced.iter().any(|m| m == *id))
    .map(|s| s.to_string())
    .collect();
  cat
}

/// Status katalog Magpie lokal (127.0.0.1:3425), read-only.
pub fn magpie_status(planned: &[ComboPlan], health: &[AccountHealth]) -> MagpieStatus {
  let mut notes = Vec::new();
  let root = http_get_local("http://127.0.0.1:3425/")
    .and_then(|b| serde_json::from_str::<Value>(&b).ok());
  let ids = probe_model_ids("http://127.0.0.1:3425/v1");
  let detected = root.is_some() || !ids.is_empty();
  let version = root
    .as_ref()
    .and_then(|v| v.get("version")?.as_str().map(|s| s.to_string()));
  let muse_auto = ids.iter().any(|i| *i == "9router/muse-auto");
  let diehao_in: Vec<String> = ids
    .iter()
    .filter(|i| i.contains("diehao") || *i == "9router/muse-auto")
    .cloned()
    .collect();
  if !detected {
    notes.push("Magpie not detected at 127.0.0.1:3425.".to_string());
  } else if muse_auto {
    notes.push("9router/muse-auto is in the Magpie catalog.".to_string());
  } else {
    notes.push(
      "Magpie catalog does not list 9router/muse-auto yet; use Expose in Magpie catalog (official CLI, config backed up first)."
        .to_string(),
    );
  }
  let combo_names: Vec<String> = planned.iter().map(|c| c.name.clone()).collect();
  let muse_ready: Vec<String> = diehao_models(health, "muse");
  let export = json!({
    "note": "Suggested agent -> model mapping. Nothing is changed automatically; apply in Magpie/Hermes/OpenBot yourself. Diehao brain must NOT point at muse-auto (it would call its own accounts in a loop); keep it on 9router/Ngoding-NIM.",
    "magpieCatalogModels": combo_names.iter().map(|n| format!("9router/{n}")).collect::<Vec<_>>(),
    "diehaoModels": muse_ready,
    "agents": {
      "project-lead": "9router/muse-auto",
      "researcher": "9router/riset",
      "document-specialist": "9router/dokumen-bpk",
      "video-director": "9router/gemini-video",
      "programmer": "9router/Ngoding-NIM",
      "qa": "9router/murah"
    },
    "openAiCompatibleDirect": {
      "baseUrl": "http://127.0.0.1:20128/v1",
      "model": "muse-auto"
    }
  });
  MagpieStatus {
    detected,
    version,
    catalog_count: ids.len(),
    muse_auto_in_catalog: muse_auto,
    diehao_in_catalog: diehao_in,
    notes,
    export_json: serde_json::to_string_pretty(&export).unwrap_or_default(),
  }
}

/// Daftarkan combo + model diehao ke katalog Magpie lewat CLI
/// resminya (`magpie provider models 9router +<model>`), sesudah
/// backup config Magpie. Tidak menyentuh agent live.
pub fn expose_magpie(models: &[String]) -> Result<Vec<String>, String> {
  if models.is_empty() {
    return Err("no models to expose yet; inject into 9Router first".to_string());
  }
  let home = std::env::var("USERPROFILE")
    .or_else(|_| std::env::var("HOME"))
    .map_err(|_| "home folder not found".to_string())?;
  let cfg = PathBuf::from(home).join(".config").join("magpie");
  let mut notes = Vec::new();
  if cfg.exists() {
    let bak = cfg.join(format!("backup-diehao-{}", stamp_compact()));
    std::fs::create_dir_all(&bak)
      .map_err(|e| format!("create Magpie backup folder failed: {e}"))?;
    for f in ["providers.json", "served.json", "settings.json", "applied.json"] {
      let src = cfg.join(f);
      if src.exists() {
        std::fs::copy(&src, bak.join(f))
          .map_err(|e| format!("backup Magpie {f} failed: {e}"))?;
      }
    }
    notes.push(format!("Magpie config backup: {}", bak.display()));
  }
  let mut cmd = std::process::Command::new("magpie");
  cmd.args(["provider", "models", "9router"]);
  for m in models {
    cmd.arg(format!("+{m}"));
  }
  let out = cmd
    .output()
    .map_err(|e| format!("run magpie CLI failed (is Magpie installed?): {e}"))?;
  let stdout = String::from_utf8_lossy(&out.stdout);
  if !out.status.success() {
    return Err(format!(
      "magpie provider models failed: {}",
      stdout.lines().last().unwrap_or("unknown error")
    ));
  }
  notes.push(format!("exposed in Magpie catalog: {}", models.join(", ")));
  Ok(notes)
}

pub fn node_data(gateway_port: u16) -> Value {
  json!({
    "prefix": ROUTER_PREFIX,
    "apiType": "chat",
    "baseUrl": format!("http://127.0.0.1:{gateway_port}/v1"),
  })
}

pub fn connection_data(gateway_port: u16, token: &str, default_model: &str) -> Value {
  json!({
    "apiKey": token,
    "defaultModel": default_model,
    "providerSpecificData": {
      "prefix": ROUTER_PREFIX,
      "apiType": "chat",
      "baseUrl": format!("http://127.0.0.1:{gateway_port}/v1"),
      "nodeName": ROUTER_NODE_NAME,
      "connectionProxyEnabled": false,
      "connectionProxyUrl": "",
      "connectionNoProxy": "",
    },
    "testStatus": "active",
  })
}

fn open_db(path: &Path, readonly: bool) -> Result<rusqlite::Connection, String> {
  let flags = if readonly {
    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
  } else {
    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
  };
  let con = rusqlite::Connection::open_with_flags(path, flags)
    .map_err(|e| format!("buka database 9Router gagal: {e}"))?;
  let _ = con.busy_timeout(std::time::Duration::from_secs(10));
  Ok(con)
}

fn find_node_id(con: &rusqlite::Connection) -> Option<String> {
  let mut stmt = con
    .prepare("SELECT id, data FROM providerNodes WHERE type='openai-compatible'")
    .ok()?;
  let rows = stmt
    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    .ok()?;
  for row in rows.flatten() {
    if let Ok(v) = serde_json::from_str::<Value>(&row.1) {
      if v.get("prefix").and_then(|x| x.as_str()) == Some(ROUTER_PREFIX) {
        return Some(row.0);
      }
    }
  }
  None
}

/// Kunci kv.customModels 9Router: `<providerAlias>|<model>|llm`,
/// providerAlias untuk node openai-compatible adalah id node-nya.
/// Tanpa baris ini model tidak tampil di katalog /v1/models 9Router
/// walau provider dan combo sudah benar (bug 28 Des 2026: katalog
/// hanya muse-1/muse-2).
pub fn custom_model_key(node_id: &str, model: &str) -> String {
  format!("{node_id}|{model}|llm")
}

pub fn custom_model_value(node_id: &str, model: &str) -> String {
  json!({
    "providerAlias": node_id,
    "id": model,
    "type": "llm",
    "name": model,
  })
  .to_string()
}

/// Model katalog milik node diehao yang sekarang ada di kv.
fn read_catalog_models(con: &rusqlite::Connection, node_id: &str) -> Vec<String> {
  let prefix = format!("{node_id}|");
  let mut out = Vec::new();
  if let Ok(mut stmt) =
    con.prepare("SELECT key FROM kv WHERE scope='customModels' AND key LIKE ?1")
  {
    if let Ok(rows) = stmt.query_map([format!("{prefix}%")], |r| r.get::<_, String>(0)) {
      for key in rows.flatten() {
        if let Some(rest) = key.strip_prefix(&prefix) {
          if let Some(model) = rest.strip_suffix("|llm") {
            out.push(model.to_string());
          }
        }
      }
    }
  }
  out.sort();
  out
}

fn read_combo_named(con: &rusqlite::Connection, name: &str) -> Vec<String> {
  let raw: Option<String> = con
    .query_row("SELECT models FROM combos WHERE name=?1", [name], |r| {
      r.get(0)
    })
    .ok();
  raw
    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
    .unwrap_or_default()
}

pub fn status(
  health: &[AccountHealth],
  auto_inject: bool,
  last_inject_at: Option<String>,
) -> RouterInjectStatus {
  let db = router_db_path();
  let detected = db.as_ref().is_some_and(|p| p.exists());
  let mut notes = Vec::new();
  let mut registered = false;
  let mut catalog_models: Vec<String> = Vec::new();
  let mut catalog = DetectedCatalog::default();
  let mut current: Vec<(String, Vec<String>)> = Vec::new();
  if detected {
    if let Some(path) = &db {
      match open_db(path, true) {
        Ok(con) => {
          let node_id = find_node_id(&con);
          registered = node_id.is_some();
          if let Some(node_id) = &node_id {
            catalog_models = read_catalog_models(&con, node_id);
          }
          catalog = detect_catalog(&con);
          for name in [COMBO_NAME, "riset", "dokumen-bpk", "gemini-video", "murah"] {
            current.push((name.to_string(), read_combo_named(&con, name)));
          }
        }
        Err(e) => notes.push(e),
      }
    }
  } else {
    notes.push("9Router database not found on this machine.".to_string());
  }
  let mut combos = build_combos(health, &catalog);
  for plan in combos.iter_mut() {
    if let Some((_, cur)) = current.iter().find(|(n, _)| n == &plan.name) {
      plan.current_models = cur.clone();
    }
  }
  let combo_models = combos
    .iter()
    .find(|c| c.name == COMBO_NAME)
    .map(|c| {
      if c.current_models.is_empty() {
        c.models.clone()
      } else {
        c.current_models.clone()
      }
    })
    .unwrap_or_default();
  let models: Vec<String> = health
    .iter()
    .filter(|h| h.ready)
    .map(|h| format!("{ROUTER_PREFIX}/{}", h.model))
    .collect();
  let magpie = magpie_status(&combos, health);
  RouterInjectStatus {
    detected,
    db_path: db.map(|p| p.display().to_string()).unwrap_or_default(),
    provider_registered: registered,
    models,
    catalog_models,
    combo_models,
    auto_inject,
    last_inject_at,
    patch_status: patch_status(),
    router_version: router_version(),
    notes,
    account_health: health.to_vec(),
    combos,
    gpa_models: catalog.gpa_models,
    fallback_models: catalog.fallback_models,
    magpie,
  }
}

fn backup_db(db: &Path, tag: &str) -> Result<PathBuf, String> {
  let parent = db.parent().and_then(|p| p.parent()).unwrap_or(db);
  let dir = parent
    .join("backups")
    .join(format!("diehao-{tag}-{}", stamp_compact()));
  std::fs::create_dir_all(&dir).map_err(|e| format!("buat folder backup gagal: {e}"))?;
  let dest = dir.join("data.sqlite.before");
  std::fs::copy(db, &dest).map_err(|e| format!("backup database 9Router gagal: {e}"))?;
  for suffix in ["-wal", "-shm"] {
    let side = PathBuf::from(format!("{}{suffix}", db.display()));
    if side.exists() {
      let _ = std::fs::copy(&side, dir.join(format!("data.sqlite.before{suffix}")));
    }
  }
  Ok(dir)
}

/// Suntik/upsert provider diehao + combo berlapis tahap 7.
/// Idempotent, backup DB dulu, transaksi rollback bila gagal.
pub fn inject(
  health: &[AccountHealth],
  gateway_port: u16,
  token: &str,
  include_spark_auto: bool,
) -> Result<Vec<String>, String> {
  let models: Vec<String> = health
    .iter()
    .filter(|h| h.ready)
    .map(|h| h.model.clone())
    .collect();
  let models = &models;
  let db = router_db_path().ok_or("path database 9Router tidak diketahui")?;
  if !db.exists() {
    return Err("database 9Router tidak ditemukan; jalankan 9Router sekali dulu".to_string());
  }
  if token.trim().is_empty() {
    return Err("token gateway kosong; nyalakan gateway akun dulu".to_string());
  }
  let backup = backup_db(&db, "inject")?;
  let mut notes = vec![format!("backup DB: {}", backup.display())];
  let ts = now_stamp();
  let mut con = open_db(&db, false)?;
  let tx = con
    .transaction()
    .map_err(|e| format!("mulai transaksi 9Router gagal: {e}"))?;
  let result = (|| -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    let node_id = match find_node_id(&tx) {
      Some(id) => {
        tx.execute(
          "UPDATE providerNodes SET name=?1, data=?2, updatedAt=?3 WHERE id=?4",
          rusqlite::params![
            ROUTER_NODE_NAME,
            node_data(gateway_port).to_string(),
            ts,
            id
          ],
        )
        .map_err(|e| e.to_string())?;
        notes.push("node provider diehao diperbarui".to_string());
        id
      }
      None => {
        let id = format!("openai-compatible-chat-{}", uuid::Uuid::new_v4());
        tx.execute(
          "INSERT INTO providerNodes(id,type,name,data,createdAt,updatedAt) VALUES(?1,'openai-compatible',?2,?3,?4,?4)",
          rusqlite::params![id, ROUTER_NODE_NAME, node_data(gateway_port).to_string(), ts],
        )
        .map_err(|e| e.to_string())?;
        notes.push("node provider diehao dibuat".to_string());
        id
      }
    };
    let default_model = models.first().cloned().unwrap_or_else(|| "muse-1".to_string());
    let conn_json = connection_data(gateway_port, token, &default_model).to_string();
    let existing: Option<String> = tx
      .query_row(
        "SELECT id FROM providerConnections WHERE provider=?1",
        [&node_id],
        |r| r.get(0),
      )
      .ok();
    match existing {
      Some(cid) => {
        tx.execute(
          "UPDATE providerConnections SET isActive=1, name=?1, data=?2, updatedAt=?3 WHERE id=?4",
          rusqlite::params![ROUTER_NODE_NAME, conn_json, ts, cid],
        )
        .map_err(|e| e.to_string())?;
        notes.push("koneksi provider diehao diperbarui".to_string());
      }
      None => {
        tx.execute(
          "INSERT INTO providerConnections(id,provider,authType,name,email,priority,isActive,data,createdAt,updatedAt) VALUES(?1,?2,'apikey',?3,NULL,1,1,?4,?5,?5)",
          rusqlite::params![
            uuid::Uuid::new_v4().to_string(),
            node_id,
            ROUTER_NODE_NAME,
            conn_json,
            ts
          ],
        )
        .map_err(|e| e.to_string())?;
        notes.push("koneksi provider diehao dibuat".to_string());
      }
    }
    let catalog = detect_catalog(&tx);
    let plans = build_combos(health, &catalog);
    if plans.is_empty() {
      notes.push("no ready accounts or detected fallback yet; combos skipped".to_string());
    }
    for plan in &plans {
      let combo_json = serde_json::to_string(&plan.models).map_err(|e| e.to_string())?;
      let existing_combo: Option<String> = tx
        .query_row("SELECT id FROM combos WHERE name=?1", [&plan.name], |r| r.get(0))
        .ok();
      match existing_combo {
        Some(cid) => {
          tx.execute(
            "UPDATE combos SET models=?1, updatedAt=?2 WHERE id=?3",
            rusqlite::params![combo_json, ts, cid],
          )
          .map_err(|e| e.to_string())?;
          notes.push(format!("combo {} updated: {}", plan.name, plan.models.join(" -> ")));
        }
        None => {
          tx.execute(
            "INSERT INTO combos(id,name,kind,models,createdAt,updatedAt) VALUES(?1,?2,NULL,?3,?4,?4)",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), plan.name, combo_json, ts],
          )
          .map_err(|e| e.to_string())?;
          notes.push(format!("combo {} created: {}", plan.name, plan.models.join(" -> ")));
        }
      }
    }
    // Katalog 9Router (kv.customModels): tanpa baris ini model
    // tidak tampil di /v1/models 9Router. Sinkronkan persis ke
    // model siap + spark-auto; entri basi milik node ini dihapus,
    // node lain tidak disentuh. Model siap kosong = lewati, jangan
    // mengosongkan katalog saat semua akun sesaat logged_out.
    if models.is_empty() {
      notes.push("catalog sync skipped: no ready models".to_string());
    } else {
      let mut desired: Vec<String> = models.clone();
      if include_spark_auto && !desired.iter().any(|m| m == "spark-auto") {
        desired.push("spark-auto".to_string());
      }
      for model in &desired {
        tx.execute(
          "INSERT INTO kv(scope,key,value) VALUES('customModels',?1,?2) \
           ON CONFLICT(scope,key) DO UPDATE SET value=excluded.value",
          rusqlite::params![
            custom_model_key(&node_id, model),
            custom_model_value(&node_id, model)
          ],
        )
        .map_err(|e| e.to_string())?;
      }
      let stale: Vec<String> = read_catalog_models(&tx, &node_id)
        .into_iter()
        .filter(|m| !desired.contains(m))
        .collect();
      for model in &stale {
        tx.execute(
          "DELETE FROM kv WHERE scope='customModels' AND key=?1",
          [custom_model_key(&node_id, model)],
        )
        .map_err(|e| e.to_string())?;
      }
      notes.push(format!(
        "catalog customModels synced: {}{}",
        desired
          .iter()
          .map(|m| format!("{ROUTER_PREFIX}/{m}"))
          .collect::<Vec<_>>()
          .join(", "),
        if stale.is_empty() {
          String::new()
        } else {
          format!(" (stale removed: {})", stale.join(", "))
        }
      ));
    }
    Ok(notes)
  })();
  match result {
    Ok(mut inner) => {
      tx.commit()
        .map_err(|e| format!("commit suntik 9Router gagal, DB tidak berubah: {e}"))?;
      notes.append(&mut inner);
      notes.push(format!(
        "model: {}",
        models
          .iter()
          .map(|m| format!("{ROUTER_PREFIX}/{m}"))
          .collect::<Vec<_>>()
          .join(", ")
      ));
      Ok(notes)
    }
    Err(e) => {
      let _ = tx.rollback();
      Err(format!("suntik 9Router gagal dan di-rollback: {e}"))
    }
  }
}

// --- Patch cookie __Host-* Muse Web (port dari ps1 Arif) ---

pub const PATCH_REPLACEMENTS: &[(&str, &str, &str)] = &[
  (
    "executor-v0.5.128",
    "t(m).map(({name:a,value:b})=>({name:a,value:b,domain:\".muse.ai\"",
    "t(m).filter(({name:a})=>!a.startsWith(\"__Host-\")).map(({name:a,value:b})=>({name:a,value:b,domain:\".muse.ai\"",
  ),
  (
    "executor-v0.5.131",
    "t(m).map(({name:a,value:b})=>({name:a,value:b,domain:a.startsWith(\"__Host-\")?\"muse.ai\":\".muse.ai\"",
    "t(m).filter(({name:a})=>!a.startsWith(\"__Host-\")).map(({name:a,value:b})=>({name:a,value:b,domain:\".muse.ai\"",
  ),
  (
    "browser-pool-v0.5.128",
    "return c&&e?{name:c,value:e,domain:d.startsWith(\".\")?d:`.${d}`",
    "return c&&e&&!c.startsWith(\"__Host-\")?{name:c,value:e,domain:d.startsWith(\".\")?d:`.${d}`",
  ),
  (
    "browser-pool-v0.5.131",
    "let f=d.replace(/^\\./,\"\");return{name:c,value:e,domain:c.startsWith(\"__Host-\")?f:`.${f}`,path:\"/\",expires:-1,httpOnly:!1,secure:!0,sameSite:\"Lax\"}}).filter(Boolean)",
    "let f=d.replace(/^\\./,\"\");return c.startsWith(\"__Host-\")?null:{name:c,value:e,domain:`.${f}`,path:\"/\",expires:-1,httpOnly:!1,secure:!0,sameSite:\"Lax\"}}).filter(Boolean)",
  ),
  (
    "muse-registry-llm-web",
    "category:\"webCookie\",authType:\"cookie\",serviceKinds:[\"image\",\"video\"],videoConfig:{executorDriven:!0},authHint:\"Paste your muse.ai cookies",
    "category:\"webCookie\",authType:\"cookie\",serviceKinds:[\"llm\",\"image\",\"video\",\"webSearch\",\"webFetch\"],videoConfig:{executorDriven:!0},searchConfig:{baseUrl:\"http://127.0.0.1:20129/muse-search\",method:\"POST\",authType:\"none\",authHeader:\"none\",costPerQuery:0,searchTypes:[\"web\"],defaultMaxResults:5,maxMaxResults:10,timeoutMs:180000,cacheTTLMs:0},fetchConfig:{baseUrl:\"http://127.0.0.1:20129/muse-fetch\",method:\"POST\",authType:\"none\",authHeader:\"none\",costPerQuery:0,formats:[\"markdown\",\"text\"],maxCharacters:100000,timeoutMs:180000},authHint:\"Paste your muse.ai cookies",
  ),
  (
    "muse-search-parser",
    "perplexity:function(a,b,c){let d=new Date().toISOString(),e=a.results;",
    "\"muse-web\":function(a,b,c){let d=new Date().toISOString(),e=a.results;if(!Array.isArray(e))return{results:[],totalResults:null};let f=e.map((a,b)=>j(\"muse-web\",{title:a.title,url:a.url,snippet:a.snippet},b,d));return{results:f,totalResults:f.length}},perplexity:function(a,b,c){let d=new Date().toISOString(),e=a.results;",
  ),
  (
    "search-timeout-config",
    "let t=15e3-(Date.now()-h),u=Math.min(b.timeoutMs||1e4,Math.max(t,1e3))",
    "let t=(b.timeoutMs||15e3)-(Date.now()-h),u=Math.min(b.timeoutMs||1e4,Math.max(t,1e3))",
  ),
  (
    "muse-fetch-dispatch",
    "if(\"ollama\"===f)return await p({url:a,fmt:q,timeoutMs:s,apiKey:t,maxCharacters:c,costPerQuery:u,startedAt:v,baseUrl:g?.baseUrl});",
    "if(\"muse-web\"===f){r=await p({url:a,fmt:q,timeoutMs:s,apiKey:\"\",maxCharacters:c,costPerQuery:u,startedAt:v,baseUrl:g?.baseUrl});if(r.success)r.data.provider=\"muse-web\";return r}if(\"ollama\"===f)return await p({url:a,fmt:q,timeoutMs:s,apiKey:t,maxCharacters:c,costPerQuery:u,startedAt:v,baseUrl:g?.baseUrl});",
  ),
  (
    "muse-fetch-format-body",
    "async function p({url:a,fmt:b,timeoutMs:c,apiKey:d,maxCharacters:e,costPerQuery:j,startedAt:k,baseUrl:l}){let m=Date.now(),n=await f(l,{method:\"POST\",headers:{\"content-type\":\"application/json\",...d?{authorization:`Bearer ${d}`}:{}},body:JSON.stringify({url:a})},c);",
    "async function p({url:a,fmt:b,timeoutMs:c,apiKey:d,maxCharacters:e,costPerQuery:j,startedAt:k,baseUrl:l}){let m=Date.now(),n=await f(l,{method:\"POST\",headers:{\"content-type\":\"application/json\",...d?{authorization:`Bearer ${d}`}:{}},body:JSON.stringify({url:a,format:b})},c);",
  ),
];

pub const PATCH_MARKERS: &[&str] = &[
  "t(m).filter(({name:a})=>!a.startsWith(\"__Host-\"))",
  "c&&e&&!c.startsWith(\"__Host-\")",
  "return c.startsWith(\"__Host-\")?null:",
  "serviceKinds:[\"llm\",\"image\",\"video\",\"webSearch\",\"webFetch\"]",
  "\"muse-web\":function(a,b,c)",
  "let t=(b.timeoutMs||15e3)-(Date.now()-h)",
  "if(\"muse-web\"===f){r=await p(",
  "body:JSON.stringify({url:a,format:b})",
];

/// Terapkan penggantian patch ke teks; kembalikan (teks baru, nama patch).
pub fn apply_patch_text(text: &str) -> (String, Vec<&'static str>) {
  let mut out = text.to_string();
  let mut applied = Vec::new();
  for (name, old, new) in PATCH_REPLACEMENTS {
    if out.contains(new) {
      continue;
    }
    if out.contains(old) {
      out = out.replace(old, new);
      applied.push(*name);
    }
  }
  (out, applied)
}

fn patch_build_dirs() -> Vec<PathBuf> {
  router_install_roots()
    .iter()
    .map(|r| r.join("app").join(".next-cli-build"))
    .filter(|p| p.exists())
    .collect()
}

fn collect_js(dir: &Path, out: &mut Vec<PathBuf>) {
  if let Ok(entries) = std::fs::read_dir(dir) {
    for e in entries.flatten() {
      let p = e.path();
      if p.is_dir() {
        collect_js(&p, out);
      } else if p.extension().is_some_and(|x| x == "js") {
        out.push(p);
      }
    }
  }
}

pub fn patch_status() -> String {
  let dirs = patch_build_dirs();
  if dirs.is_empty() {
    return "tidak terdeteksi".to_string();
  }
  let mut relevant = 0;
  let mut patched = 0;
  let mut needs = 0;
  for dir in &dirs {
    let mut files = Vec::new();
    collect_js(dir, &mut files);
    for f in files {
      let Ok(text) = std::fs::read_to_string(&f) else { continue };
      let has_old = PATCH_REPLACEMENTS.iter().any(|(_, old, new)| {
        text.contains(old) && !text.contains(new)
      });
      let has_marker = PATCH_MARKERS.iter().any(|m| text.contains(m));
      if has_old || has_marker {
        relevant += 1;
        if has_old {
          needs += 1;
        } else {
          patched += 1;
        }
      }
    }
  }
  if relevant == 0 {
    "pola tidak dikenal".to_string()
  } else if needs > 0 {
    format!("perlu patch ({needs} file)")
  } else {
    format!("terpatch ({patched} file)")
  }
}

/// Patch file build 9Router, backup dulu, node --check bila ada.
pub fn patch_cookie() -> Result<Vec<String>, String> {
  let dirs = patch_build_dirs();
  if dirs.is_empty() {
    return Err("folder build 9Router tidak ditemukan; patch dilewati".to_string());
  }
  let mut notes = Vec::new();
  let mut changed = 0;
  let mut already = 0;
  for dir in &dirs {
    let mut files = Vec::new();
    collect_js(dir, &mut files);
    for f in files {
      let Ok(text) = std::fs::read_to_string(&f) else { continue };
      let (new_text, applied) = apply_patch_text(&text);
      if applied.is_empty() {
        if PATCH_MARKERS.iter().any(|m| text.contains(m)) {
          already += 1;
        }
        continue;
      }
      let backup_dir = std::env::var("APPDATA")
        .map(|a| {
          PathBuf::from(a)
            .join("9router")
            .join("backups")
            .join(format!("diehao-patch-{}", stamp_compact()))
        })
        .unwrap_or_else(|_| dir.join(".diehao-backup"));
      std::fs::create_dir_all(&backup_dir)
        .map_err(|e| format!("buat folder backup patch gagal: {e}"))?;
      let backup = backup_dir.join(format!(
        "{}.orig",
        f.file_name().unwrap_or_default().to_string_lossy()
      ));
      std::fs::copy(&f, &backup).map_err(|e| format!("backup file patch gagal: {e}"))?;
      std::fs::write(&f, &new_text).map_err(|e| format!("tulis patch gagal: {e}"))?;
      // node --check bila node tersedia; gagal = rollback file ini.
      if let Ok(out) = std::process::Command::new("node")
        .arg("--check")
        .arg(&f)
        .output()
      {
        if !out.status.success() {
          let _ = std::fs::copy(&backup, &f);
          return Err(format!(
            "node --check gagal, file dikembalikan dari backup: {}",
            backup.display()
          ));
        }
      }
      changed += 1;
      notes.push(format!("patch {} pada {}", applied.join(", "), f.display()));
    }
  }
  if changed == 0 && already == 0 {
    return Err("pola Muse Web tidak ditemukan; struktur build 9Router mungkin berubah".to_string());
  }
  if changed > 0 {
    notes.push("restart 9Router agar patch aktif".to_string());
  } else {
    notes.push("sudah terpatch, tidak ada file diubah".to_string());
  }
  Ok(notes)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn combo_only_muse_models() {
    let models = vec![
      "muse-1".to_string(),
      "gemini-1".to_string(),
      "muse-2".to_string(),
      "m365-1".to_string(),
    ];
    assert_eq!(combo_models_for(&models), vec!["diehao/muse-1", "diehao/muse-2"]);
  }

  fn health(model: &str, auth: &str, quota: Option<u8>, ok_ms: Option<u64>, err: bool, ready: bool) -> AccountHealth {
    let mut h = AccountHealth {
      model: model.to_string(),
      alias: model.to_string(),
      auth_state: auth.to_string(),
      quota_percent: quota,
      quota_text: None,
      last_direct_ok_ms: ok_ms,
      last_error: if err { Some("boom".to_string()) } else { None },
      ready,
      score: 0,
      reason: String::new(),
    };
    h.score = health_score(&h, 10_000_000);
    h.reason = health_reason(&h);
    h
  }

  #[test]
  fn combo_skips_logged_out_and_orders_by_quota() {
    // Fixture live: muse-1 lama logged_out, muse-2 aktif; muse-3
    // kuota lebih banyak dari muse-2 jadi didahulukan.
    let hs = vec![
      health("muse-1", "logged_out", Some(100), None, false, false),
      health("muse-2", "authenticated", Some(30), Some(9_900_000), false, true),
      health("muse-3", "authenticated", Some(90), Some(9_900_000), false, true),
      health("muse-4", "authenticated", Some(90), Some(9_900_000), true, true),
    ];
    let cat = DetectedCatalog {
      gpa_models: vec!["gpa/muse-web".to_string(), "gpa/copilot-m365".to_string(), "gpa/gemini-web".to_string()],
      fallback_models: vec!["ds/deepseek-v4-flash".to_string()],
      cheap_models: vec!["th/deepseek-v4.1-flash:free".to_string()],
    };
    let combos = build_combos(&hs, &cat);
    let auto = combos.iter().find(|c| c.name == "muse-auto").unwrap();
    assert_eq!(
      auto.models,
      vec![
        "diehao/muse-3",
        "diehao/muse-2",
        "diehao/muse-4",
        "gpa/muse-web",
        "ds/deepseek-v4-flash"
      ]
    );
    assert!(!auto.models.iter().any(|m| m == "diehao/muse-1"));
    // dokumen-bpk: copilot-m365 dulu walau tidak ada akun m365.
    let dok = combos.iter().find(|c| c.name == "dokumen-bpk").unwrap();
    assert_eq!(dok.models[0], "gpa/copilot-m365");
    // murah tidak membakar kuota Muse.
    let murah = combos.iter().find(|c| c.name == "murah").unwrap();
    assert_eq!(murah.models, vec!["th/deepseek-v4.1-flash:free"]);
    assert!(combos.iter().any(|c| c.name == "riset"));
    assert!(combos.iter().any(|c| c.name == "gemini-video"));
  }

  #[test]
  fn combo_without_supporting_models_is_not_invented() {
    let hs = vec![health("muse-1", "authenticated", Some(80), None, false, true)];
    let combos = build_combos(&hs, &DetectedCatalog::default());
    assert_eq!(combos.len(), 1);
    assert_eq!(combos[0].name, "muse-auto");
    assert_eq!(combos[0].models, vec!["diehao/muse-1"]);
  }

  #[test]
  fn health_score_penalizes_error_and_logged_out() {
    let ok = health("muse-1", "authenticated", Some(100), Some(9_999_000), false, true);
    let err = health("muse-2", "authenticated", Some(100), Some(9_999_000), true, true);
    let out = health("muse-3", "logged_out", Some(100), None, false, false);
    assert_eq!(ok.score, 100);
    assert_eq!(err.score, 75);
    assert_eq!(out.score, 0);
  }

  #[test]
  fn patch_is_idempotent() {
    let sample = "x t(m).map(({name:a,value:b})=>({name:a,value:b,domain:\".muse.ai\" y";
    let (once, applied) = apply_patch_text(sample);
    assert_eq!(applied, vec!["executor-v0.5.128"]);
    let (twice, applied2) = apply_patch_text(&once);
    assert!(applied2.is_empty());
    assert_eq!(once, twice);
  }

  #[test]
  fn node_and_connection_shape() {
    let n = node_data(19733);
    assert_eq!(n["prefix"], "diehao");
    assert_eq!(n["apiType"], "chat");
    assert_eq!(n["baseUrl"], "http://127.0.0.1:19733/v1");
    let c = connection_data(19733, "tok", "muse-1");
    assert_eq!(c["providerSpecificData"]["prefix"], "diehao");
    assert_eq!(c["defaultModel"], "muse-1");
  }

  #[test]
  fn custom_model_catalog_round_trip() {
    // Bentuk persis baris kv.customModels 9Router nyata.
    let node = "openai-compatible-chat-fd280b8f-21a1-46d1-b311-1b9d33e6e446";
    assert_eq!(
      custom_model_key(node, "muse-3"),
      format!("{node}|muse-3|llm")
    );
    let v: Value = serde_json::from_str(&custom_model_value(node, "spark-auto")).unwrap();
    assert_eq!(v["providerAlias"], node);
    assert_eq!(v["id"], "spark-auto");
    assert_eq!(v["type"], "llm");
    assert_eq!(v["name"], "spark-auto");

    let con = rusqlite::Connection::open_in_memory().unwrap();
    con
      .execute(
        "CREATE TABLE kv (scope TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (scope, key))",
        [],
      )
      .unwrap();
    for model in ["muse-1", "muse-6", "spark-auto"] {
      con
        .execute(
          "INSERT INTO kv(scope,key,value) VALUES('customModels',?1,?2)",
          rusqlite::params![custom_model_key(node, model), custom_model_value(node, model)],
        )
        .unwrap();
    }
    // Node lain tidak ikut terbaca.
    con
      .execute(
        "INSERT INTO kv(scope,key,value) VALUES('customModels',?1,?2)",
        rusqlite::params![
          custom_model_key("openai-compatible-chat-lain", "muse-9"),
          custom_model_value("openai-compatible-chat-lain", "muse-9")
        ],
      )
      .unwrap();
    assert_eq!(
      read_catalog_models(&con, node),
      vec!["muse-1", "muse-6", "spark-auto"]
    );
  }
}
