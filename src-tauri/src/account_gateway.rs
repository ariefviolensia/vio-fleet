// Fork Arif: gateway keluar per akun.
//
// Menerbitkan akun-akun Diehao sebagai model OpenAI-compatible lokal
// (muse-1..N, gemini-1..N, claude-1..N, m365-1..N) agar 9Router,
// Magpie, Hermes, OpenBot, dan agent lain bisa memanggilnya.
// Jalur chat memakai SessionManager::send_direct_message yang sudah
// ada (provider native: muse/hark/cue/xiaodou/dot). Akun situs
// kustom (Gemini/Claude/M365 WebView) belum punya jalur direct:
// dijawab 501 jujur, bukan pura-pura bisa.
//
// Keamanan: bind 127.0.0.1 saja, Bearer token wajib, token
// dibangkitkan lokal dan disimpan di settings store (sama seperti
// token MCP lokal). Tidak ada cookie/token akun yang diterbitkan.

use crate::browser_bridge::{constant_time_eq, generate_bridge_token};
use crate::mcp_bridge::{read_http_request, write_http_response};
use crate::providers::ProviderId;
use crate::session_manager::SessionManager;
use crate::storage::{
  default_account_gateway_port, AccountGatewayConfig, AccountGatewayStatus, AccountRecord,
  AuthState, CustomProviderRecord, GroupReplyStatus,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::AppHandle;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

pub const DEFAULT_TIMEOUT_SECS: u64 = 300;

#[derive(Debug)]
pub enum GatewayError {
  BadRequest(String),
  NotFound(String),
  NotImplemented(String),
  Upstream(String),
  Timeout(String),
}

impl GatewayError {
  pub fn status_code(&self) -> u16 {
    match self {
      GatewayError::BadRequest(_) => 400,
      GatewayError::NotFound(_) => 404,
      GatewayError::NotImplemented(_) => 501,
      GatewayError::Upstream(_) => 502,
      GatewayError::Timeout(_) => 504,
    }
  }
  pub fn message(&self) -> &str {
    match self {
      GatewayError::BadRequest(m)
      | GatewayError::NotFound(m)
      | GatewayError::NotImplemented(m)
      | GatewayError::Upstream(m)
      | GatewayError::Timeout(m) => m,
    }
  }
  pub fn to_openai_json(&self) -> Value {
    json!({
      "error": {
        "message": self.message(),
        "type": "diehao_gateway_error",
        "code": self.status_code(),
      }
    })
  }
}

#[derive(Debug, Clone)]
pub struct GatewayModel {
  pub model: String,
  pub provider_id: String,
  pub uuid: String,
  pub alias: String,
  pub auth_state: String,
  pub quota_text: Option<String>,
  pub quota_percent: Option<u8>,
  /// true bila provider punya jalur direct chat native.
  pub direct: bool,
}

impl GatewayModel {
  pub fn to_openai_json(&self) -> Value {
    json!({
      "id": self.model,
      "object": "model",
      "created": 0,
      "owned_by": "diehao-arif",
      "diehao": {
        "provider": self.provider_id,
        "alias": self.alias,
        "authState": self.auth_state,
        "quotaText": self.quota_text,
        "quotaPercent": self.quota_percent,
        "directChat": self.direct,
      }
    })
  }
}

fn slugify(raw: &str) -> String {
  let mut out = String::new();
  for ch in raw.trim().to_ascii_lowercase().chars() {
    if ch.is_ascii_alphanumeric() {
      out.push(ch);
    } else if !out.ends_with('-') && !out.is_empty() {
      out.push('-');
    }
  }
  out.trim_matches('-').to_string()
}

/// Nama model dasar per akun. Provider bawaan memakai id-nya
/// (muse/hark/cue/xiaodou/dot); situs kustom dikenali dari host
/// entry_url (gemini/claude/chatgpt/m365), selain itu slug nama.
pub fn model_slug_for_account(
  acc: &AccountRecord,
  custom_providers: &[CustomProviderRecord],
) -> String {
  let pid = acc.provider_id.as_str();
  if !acc.provider_id.is_custom() {
    return match pid {
      "dot" => "chatgpt".to_string(),
      other => other.to_string(),
    };
  }
  let spec = custom_providers.iter().find(|c| c.id == pid);
  let entry = spec.map(|c| c.entry_url.to_ascii_lowercase()).unwrap_or_default();
  let name = spec.map(|c| c.name.clone()).unwrap_or_default();
  if entry.contains("gemini.google.com") || name.eq_ignore_ascii_case("gemini") {
    "gemini".to_string()
  } else if entry.contains("claude.ai") || name.eq_ignore_ascii_case("claude") {
    "claude".to_string()
  } else if entry.contains("m365.cloud.microsoft")
    || entry.contains("copilot.microsoft.com")
    || entry.contains("microsoft365.com")
    || name.to_ascii_lowercase().contains("m365")
    || name.to_ascii_lowercase().contains("copilot")
  {
    "m365".to_string()
  } else if entry.contains("chatgpt.com") || name.eq_ignore_ascii_case("chatgpt") {
    "chatgpt".to_string()
  } else {
    let slug = slugify(&name);
    if slug.is_empty() {
      "custom".to_string()
    } else {
      slug
    }
  }
}

pub fn provider_has_direct_chat(provider_id: &ProviderId) -> bool {
  provider_id.is_muse()
    || provider_id.is_hark()
    || provider_id.is_cue()
    || provider_id.is_xiaodou()
    || provider_id.is_dot()
}

/// Daftar model dari akun, urutan akun dipertahankan per slug:
/// akun Muse pertama = muse-1, kedua = muse-2, dst.
pub fn build_gateway_models(
  accounts: &[AccountRecord],
  custom_providers: &[CustomProviderRecord],
) -> Vec<GatewayModel> {
  let mut counters: HashMap<String, usize> = HashMap::new();
  accounts
    .iter()
    .map(|acc| {
      let slug = model_slug_for_account(acc, custom_providers);
      let n = counters.entry(slug.clone()).or_insert(0);
      *n += 1;
      GatewayModel {
        model: format!("{slug}-{n}"),
        provider_id: acc.provider_id.as_str().to_string(),
        uuid: acc.uuid.clone(),
        alias: acc.alias.clone(),
        auth_state: match acc.auth_state {
          AuthState::Authenticated => "authenticated",
          AuthState::LoggedOut => "logged_out",
          AuthState::Unknown => "unknown",
        }
        .to_string(),
        quota_text: acc.quota_text.clone(),
        quota_percent: acc.quota_percent,
        direct: provider_has_direct_chat(&acc.provider_id),
      }
    })
    .collect()
}

pub async fn list_gateway_models(mgr: &SessionManager) -> Vec<GatewayModel> {
  let snap = mgr.get_snapshot().await;
  build_gateway_models(&snap.accounts, &snap.custom_providers)
}

fn account_locks() -> &'static StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
  static LOCKS: OnceLock<StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();
  LOCKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn lock_for_account(provider_id: &str, uuid: &str) -> Arc<tokio::sync::Mutex<()>> {
  let key = format!("{provider_id}/{uuid}");
  let mut map = account_locks().lock().unwrap_or_else(|e| e.into_inner());
  map
    .entry(key)
    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
    .clone()
}

/// Ratakan messages OpenAI menjadi satu prompt. Utas direct chat
/// per akun bersifat stateful di Diehao; gateway mengirim konteks
/// lengkap tiap panggilan agar agent stateless (9Router) tetap
/// konsisten. Batas jujur: riwayat ikut menumpuk di utas akun.
pub fn flatten_messages(messages: &[Value]) -> Result<String, GatewayError> {
  let mut parts: Vec<String> = Vec::new();
  for msg in messages {
    let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("user");
    let content = match msg.get("content") {
      Some(Value::String(s)) => s.clone(),
      Some(Value::Array(items)) => items
        .iter()
        .filter_map(|it| {
          it.get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n"),
      _ => String::new(),
    };
    let content = content.trim();
    if content.is_empty() {
      continue;
    }
    match role {
      "system" => parts.push(format!("[System]\n{content}")),
      "assistant" => parts.push(format!("[Assistant sebelumnya]\n{content}")),
      "tool" => parts.push(format!("[Hasil tool]\n{content}")),
      _ => parts.push(content.to_string()),
    }
  }
  if parts.is_empty() {
    return Err(GatewayError::BadRequest(
      "messages kosong atau tanpa teks".to_string(),
    ));
  }
  Ok(parts.join("\n\n"))
}

pub struct AskOutcome {
  pub model: String,
  pub content: String,
}

/// Jalur bersama gateway HTTP dan tool MCP ask_account:
/// petakan model -> akun, antre per akun, kirim direct message,
/// poll snapshot sampai balasan assistant selesai.
pub async fn ask_account(
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  model: &str,
  prompt: &str,
  timeout_secs: u64,
) -> Result<AskOutcome, GatewayError> {
  let models = list_gateway_models(mgr).await;
  let target = models
    .iter()
    .find(|m| m.model == model.trim().to_ascii_lowercase())
    .cloned()
    .ok_or_else(|| {
      GatewayError::NotFound(format!(
        "model '{model}' tidak ada; lihat GET /v1/models"
      ))
    })?;
  if !target.direct {
    return Err(GatewayError::NotImplemented(format!(
      "akun {} ({}) adalah situs kustom WebView dan belum punya jalur direct chat; \
       login/kuota/proxy tetap dikelola Diehao, chat otomatis menyusul",
      target.model, target.alias
    )));
  }
  if prompt.trim().is_empty() {
    return Err(GatewayError::BadRequest("prompt kosong".to_string()));
  }

  // Satu tugas aktif per akun; akun lain tetap paralel.
  let lock = lock_for_account(&target.provider_id, &target.uuid);
  let _guard = lock.lock().await;

  let snap = mgr
    .send_direct_message(app, &target.provider_id, &target.uuid, prompt, None)
    .await
    .map_err(GatewayError::Upstream)?;

  // Id pesan assistant yang baru dibuat = pesan assistant terakhir
  // di utas direct akun ini pada snapshot hasil kirim.
  let assistant_id = find_last_assistant_id(&snap, &target).ok_or_else(|| {
    GatewayError::Upstream("pesan terkirim tetapi balasan tidak terlacak".to_string())
  })?;

  let deadline = tokio::time::Instant::now()
    + Duration::from_secs(timeout_secs.clamp(10, 900));
  loop {
    let snap = mgr.get_snapshot().await;
    if let Some(msg) = find_message(&snap, &target, &assistant_id) {
      match msg.status {
        GroupReplyStatus::Done => {
          return Ok(AskOutcome {
            model: target.model.clone(),
            content: msg.content.clone(),
          });
        }
        GroupReplyStatus::Error | GroupReplyStatus::NeedsAuth => {
          return Err(GatewayError::Upstream(
            msg.error
              .clone()
              .unwrap_or_else(|| "akun gagal membalas".to_string()),
          ));
        }
        _ => {}
      }
    }
    if tokio::time::Instant::now() >= deadline {
      return Err(GatewayError::Timeout(format!(
        "akun {} belum selesai dalam {} detik (mungkin menunggu approval di jendela Diehao)",
        target.model,
        timeout_secs.clamp(10, 900)
      )));
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
  }
}

fn chat_record_matches(
  rec_provider: &Option<ProviderId>,
  rec_uuid: &str,
  target: &GatewayModel,
) -> bool {
  if rec_uuid != target.uuid {
    return false;
  }
  match rec_provider {
    // provider_id None pada record lama berarti Cue.
    None => target.provider_id == "cue",
    Some(pid) => pid.as_str() == target.provider_id,
  }
}

fn find_last_assistant_id(
  snap: &crate::session_manager::ManagerSnapshot,
  target: &GatewayModel,
) -> Option<String> {
  snap
    .cue_direct_chats
    .iter()
    .find(|c| chat_record_matches(&c.provider_id, &c.account_uuid, target))
    .and_then(|c| c.messages.iter().rev().find(|m| m.role == "assistant"))
    .map(|m| m.id.clone())
}

fn find_message<'a>(
  snap: &'a crate::session_manager::ManagerSnapshot,
  target: &GatewayModel,
  message_id: &str,
) -> Option<&'a crate::storage::GroupChatMessage> {
  snap
    .cue_direct_chats
    .iter()
    .find(|c| chat_record_matches(&c.provider_id, &c.account_uuid, target))
    .and_then(|c| c.messages.iter().find(|m| m.id == message_id))
}

fn now_unix_secs() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_secs())
    .unwrap_or(0)
}

