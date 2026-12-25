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
pub async fn forward_chat(cfg: &SparkConfig, req: &Value) -> (u16, Value) {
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
  let order = order_accounts(&accounts, selector);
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
    let cfg = SparkConfig { base_url: "http://127.0.0.1:1".into(), key: None };
    let (status, body) = forward_chat(&cfg, &json!({"model": "spark-auto", "messages": []})).await;
    assert_eq!(status, 503);
    assert_eq!(body["error"]["code"], "spark_engine_unconfigured");
  }
}
