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
  pub combo_models: Vec<String>,
  pub auto_inject: bool,
  pub last_inject_at: Option<String>,
  pub patch_status: String,
  pub router_version: Option<String>,
  pub notes: Vec<String>,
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

fn read_combo(con: &rusqlite::Connection) -> Vec<String> {
  let raw: Option<String> = con
    .query_row("SELECT models FROM combos WHERE name=?1", [COMBO_NAME], |r| {
      r.get(0)
    })
    .ok();
  raw
    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
    .unwrap_or_default()
}

pub fn status(models: &[String], auto_inject: bool, last_inject_at: Option<String>) -> RouterInjectStatus {
  let db = router_db_path();
  let detected = db.as_ref().is_some_and(|p| p.exists());
  let mut notes = Vec::new();
  let mut registered = false;
  let mut combo = Vec::new();
  if detected {
    if let Some(path) = &db {
      match open_db(path, true) {
        Ok(con) => {
          registered = find_node_id(&con).is_some();
          combo = read_combo(&con);
        }
        Err(e) => notes.push(e),
      }
    }
  } else {
    notes.push("database 9Router tidak ditemukan di mesin ini".to_string());
  }
  RouterInjectStatus {
    detected,
    db_path: db.map(|p| p.display().to_string()).unwrap_or_default(),
    provider_registered: registered,
    models: models.iter().map(|m| format!("{ROUTER_PREFIX}/{m}")).collect(),
    combo_models: combo,
    auto_inject,
    last_inject_at,
    patch_status: patch_status(),
    router_version: router_version(),
    notes,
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

/// Suntik/upsert provider diehao + combo muse-auto. Idempotent.
pub fn inject(models: &[String], gateway_port: u16, token: &str) -> Result<Vec<String>, String> {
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
    let combo = combo_models_for(models);
    if !combo.is_empty() {
      let combo_json = serde_json::to_string(&combo).map_err(|e| e.to_string())?;
      let existing_combo: Option<String> = tx
        .query_row("SELECT id FROM combos WHERE name=?1", [COMBO_NAME], |r| r.get(0))
        .ok();
      match existing_combo {
        Some(cid) => {
          tx.execute(
            "UPDATE combos SET models=?1, updatedAt=?2 WHERE id=?3",
            rusqlite::params![combo_json, ts, cid],
          )
          .map_err(|e| e.to_string())?;
          notes.push(format!("combo {COMBO_NAME} diperbarui: {}", combo.join(", ")));
        }
        None => {
          tx.execute(
            "INSERT INTO combos(id,name,kind,models,createdAt,updatedAt) VALUES(?1,?2,NULL,?3,?4,?4)",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), COMBO_NAME, combo_json, ts],
          )
          .map_err(|e| e.to_string())?;
          notes.push(format!("combo {COMBO_NAME} dibuat: {}", combo.join(", ")));
        }
      }
    } else {
      notes.push("belum ada akun Muse, combo muse-auto dilewati".to_string());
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
}