pub struct AccountGatewayRuntime {
  config: StdMutex<AccountGatewayConfig>,
  running: AtomicBool,
  last_error: StdMutex<Option<String>>,
  server_stop: StdMutex<Option<oneshot::Sender<()>>>,
  server_handle: tokio::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
  lifecycle_lock: tokio::sync::Mutex<()>,
}

impl AccountGatewayRuntime {
  pub fn new(mut initial_cfg: AccountGatewayConfig) -> Arc<Self> {
    if initial_cfg.port < 1024 {
      initial_cfg.port = default_account_gateway_port();
    }
    if initial_cfg.token.trim().is_empty() {
      initial_cfg.token = generate_bridge_token();
    }
    Arc::new(Self {
      config: StdMutex::new(initial_cfg),
      running: AtomicBool::new(false),
      last_error: StdMutex::new(None),
      server_stop: StdMutex::new(None),
      server_handle: tokio::sync::Mutex::new(None),
      lifecycle_lock: tokio::sync::Mutex::new(()),
    })
  }

  pub fn status(&self) -> AccountGatewayStatus {
    let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
    let port = if cfg.port >= 1024 {
      cfg.port
    } else {
      default_account_gateway_port()
    };
    AccountGatewayStatus {
      supported: true,
      enabled: cfg.enabled,
      running: self.running.load(Ordering::SeqCst),
      port,
      token: cfg.token.clone(),
      endpoint: format!("http://127.0.0.1:{port}/v1"),
      last_error: self.last_error.lock().ok().and_then(|g| g.clone()),
    }
  }

  pub fn stop(&self) {
    if let Ok(mut stop_guard) = self.server_stop.lock() {
      if let Some(tx) = stop_guard.take() {
        let _ = tx.send(());
      }
    }
    self.running.store(false, Ordering::SeqCst);
  }

  pub async fn sync_with_config(
    self: &Arc<Self>,
    mgr: Arc<SessionManager>,
    app: AppHandle,
    mut next_cfg: AccountGatewayConfig,
  ) {
    let _guard = self.lifecycle_lock.lock().await;
    self.stop();
    if let Some(prev) = self.server_handle.lock().await.take() {
      let _ = tokio::time::timeout(Duration::from_millis(600), prev).await;
    }
    if next_cfg.port < 1024 {
      next_cfg.port = default_account_gateway_port();
    }
    if next_cfg.token.trim().is_empty() {
      next_cfg.token = generate_bridge_token();
    }
    if let Ok(mut g) = self.config.lock() {
      *g = next_cfg.clone();
    }
    if let Ok(mut err_g) = self.last_error.lock() {
      *err_g = None;
    }
    if !next_cfg.enabled {
      return;
    }
    let bind_addr = format!("127.0.0.1:{}", next_cfg.port);
    let listener = match TcpListener::bind(&bind_addr).await {
      Ok(l) => l,
      Err(err) => {
        if let Ok(mut err_g) = self.last_error.lock() {
          *err_g = Some(format!("绑定账号网关端口 {bind_addr} 失败: {err}"));
        }
        return;
      }
    };
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    if let Ok(mut sg) = self.server_stop.lock() {
      *sg = Some(stop_tx);
    }
    self.running.store(true, Ordering::SeqCst);
    let rt = Arc::clone(self);
    let expected_token = next_cfg.token.clone();
    let handle = tauri::async_runtime::spawn(async move {
      loop {
        tokio::select! {
          _ = &mut stop_rx => break,
          accepted = listener.accept() => {
            match accepted {
              Ok((stream, _)) => {
                let mgr_conn = Arc::clone(&mgr);
                let app_conn = app.clone();
                let tok = expected_token.clone();
                tauri::async_runtime::spawn(async move {
                  let _ = handle_gateway_http(stream, mgr_conn, app_conn, &tok).await;
                });
              }
              Err(err) => {
                if let Ok(mut err_g) = rt.last_error.lock() {
                  *err_g = Some(format!("账号网关接收连接失败: {err}"));
                }
                break;
              }
            }
          }
        }
      }
      rt.running.store(false, Ordering::SeqCst);
    });
    *self.server_handle.lock().await = Some(handle);
  }
}

async fn handle_gateway_http(
  mut stream: TcpStream,
  mgr: Arc<SessionManager>,
  app: AppHandle,
  expected_token: &str,
) -> Result<(), String> {
  let (req_line, headers, body) = read_http_request(&mut stream).await?;
  let auth_header = headers.get("authorization").map(String::as_str).unwrap_or("");
  let presented = auth_header
    .strip_prefix("Bearer ")
    .or_else(|| auth_header.strip_prefix("bearer "))
    .map(str::trim)
    .unwrap_or("");
  if expected_token.is_empty() || !constant_time_eq(presented, expected_token) {
    let _ = write_http_response(
      &mut stream,
      "401 Unauthorized",
      &json!({"error": {"message": "unauthorized", "type": "diehao_gateway_error", "code": 401}})
        .to_string(),
    )
    .await;
    return Ok(());
  }

  let mut parts = req_line.split_whitespace();
  let method = parts.next().unwrap_or("");
  let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");

  let (status, payload): (u16, Value) = match (method, path) {
    ("GET", "/v1/models") => {
      let models = list_gateway_models(&mgr).await;
      (
        200,
        json!({
          "object": "list",
          "data": models.iter().map(|m| m.to_openai_json()).collect::<Vec<_>>(),
        }),
      )
    }
    ("POST", "/v1/chat/completions") => {
      match handle_chat_completions(&mgr, &app, &body).await {
        Ok(v) => (200, v),
        Err(e) => (e.status_code(), e.to_openai_json()),
      }
    }
    _ => (
      404,
      json!({"error": {"message": format!("rute tidak ada: {method} {path}"), "type": "diehao_gateway_error", "code": 404}}),
    ),
  };

  let status_line = match status {
    200 => "200 OK",
    400 => "400 Bad Request",
    404 => "404 Not Found",
    501 => "501 Not Implemented",
    502 => "502 Bad Gateway",
    504 => "504 Gateway Timeout",
    _ => "500 Internal Server Error",
  };
  let _ = write_http_response(&mut stream, status_line, &payload.to_string()).await;
  Ok(())
}

async fn handle_chat_completions(
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  body: &[u8],
) -> Result<Value, GatewayError> {
  let req: Value = serde_json::from_slice(body)
    .map_err(|e| GatewayError::BadRequest(format!("JSON tidak valid: {e}")))?;
  if req.get("stream").and_then(|v| v.as_bool()).unwrap_or(false) {
    return Err(GatewayError::NotImplemented(
      "streaming belum didukung gateway akun; kirim stream=false".to_string(),
    ));
  }
  let model = req
    .get("model")
    .and_then(|v| v.as_str())
    .ok_or_else(|| GatewayError::BadRequest("field model wajib".to_string()))?;
  let messages = req
    .get("messages")
    .and_then(|v| v.as_array())
    .ok_or_else(|| GatewayError::BadRequest("field messages wajib array".to_string()))?;
  let prompt = flatten_messages(messages)?;
  let timeout = req
    .get("diehao_timeout_secs")
    .and_then(|v| v.as_u64())
    .unwrap_or(DEFAULT_TIMEOUT_SECS);
  let outcome = ask_account(mgr, app, model, &prompt, timeout).await?;
  Ok(json!({
    "id": format!("chatcmpl-diehao-{}", uuid::Uuid::new_v4().simple()),
    "object": "chat.completion",
    "created": now_unix_secs(),
    "model": outcome.model,
    "choices": [{
      "index": 0,
      "message": { "role": "assistant", "content": outcome.content },
      "finish_reason": "stop",
    }],
    "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 },
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::storage::AuthState;

  fn account(provider: &str, alias: &str) -> AccountRecord {
    AccountRecord {
      provider_id: ProviderId::parse(provider).unwrap(),
      uuid: uuid::Uuid::new_v4().to_string(),
      alias: alias.to_string(),
      created_at_ms: 0,
      auto_alias: false,
      proxy_url: None,
      proxy_via_relay: false,
      proxy_pool_id: None,
      proxy_pool_node_id: None,
      proxy_session_nonce: None,
      timezone: None,
      avatar_url: None,
      quota_text: None,
      quota_percent: None,
      quota_detail: None,
      auth_state: AuthState::Authenticated,
      auth_updated_at_ms: 0,
      cookie_expires_at_ms: None,
      cookie_session_only: false,
      lightweight_chat: false,
      cue_agents: Vec::new(),
      active_cue_agent_uid: None,
    }
  }

  fn custom(id: &str, name: &str, entry: &str) -> CustomProviderRecord {
    CustomProviderRecord {
      id: id.to_string(),
      name: name.to_string(),
      short_name: name.to_string(),
      entry_url: entry.to_string(),
      allowed_hosts: Vec::new(),
      created_at_ms: 0,
    }
  }

  #[test]
  fn models_numbered_per_slug_in_account_order() {
    let customs = vec![
      custom("custom-gemini1", "Gemini", "https://gemini.google.com/"),
      custom("custom-m365x1", "Copilot M365", "https://m365.cloud.microsoft/chat"),
      custom("custom-claude1", "Claude", "https://claude.ai/"),
    ];
    let accounts = vec![
      account("muse", "utama"),
      account("custom-gemini1", "gemini A"),
      account("muse", "kedua"),
      account("custom-m365x1", "kantor"),
      account("custom-claude1", "claude A"),
      account("custom-gemini1", "gemini B"),
    ];
    let models = build_gateway_models(&accounts, &customs);
    let ids: Vec<&str> = models.iter().map(|m| m.model.as_str()).collect();
    assert_eq!(
      ids,
      vec!["muse-1", "gemini-1", "muse-2", "m365-1", "claude-1", "gemini-2"]
    );
    assert!(models[0].direct);
    assert!(!models[1].direct);
    assert!(!models[3].direct);
  }

  #[test]
  fn flatten_messages_keeps_roles_and_text_parts() {
    let messages = vec![
      json!({"role": "system", "content": "jawab singkat"}),
      json!({"role": "user", "content": [{"type": "text", "text": "halo"}]}),
    ];
    let prompt = flatten_messages(&messages).unwrap();
    assert!(prompt.contains("[System]\njawab singkat"));
    assert!(prompt.ends_with("halo"));
    assert!(flatten_messages(&[]).is_err());
  }
}
