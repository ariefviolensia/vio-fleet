// Fork Arif: gateway keluar per akun.
//
// Menerbitkan akun-akun Diehao sebagai model OpenAI-compatible lokal
// (muse-1..N, gemini-1..N, claude-1..N, m365-1..N) agar 9Router,
// Magpie, Hermes, OpenBot, dan agent lain bisa memanggilnya.
// Jalur chat memakai SessionManager::send_direct_message yang sudah
// ada (provider native: muse/hark/cue/xiaodou/dot). Tahap 5:
// akun situs kustom Gemini/M365/Claude menjawab lewat otomasi
// WebView akunnya (webview_automation + ask_webview_account);
// situs kustom lain tetap 501 jujur.
//
// Keamanan: bind 127.0.0.1 saja, Bearer token wajib, token
// dibangkitkan lokal dan disimpan di settings store (sama seperti
// token MCP lokal). Tidak ada cookie/token akun yang diterbitkan.

use crate::browser_bridge::{constant_time_eq, generate_bridge_token};
use crate::mcp_bridge::{read_http_request, write_http_response};
use crate::protocol_client::DirectUploadAttachment;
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
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::sync::oneshot;

/// Default per-account timeout. Healthy Muse replies land in
/// ~30s; 75s fails a stuck account fast enough for combo
/// fallback (9Router) to move on, instead of hanging 300s.
pub const DEFAULT_TIMEOUT_SECS: u64 = 75;
/// After a timeout the account is marked unhealthy for this long:
/// routing (ready flag + combo inject order) skips it and direct
/// requests fail fast with 503 account_cooldown.
pub const COOLDOWN_SECS: u64 = 300;

#[derive(Debug)]
pub enum GatewayError {
  BadRequest(String),
  NotFound(String),
  NotImplemented(String),
  Upstream(String),
  Timeout(String),
  /// Error upstream terklasifikasi: status HTTP masuk akal, kode
  /// terstruktur, pesan Inggris, tindakan untuk Arif. Teks Cina
  /// mentah tidak diteruskan ke klien (9Router/OpenBot).
  Classified {
    status: u16,
    code: &'static str,
    message: String,
    action: Option<String>,
  },
}

impl GatewayError {
  pub fn status_code(&self) -> u16 {
    match self {
      GatewayError::BadRequest(_) => 400,
      GatewayError::NotFound(_) => 404,
      GatewayError::NotImplemented(_) => 501,
      GatewayError::Upstream(_) => 502,
      GatewayError::Timeout(_) => 504,
      GatewayError::Classified { status, .. } => *status,
    }
  }
  pub fn message(&self) -> &str {
    match self {
      GatewayError::BadRequest(m)
      | GatewayError::NotFound(m)
      | GatewayError::NotImplemented(m)
      | GatewayError::Upstream(m)
      | GatewayError::Timeout(m) => m,
      GatewayError::Classified { message, .. } => message,
    }
  }
  pub fn error_code(&self) -> &str {
    match self {
      GatewayError::BadRequest(_) => "bad_request",
      GatewayError::NotFound(_) => "model_not_found",
      GatewayError::NotImplemented(_) => "not_implemented",
      GatewayError::Upstream(_) => "upstream_error",
      GatewayError::Timeout(_) => "gateway_timeout",
      GatewayError::Classified { code, .. } => code,
    }
  }
  pub fn to_openai_json(&self) -> Value {
    let action = match self {
      GatewayError::Classified { action, .. } => action.clone(),
      _ => None,
    };
    json!({
      "error": {
        "message": self.message(),
        "type": "diehao_gateway_error",
        "code": self.error_code(),
        "param": Value::Null,
        "diehao": {
          "httpStatus": self.status_code(),
          "action": action,
        },
      }
    })
  }
  /// Klasifikasi error upstream (sering berbahasa Cina dari protokol
  /// akun) menjadi status/kode/pesan Inggris + tindakan Arif.
  pub fn upstream(raw: &str, model: &str) -> GatewayError {
    let (status, code, message, action) = translate_upstream_error(raw, model);
    GatewayError::Classified { status, code, message, action }
  }
}


fn contains_cjk(text: &str) -> bool {
  text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// Petakan pesan error akun (Cina/Inggris) ke (HTTP status, kode,
/// pesan Inggris, tindakan). Teks Cina mentah tidak pernah lolos.
pub fn translate_upstream_error(
  raw: &str,
  model: &str,
) -> (u16, &'static str, String, Option<String>) {
  let r = raw;
  let lower = r.to_ascii_lowercase();
  let open_account = format!(
    "Open account {model} in Diehao-Arif, complete sign-in/onboarding/approval there, then retry."
  );
  if r.contains("登录授权") || r.contains("未登录") || r.contains("登录已过期")
    || r.contains("会话无效") || r.contains("登录态") || r.contains("请先完成登录")
    || lower.contains("not signed in") || lower.contains("needs auth")
  {
    return (409, "account_not_authenticated",
      format!("Account {model} is not signed in or its sign-in/onboarding is incomplete."),
      Some(open_account));
  }
  if r.contains("归属") {
    return (409, "account_ownership_conflict",
      format!("Account {model} has an ownership conflict that must be resolved first."),
      Some(format!("Open Diehao-Arif and resolve the account ownership decision for {model}, then retry.")));
  }
  if r.contains("验证码") || r.contains("风控") || r.contains("人机验证")
    || lower.contains("captcha") || lower.contains("verification required")
  {
    return (409, "verification_required",
      format!("Account {model} requires verification before it can reply."),
      Some(format!("Open account {model} in Diehao-Arif and complete the verification, then retry.")));
  }
  if r.contains("审批") || r.contains("等待授权") || lower.contains("waiting approval")
    || lower.contains("pending approval")
  {
    return (409, "waiting_approval",
      format!("Account {model} is waiting for approval."),
      Some("Approve or deny via POST /v1/tasks/{requestId}/approval or in the Diehao-Arif window.".to_string()));
  }
  if r.contains("额度") || r.contains("限额") || r.contains("用尽") || r.contains("耗尽")
    || lower.contains("quota") || lower.contains("rate limit")
  {
    return (429, "quota_exhausted",
      format!("Account {model} has no quota left or is rate-limited."),
      Some("Wait for the quota reset or use another account model (see GET /v1/models).".to_string()));
  }
  if r.contains("CVM") || r.contains("网页端") {
    return (409, "requires_web_view",
      format!("Account {model} must be used through its web view right now."),
      Some(open_account));
  }
  if r.contains("超时") || lower.contains("timeout") || lower.contains("timed out") {
    return (504, "upstream_timeout",
      format!("Account {model} timed out while replying."),
      Some("Retry, or check the account in Diehao-Arif if it keeps timing out.".to_string()));
  }
  if r.contains("离线") || r.contains("未连接") || r.contains("连接失败")
    || lower.contains("offline") || lower.contains("connection failed")
  {
    return (503, "account_offline",
      format!("Account {model} is offline or not connected."),
      Some(open_account));
  }
  if contains_cjk(r) {
    return (502, "upstream_error",
      format!("Account {model} failed to reply (upstream error)."),
      Some(format!("Open account {model} in Diehao-Arif to check its status, then retry.")));
  }
  (502, "upstream_error", r.trim().to_string(), None)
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
  /// true bila akun custom-site punya otomasi WebView (tahap 5).
  pub webview_chat: bool,
  /// Nama model berbasis alias akun, mis. muse-ariefwork28.
  /// Menghindari kebingungan urutan muse-1/muse-2.
  pub alias_model: Option<String>,
  /// Balasan direct terakhir yang selesai (ms), bila ada.
  pub last_direct_ok_ms: Option<u64>,
  /// Error direct terakhir sesudah balasan sukses terakhir (tahap 7:
  /// skor kesehatan combo). None bila tidak ada / sudah pulih.
  pub last_error: Option<String>,
  /// Alias sama dipakai akun lain pada provider yang sama
  /// (mis. entri lama logged_out + entri aktif).
  pub duplicate_alias: bool,
  /// Cooldown sesudah timeout (ms epoch); None bila sehat.
  pub cooldown_until_ms: Option<u64>,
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
        "webviewChat": self.webview_chat,
        "ready": self.ready(),
        "actionNeeded": self.action_needed(),
        "aliasModel": self.alias_model,
        "duplicateAlias": self.duplicate_alias,
        "lastDirectOkMs": self.last_direct_ok_ms,
        "cooldownUntilMs": self.cooldown_until_ms,
      }
    })
  }
}

impl GatewayModel {
  pub fn cooling_down(&self) -> bool {
    self.cooldown_until_ms.is_some_and(|until| until > now_ms())
  }
  pub fn ready(&self) -> bool {
    if self.cooling_down() {
      return false;
    }
    // Balasan direct yang pernah selesai juga bukti siap, walau
    // auth_state lama belum terbarui (cache status). Akun WebView
    // auth_state-nya sering unknown walau sesi situs hidup;
    // logged_out tetap tidak siap.
    (self.direct && (self.auth_state == "authenticated" || self.last_direct_ok_ms.is_some()))
      || (self.webview_chat && self.auth_state != "logged_out")
  }
  pub fn action_needed(&self) -> Option<String> {
    if !self.direct && !self.webview_chat {
      Some("Custom-site WebView account without a chat adapter yet: sign-in/quota/proxy are managed in Diehao-Arif; automated chat is not available for this site.".to_string())
    } else if self.webview_chat && self.auth_state == "logged_out" {
      Some(format!(
        "Account {} ({}) is logged out. Sign in again in its Diehao-Arif web view; routing skips it.",
        self.model, self.alias
      ))
    } else if self.webview_chat {
      None
    } else if self.auth_state == "logged_out" && self.last_direct_ok_ms.is_none() {
      Some(format!(
        "Account {} ({}) is logged out. Sign in again in Diehao-Arif, or delete this stale{} entry; routing skips it.",
        self.model,
        self.alias,
        if self.duplicate_alias { " duplicate" } else { "" }
      ))
    } else if self.auth_state != "authenticated" && self.last_direct_ok_ms.is_none() {
      Some(format!(
        "Open account {} in Diehao-Arif and complete sign-in/onboarding/approval there, then retry.",
        self.model
      ))
    } else {
      None
    }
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
fn auth_rank(state: &AuthState) -> u8 {
  match state {
    AuthState::Authenticated => 0,
    AuthState::Unknown => 1,
    AuthState::LoggedOut => 2,
  }
}

/// Daftar model dari akun. Dalam satu slug, akun authenticated
/// didahulukan, logged_out paling belakang: muse-1 tidak boleh
/// menunjuk entri lama yang mati bila ada akun aktif sesudahnya.
pub fn build_gateway_models(
  accounts: &[AccountRecord],
  custom_providers: &[CustomProviderRecord],
) -> Vec<GatewayModel> {
  // Urutan slug = kemunculan pertama; dalam slug urut auth_rank stabil.
  let mut slug_order: Vec<String> = Vec::new();
  for acc in accounts {
    let slug = model_slug_for_account(acc, custom_providers);
    if !slug_order.contains(&slug) {
      slug_order.push(slug);
    }
  }
  let mut ordered: Vec<&AccountRecord> = Vec::new();
  for slug in &slug_order {
    let mut group: Vec<&AccountRecord> = accounts
      .iter()
      .filter(|a| &model_slug_for_account(a, custom_providers) == slug)
      .collect();
    group.sort_by_key(|a| auth_rank(&a.auth_state));
    ordered.extend(group);
  }
  let mut alias_counts: HashMap<String, usize> = HashMap::new();
  for acc in accounts {
    let key = format!(
      "{}/{}",
      model_slug_for_account(acc, custom_providers),
      acc.alias.trim().to_ascii_lowercase()
    );
    *alias_counts.entry(key).or_insert(0) += 1;
  }
  let mut counters: HashMap<String, usize> = HashMap::new();
  ordered
    .iter()
    .map(|acc| {
      let slug = model_slug_for_account(acc, custom_providers);
      let n = counters.entry(slug.clone()).or_insert(0);
      *n += 1;
      let dup_key = format!("{slug}/{}", acc.alias.trim().to_ascii_lowercase());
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
        webview_chat: acc.provider_id.is_custom()
          && crate::webview_automation::webview_chat_supported_slug(&slug),
        alias_model: {
          let a = slugify(&acc.alias);
          if a.is_empty() || a.chars().all(|c| c.is_ascii_digit()) {
            None
          } else {
            Some(format!("{slug}-{a}"))
          }
        },
        last_direct_ok_ms: None,
        last_error: None,
        duplicate_alias: alias_counts.get(&dup_key).copied().unwrap_or(0) > 1,
        cooldown_until_ms: None,
      }
    })
    .collect()
}

pub async fn list_gateway_models(mgr: &SessionManager) -> Vec<GatewayModel> {
  let snap = mgr.get_snapshot().await;
  let mut models = build_gateway_models(&snap.accounts, &snap.custom_providers);
  for m in models.iter_mut() {
    m.cooldown_until_ms = cooldown_until(&m.provider_id, &m.uuid);
    m.last_direct_ok_ms = snap
      .cue_direct_chats
      .iter()
      .find(|c| chat_record_matches(&c.provider_id, &c.account_uuid, m))
      .and_then(|c| {
        c.messages
          .iter()
          .rev()
          .find(|msg| {
            msg.role == "assistant"
              && msg.status == GroupReplyStatus::Done
              && !msg.content.trim().is_empty()
          })
          .map(|msg| msg.created_at_ms)
      });
    m.last_error = snap
      .cue_direct_chats
      .iter()
      .find(|c| chat_record_matches(&c.provider_id, &c.account_uuid, m))
      .and_then(|c| {
        c.messages
          .iter()
          .rev()
          .find(|msg| {
            msg.role == "assistant"
              && matches!(msg.status, GroupReplyStatus::Error | GroupReplyStatus::NeedsAuth)
              && m.last_direct_ok_ms.is_none_or(|ok| msg.created_at_ms > ok)
          })
          .and_then(|msg| msg.error.clone())
      });
  }
  // Entri alias (muse-<alias>) menunjuk akun yang sama.
  let mut extra: Vec<GatewayModel> = Vec::new();
  for m in &models {
    if let Some(alias_model) = &m.alias_model {
      if !models.iter().any(|x| &x.model == alias_model) && !extra.iter().any(|x| &x.model == alias_model) {
        let mut e = m.clone();
        e.model = alias_model.clone();
        extra.push(e);
      }
    }
  }
  models.extend(extra);
  store_models_cache(&models);
  models
}

// ===== Cache daftar model gateway (28 Des 2026) =====
// get_snapshot antre di kunci inner yang sama dengan operasi
// WebView (switch/prewarm/sync). Di laptop 2 core kunci itu bisa
// dipegang puluhan detik, sehingga GET /v1/models ikut timeout
// padahal isinya nyaris tidak berubah. Jalur baca gateway memakai
// cache ini: segar <30 dtk langsung dipakai, basi dikembalikan
// sambil refresh di belakang, kosong ditunggu maksimal 5 dtk.
const MODELS_CACHE_TTL_MS: u64 = 30_000;

fn models_cache() -> &'static StdMutex<Option<(u64, Vec<GatewayModel>)>> {
  static CACHE: OnceLock<StdMutex<Option<(u64, Vec<GatewayModel>)>>> = OnceLock::new();
  CACHE.get_or_init(|| StdMutex::new(None))
}

fn store_models_cache(models: &[GatewayModel]) {
  if let Ok(mut guard) = models_cache().lock() {
    *guard = Some((now_ms(), models.to_vec()));
  }
}

fn cached_models() -> Option<(u64, Vec<GatewayModel>)> {
  models_cache().lock().ok().and_then(|g| g.clone())
}

static MODELS_REFRESHING: AtomicBool = AtomicBool::new(false);

fn spawn_models_refresh(mgr: &Arc<SessionManager>) {
  if MODELS_REFRESHING.swap(true, Ordering::SeqCst) {
    return;
  }
  let mgr = Arc::clone(mgr);
  tauri::async_runtime::spawn(async move {
    let _ = list_gateway_models(&mgr).await;
    MODELS_REFRESHING.store(false, Ordering::SeqCst);
  });
}

/// Daftar model untuk jalur baca gateway: tidak pernah antre lama
/// di kunci snapshot. Refresh penuh tetap lewat list_gateway_models
/// (yang memperbarui cache ini setiap sukses).
pub async fn list_gateway_models_cached(mgr: &Arc<SessionManager>) -> Vec<GatewayModel> {
  if let Some((at, models)) = cached_models() {
    if now_ms().saturating_sub(at) < MODELS_CACHE_TTL_MS {
      return models;
    }
    spawn_models_refresh(mgr);
    return models;
  }
  match tokio::time::timeout(Duration::from_secs(5), list_gateway_models(mgr)).await {
    Ok(models) => models,
    Err(_) => {
      spawn_models_refresh(mgr);
      Vec::new()
    }
  }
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

fn webview_sessions() -> &'static StdMutex<HashMap<String, String>> {
  static SESSIONS: OnceLock<StdMutex<HashMap<String, String>>> = OnceLock::new();
  SESSIONS.get_or_init(|| StdMutex::new(HashMap::new()))
}

// ===== arif8: cooldown akun sesudah timeout =====

fn cooldowns() -> &'static StdMutex<HashMap<String, u64>> {
  static MAP: OnceLock<StdMutex<HashMap<String, u64>>> = OnceLock::new();
  MAP.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn cooldown_key(provider_id: &str, uuid: &str) -> String {
  format!("{provider_id}/{uuid}")
}

/// Sisa cooldown (ms) dari nilai until; 0 bila sudah lewat.
pub fn cooldown_remaining_ms(until_ms: Option<u64>, now: u64) -> u64 {
  until_ms.map(|u| u.saturating_sub(now)).unwrap_or(0)
}

pub fn mark_account_cooldown(provider_id: &str, uuid: &str) {
  let until = now_ms() + COOLDOWN_SECS * 1000;
  if let Ok(mut map) = cooldowns().lock() {
    map.insert(cooldown_key(provider_id, uuid), until);
  }
}

pub fn clear_account_cooldown(provider_id: &str, uuid: &str) {
  if let Ok(mut map) = cooldowns().lock() {
    map.remove(&cooldown_key(provider_id, uuid));
  }
}

pub fn cooldown_until(provider_id: &str, uuid: &str) -> Option<u64> {
  let now = now_ms();
  let mut map = cooldowns().lock().ok()?;
  let key = cooldown_key(provider_id, uuid);
  match map.get(&key).copied() {
    Some(until) if until > now => Some(until),
    Some(_) => {
      map.remove(&key);
      None
    }
    None => None,
  }
}

/// Ratakan messages OpenAI menjadi satu prompt (arif8).
///
/// Hanya pesan user terakhir yang dikirim, plus pesan sesudahnya
/// (assistant/tool) agar putaran tool agent tetap utuh. System
/// prompt dan riwayat sebelum user terakhir DIBUANG: utas direct
/// chat per akun sudah stateful, dan system prompt raksasa agent
/// (Hermes/OpenBot, ribuan token) membuat akun Muse lambat
/// (~30 detik) dan balasannya melenceng dari perintah user.
/// Pola sama dengan shim GPA-Multi yang terbukti exact-reply.
/// Lampiran tetap diambil dari seluruh messages oleh
/// parse_attachments. Bila tidak ada pesan user, pesan non-system
/// terakhir dipakai.
pub fn flatten_messages(messages: &[Value]) -> Result<String, GatewayError> {
  let role_of = |msg: &Value| {
    msg.get("role")
      .and_then(|v| v.as_str())
      .unwrap_or("user")
      .to_string()
  };
  let start = messages
    .iter()
    .rposition(|m| role_of(m) == "user")
    .or_else(|| messages.iter().rposition(|m| role_of(m) != "system"))
    .unwrap_or(0);
  let mut parts: Vec<String> = Vec::new();
  for msg in &messages[start..] {
    let role = role_of(msg);
    if role == "system" {
      continue;
    }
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
    match role.as_str() {
      "assistant" => parts.push(format!("[Assistant sebelumnya]\n{content}")),
      "tool" => parts.push(format!("[Hasil tool]\n{content}")),
      _ => parts.push(content.to_string()),
    }
  }
  if parts.is_empty() {
    return Err(GatewayError::BadRequest(
      "messages is empty or has no text".to_string(),
    ));
  }
  Ok(parts.join("\n\n"))
}

// ===== Tahap 4: registry tugas, event terstruktur, lampiran, sesi =====

#[derive(Debug, Clone)]
pub struct TaskRecord {
  pub id: String,
  pub model: String,
  pub session: Option<String>,
  pub status: String, // queued|running|tool|waiting_approval|done|error
  pub created_at_ms: u64,
  pub updated_at_ms: u64,
  pub events: Vec<Value>,
  pub approval: Option<Value>,
  pub content: Option<String>,
  pub media: Vec<Value>,
  pub error: Option<String>,
  pub provider_id: String,
  pub uuid: String,
  pub msg_id: Option<String>,
}

fn task_registry() -> &'static StdMutex<HashMap<String, TaskRecord>> {
  static REG: OnceLock<StdMutex<HashMap<String, TaskRecord>>> = OnceLock::new();
  REG.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0)
}

pub fn register_task(id: &str, model: &str, session: Option<String>) {
  let mut reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
  // Batasi registry: buang tugas selesai tertua bila >100.
  if reg.len() >= 100 {
    let mut done: Vec<(u64, String)> = reg
      .values()
      .filter(|r| r.status == "done" || r.status == "error")
      .map(|r| (r.updated_at_ms, r.id.clone()))
      .collect();
    done.sort();
    for (_, old) in done.into_iter().take(20) {
      reg.remove(&old);
    }
  }
  let now = now_ms();
  reg.insert(
    id.to_string(),
    TaskRecord {
      id: id.to_string(),
      model: model.to_string(),
      session,
      status: "queued".to_string(),
      created_at_ms: now,
      updated_at_ms: now,
      events: Vec::new(),
      approval: None,
      content: None,
      media: Vec::new(),
      error: None,
      provider_id: String::new(),
      uuid: String::new(),
      msg_id: None,
    },
  );
  drop(reg);
  record_task_event(id, "queued", json!({}));
}

pub fn record_task_event(id: &str, kind: &str, data: Value) -> Value {
  let mut reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
  let Some(rec) = reg.get_mut(id) else {
    return json!({"type": kind, "requestId": id});
  };
  rec.updated_at_ms = now_ms();
  match kind {
    "queued" | "running" | "tool" | "waiting_approval" | "done" | "error" => {
      rec.status = kind.to_string();
    }
    _ => {}
  }
  let mut ev = json!({
    "seq": rec.events.len() + 1,
    "ts": rec.updated_at_ms,
    "type": kind,
    "requestId": id,
    "model": rec.model,
    "session": rec.session,
    "status": rec.status,
  });
  if let (Some(obj), Some(extra)) = (ev.as_object_mut(), data.as_object()) {
    for (k, v) in extra {
      obj.insert(k.clone(), v.clone());
    }
  }
  rec.events.push(ev.clone());
  if rec.events.len() > 300 {
    rec.events.drain(0..100);
  }
  ev
}

fn update_task<F: FnOnce(&mut TaskRecord)>(id: &str, f: F) {
  let mut reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
  if let Some(rec) = reg.get_mut(id) {
    f(rec);
    rec.updated_at_ms = now_ms();
  }
}

pub fn task_status_json(id: &str) -> Option<Value> {
  let reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
  reg.get(id).map(|r| {
    json!({
      "requestId": r.id,
      "model": r.model,
      "session": r.session,
      "status": r.status,
      "createdAtMs": r.created_at_ms,
      "updatedAtMs": r.updated_at_ms,
      "approval": r.approval,
      "content": r.content,
      "media": r.media,
      "error": r.error,
      "events": r.events,
    })
  })
}

pub fn list_tasks_json() -> Value {
  let reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
  let mut rows: Vec<Value> = reg
    .values()
    .map(|r| {
      json!({
        "requestId": r.id, "model": r.model, "session": r.session,
        "status": r.status, "createdAtMs": r.created_at_ms,
        "updatedAtMs": r.updated_at_ms,
        "approval": r.approval, "error": r.error,
      })
    })
    .collect();
  rows.sort_by_key(|r| r["createdAtMs"].as_u64().unwrap_or(0));
  json!({"tasks": rows})
}

/// Petakan status pesan direct ke status tugas gateway.
pub fn status_kind(status: &GroupReplyStatus, stage_label: Option<&str>) -> &'static str {
  match status {
    GroupReplyStatus::Queued => "queued",
    GroupReplyStatus::Sending => "running",
    GroupReplyStatus::Streaming => {
      let label = stage_label.unwrap_or("").to_ascii_lowercase();
      if label.contains("tool") || label.contains("工具") {
        "tool"
      } else {
        "running"
      }
    }
    GroupReplyStatus::WaitingApproval => "waiting_approval",
    GroupReplyStatus::Done => "done",
    GroupReplyStatus::NeedsAuth | GroupReplyStatus::Error => "error",
  }
}

/// Delta teks streaming: sisa bila konten tumbuh sebagai prefix,
/// konten penuh bila ditulis ulang (klien menerima apa adanya).
pub fn text_delta(sent: &str, current: &str) -> String {
  if current.len() > sent.len() && current.starts_with(sent) {
    current[sent.len()..].to_string()
  } else if current == sent {
    String::new()
  } else {
    current.to_string()
  }
}

fn parse_data_uri(uri: &str) -> Result<(String, String), GatewayError> {
  // data:<mime>;base64,<data>
  let rest = uri.strip_prefix("data:").ok_or_else(|| {
    GatewayError::BadRequest(
      "attachments must be base64 data URIs; external URLs are not fetched by the gateway (anti-SSRF)".to_string(),
    )
  })?;
  let (meta, data) = rest
    .split_once(',')
    .ok_or_else(|| GatewayError::BadRequest("invalid attachment data URI".to_string()))?;
  if !meta.to_ascii_lowercase().contains(";base64") {
    return Err(GatewayError::BadRequest(
      "attachment data URI must use ;base64".to_string(),
    ));
  }
  let mime = meta.split(';').next().unwrap_or("application/octet-stream");
  let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
  Ok((mime.to_string(), data.trim().to_string()))
}

fn ext_for_mime(mime: &str) -> &'static str {
  match mime {
    "image/png" => "png",
    "image/jpeg" => "jpg",
    "image/gif" => "gif",
    "image/webp" => "webp",
    "application/pdf" => "pdf",
    "text/plain" => "txt",
    "audio/mpeg" => "mp3",
    "audio/wav" | "audio/x-wav" => "wav",
    _ => "bin",
  }
}

/// Lampiran masuk OpenAI content parts -> DirectUploadAttachment
/// jalur direct chat native (maks 6, sesuai batas protokol).
/// Didukung: image_url data URI, file{file_data,filename},
/// input_audio{data,format}. URL http(s) ditolak jujur.
pub fn parse_attachments(messages: &[Value]) -> Result<Vec<DirectUploadAttachment>, GatewayError> {
  let mut out: Vec<DirectUploadAttachment> = Vec::new();
  for msg in messages {
    let Some(items) = msg.get("content").and_then(|v| v.as_array()) else {
      continue;
    };
    for it in items {
      let ty = it.get("type").and_then(|v| v.as_str()).unwrap_or("");
      let att = match ty {
        "image_url" => {
          let url = it
            .get("image_url")
            .and_then(|v| v.get("url").and_then(|u| u.as_str()).or_else(|| v.as_str()))
            .unwrap_or("");
          let (mime, b64) = parse_data_uri(url)?;
          DirectUploadAttachment {
            name: format!("image-{}.{}", out.len() + 1, ext_for_mime(&mime)),
            mime_type: mime,
            size: b64.len() * 3 / 4,
            data_base64: b64,
            local_path: None,
            extracted_text: None,
          }
        }
        "file" => {
          let f = it.get("file").cloned().unwrap_or(Value::Null);
          let data = f.get("file_data").and_then(|v| v.as_str()).unwrap_or("");
          let (mime, b64) = parse_data_uri(data)?;
          DirectUploadAttachment {
            name: f
              .get("filename")
              .and_then(|v| v.as_str())
              .filter(|n| !n.trim().is_empty())
              .unwrap_or("attachment.bin")
              .to_string(),
            mime_type: mime,
            size: b64.len() * 3 / 4,
            data_base64: b64,
            local_path: None,
            extracted_text: None,
          }
        }
        "input_audio" => {
          let a = it.get("input_audio").cloned().unwrap_or(Value::Null);
          let b64 = a.get("data").and_then(|v| v.as_str()).unwrap_or("").to_string();
          if b64.is_empty() {
            return Err(GatewayError::BadRequest("input_audio without data".to_string()));
          }
          let fmt = a.get("format").and_then(|v| v.as_str()).unwrap_or("mp3");
          DirectUploadAttachment {
            name: format!("audio-{}.{fmt}", out.len() + 1),
            mime_type: format!("audio/{fmt}"),
            size: b64.len() * 3 / 4,
            data_base64: b64,
            local_path: None,
            extracted_text: None,
          }
        }
        _ => continue,
      };
      out.push(att);
      if out.len() > 6 {
        return Err(GatewayError::BadRequest(
          "maximum 6 attachments per message (direct-chat limit)".to_string(),
        ));
      }
    }
  }
  Ok(out)
}

/// Lampiran keluar dari balasan akun, terstruktur.
pub fn media_to_json(media: &[crate::storage::GroupMediaAttachment]) -> Vec<Value> {
  media
    .iter()
    .map(|m| {
      json!({
        "kind": m.kind,
        "url": m.url,
        "mimeType": m.mime_type,
        "name": m.name,
        "sizeBytes": m.size_bytes,
        "textPreview": m.text_preview,
      })
    })
    .collect()
}

#[derive(Default)]
pub struct AskOptions {
  pub attachments: Vec<DirectUploadAttachment>,
  pub session: Option<String>,
  pub request_id: Option<String>,
  /// Kanal event streaming: {type:delta|queued|running|tool|
  /// waiting_approval|done|error, ...}
  pub event_tx: Option<mpsc::UnboundedSender<Value>>,
}

fn emit(opts: &AskOptions, ev: Value) {
  if let Some(tx) = &opts.event_tx {
    let _ = tx.send(ev);
  }
}

/// Petakan approve/deny generik ke decision opsi approval akun.
/// Decision eksak dari opsi selalu menang.
pub fn map_approval_decision(approval: &Value, decision: &str) -> String {
  let d = decision.trim();
  let options = approval
    .get("options")
    .and_then(|v| v.as_array())
    .cloned()
    .unwrap_or_default();
  if options
    .iter()
    .any(|o| o.get("decision").and_then(|v| v.as_str()) == Some(d))
  {
    return d.to_string();
  }
  let want_approve = matches!(d.to_ascii_lowercase().as_str(), "approve" | "approved" | "allow" | "yes" | "true");
  let want_deny = matches!(d.to_ascii_lowercase().as_str(), "deny" | "denied" | "reject" | "no" | "false" | "cancel");
  if want_approve || want_deny {
    let needles: &[&str] = if want_approve {
      &["allow", "approve", "yes", "once", "confirm", "ok"]
    } else {
      &["deny", "reject", "no", "cancel", "decline"]
    };
    for o in &options {
      let dec = o.get("decision").and_then(|v| v.as_str()).unwrap_or("");
      let destructive = o.get("destructive").and_then(|v| v.as_bool()).unwrap_or(false);
      if want_approve && destructive {
        continue;
      }
      if needles.iter().any(|n| dec.to_ascii_lowercase().contains(n)) {
        return dec.to_string();
      }
    }
    if want_approve {
      if let Some(o) = options
        .iter()
        .find(|o| !o.get("destructive").and_then(|v| v.as_bool()).unwrap_or(false))
      {
        if let Some(dec) = o.get("decision").and_then(|v| v.as_str()) {
          return dec.to_string();
        }
      }
    }
  }
  d.to_string()
}

/// Jawab approval tugas yang sedang menunggu lewat jalur sentinel
/// yang sama dengan UI (SessionManager::resolve_direct_approval).
pub async fn resolve_task_approval(
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  request_id: &str,
  decision: &str,
) -> Result<Value, GatewayError> {
  let (provider_id, uuid, msg_id, approval) = {
    let reg = task_registry().lock().unwrap_or_else(|e| e.into_inner());
    let rec = reg.get(request_id).ok_or_else(|| {
      GatewayError::NotFound(format!("request id '{request_id}' not found"))
    })?;
    (
      rec.provider_id.clone(),
      rec.uuid.clone(),
      rec.msg_id.clone(),
      rec.approval.clone(),
    )
  };
  let Some(msg_id) = msg_id else {
    return Err(GatewayError::BadRequest(
      "this task has no assistant message waiting for approval".to_string(),
    ));
  };
  let mapped = approval
    .as_ref()
    .map(|a| map_approval_decision(a, decision))
    .unwrap_or_else(|| decision.trim().to_string());
  mgr.resolve_direct_approval(app, &provider_id, &uuid, &msg_id, &mapped)
    .await
    .map_err(GatewayError::Upstream)?;
  update_task(request_id, |r| {
    r.approval = None;
    r.status = "running".to_string();
  });
  let ev = record_task_event(
    request_id,
    "approval_resolved",
    json!({"decision": mapped}),
  );
  Ok(json!({"requestId": request_id, "decision": mapped, "event": ev}))
}

pub struct AskOutcome {
  pub model: String,
  pub content: String,
  pub request_id: String,
  pub session: Option<String>,
  pub media: Vec<Value>,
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
  ask_account_ex(mgr, app, model, prompt, timeout_secs, AskOptions::default()).await
}

/// Jalur bersama gateway HTTP dan tool MCP ask_account:
/// petakan model -> akun, antre per akun, kirim direct message
/// (dengan lampiran bila ada), poll snapshot sampai balasan
/// assistant selesai. Event queued/running/tool/waiting_approval/
/// done/error dicatat per request id dan diteruskan ke event_tx
/// untuk streaming SSE. Sesi (diehao_session) memisahkan tugas di
/// registry + penanda prompt; utas direct akun tetap satu per akun
/// (batas protokol: tidak ada multi-utas per akun di Diehao).
pub async fn ask_account_ex(
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  model: &str,
  prompt: &str,
  timeout_secs: u64,
  opts: AskOptions,
) -> Result<AskOutcome, GatewayError> {
  let request_id = opts
    .request_id
    .clone()
    .filter(|r| !r.trim().is_empty())
    .unwrap_or_else(|| uuid::Uuid::new_v4().hyphenated().to_string());
  let session = opts
    .session
    .clone()
    .map(|s| s.trim().chars().take(128).collect::<String>())
    .filter(|s| !s.is_empty());
  register_task(&request_id, model.trim(), session.clone());
  let fail = |opts: &AskOptions, e: GatewayError| -> GatewayError {
    update_task(&request_id, |r| r.error = Some(e.message().to_string()));
    let ev = record_task_event(&request_id, "error", json!({"error": e.message()}));
    emit(opts, ev);
    e
  };

  let models = list_gateway_models_cached(mgr).await;
  let target = match models
    .iter()
    .find(|m| m.model == model.trim().to_ascii_lowercase())
    .cloned()
  {
    Some(t) => t,
    None => {
      return Err(fail(
        &opts,
        GatewayError::NotFound(format!(
          "model '{model}' not found; see GET /v1/models"
        )),
      ))
    }
  };
  update_task(&request_id, |r| {
    r.model = target.model.clone();
    r.provider_id = target.provider_id.clone();
    r.uuid = target.uuid.clone();
  });
  if !target.direct && !target.webview_chat {
    return Err(fail(
      &opts,
      GatewayError::NotImplemented(format!(
        "account {} ({}) is a custom-site WebView account without a chat adapter yet; sign-in/quota/proxy stay managed in Diehao-Arif",
        target.model, target.alias
      )),
    ));
  }
  if target.webview_chat && target.auth_state == "logged_out" {
    return Err(fail(
      &opts,
      GatewayError::upstream("请先完成该账号的登录授权", &target.model),
    ));
  }
  if target.direct && target.auth_state != "authenticated" && target.last_direct_ok_ms.is_none() {
    return Err(fail(
      &opts,
      GatewayError::upstream("请先完成该账号的登录授权", &target.model),
    ));
  }
  if target.cooling_down() {
    let secs = cooldown_remaining_ms(target.cooldown_until_ms, now_ms()) / 1000;
    return Err(fail(
      &opts,
      GatewayError::Classified {
        status: 503,
        code: "account_cooldown",
        message: format!(
          "account {} timed out recently and is cooling down for {} more seconds; routing should use another account",
          target.model, secs
        ),
        action: Some("Retry after the cooldown, or pick another account model.".to_string()),
      },
    ));
  }
  if prompt.trim().is_empty() && opts.attachments.is_empty() {
    return Err(fail(&opts, GatewayError::BadRequest("empty prompt".to_string())));
  }

  // Satu tugas aktif per akun; akun lain tetap paralel.
  let lock = lock_for_account(&target.provider_id, &target.uuid);
  let _guard = lock.lock().await;
  let ev = record_task_event(&request_id, "running", json!({"phase": "sending"}));
  emit(&opts, ev);

  if target.webview_chat {
    // Tahap 5: otomasi WebView akun (antrean per akun sama).
    let start_new_chat = {
      let key = format!("{}/{}", target.provider_id, target.uuid);
      let mut map = webview_sessions().lock().unwrap_or_else(|e| e.into_inner());
      let prev = map.get(&key).cloned();
      let start = crate::webview_automation::should_start_new_chat(
        prev.as_deref(),
        session.as_deref(),
      );
      match &session {
        Some(sess) => {
          map.insert(key, sess.clone());
        }
        None => {
          map.remove(&key);
        }
      }
      start
    };
    let timeout = timeout_secs.clamp(10, 900);
    let mut sent = String::new();
    let event_tx = opts.event_tx.clone();
    let req_id_cb = request_id.clone();
    let mut on_text = |full: &str| {
      let delta = text_delta(&sent, full);
      if !delta.is_empty() {
        sent = full.to_string();
        if let Some(tx) = &event_tx {
          let _ = tx.send(json!({"type": "delta", "requestId": req_id_cb, "content": delta}));
        }
      }
    };
    let result = mgr
      .ask_webview_account(
        app,
        &target.provider_id,
        &target.uuid,
        &target.model,
        prompt,
        &opts.attachments,
        start_new_chat,
        timeout,
        &request_id,
        &mut on_text,
      )
      .await;
    return match result {
      Ok((content, media_raw)) => {
        clear_account_cooldown(&target.provider_id, &target.uuid);
        let media = media_to_json(&media_raw);
        update_task(&request_id, |r| {
          r.content = Some(content.clone());
          r.media = media.clone();
          r.approval = None;
        });
        let ev = record_task_event(
          &request_id,
          "done",
          json!({"media": media, "contentLength": content.len(), "via": "webview"}),
        );
        emit(&opts, ev);
        Ok(AskOutcome {
          model: target.model.clone(),
          content,
          request_id: request_id.clone(),
          session: session.clone(),
          media,
        })
      }
      Err(f) => {
        if f.status == 504 {
          mark_account_cooldown(&target.provider_id, &target.uuid);
        }
        Err(fail(
        &opts,
        GatewayError::Classified {
          status: f.status,
          code: f.code,
          message: f.message,
          action: f.action,
        },
      ))
      }
    };
  }

  let effective_prompt = match &session {
    Some(sess) => format!("[Diehao session: {sess}]\n{prompt}"),
    None => prompt.to_string(),
  };
  let attachments = if opts.attachments.is_empty() {
    None
  } else {
    Some(opts.attachments.clone())
  };
  let snap = match mgr
    .send_direct_message(app, &target.provider_id, &target.uuid, &effective_prompt, attachments)
    .await
  {
    Ok(s) => s,
    Err(e) => return Err(fail(&opts, GatewayError::upstream(&e, &target.model))),
  };

  let assistant_id = match find_last_assistant_id(&snap, &target) {
    Some(id) => id,
    None => {
      return Err(fail(
        &opts,
        GatewayError::Upstream("message sent but the reply could not be tracked".to_string()),
      ))
    }
  };
  update_task(&request_id, |r| r.msg_id = Some(assistant_id.clone()));

  let timeout = timeout_secs.clamp(10, 900);
  let mut deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
  let mut sent = String::new();
  let mut last_stage: Option<String> = None;
  let mut last_approval_id: Option<String> = None;
  let mut approval_since: Option<tokio::time::Instant> = None;
  loop {
    let snap = mgr.get_snapshot().await;
    if let Some(msg) = find_message(&snap, &target, &assistant_id) {
      // Delta teks untuk streaming.
      let delta = text_delta(&sent, &msg.content);
      if !delta.is_empty() {
        sent = msg.content.clone();
        emit(
          &opts,
          json!({"type": "delta", "requestId": request_id, "content": delta}),
        );
      }
      let kind = status_kind(&msg.status, msg.stage_label.as_deref());
      if kind == "waiting_approval" || msg.pending_approval.is_some() {
        if approval_since.is_none() {
          approval_since = Some(tokio::time::Instant::now());
        }
        if let Some(pa) = &msg.pending_approval {
          if last_approval_id.as_deref() != Some(pa.approval_id.as_str()) {
            last_approval_id = Some(pa.approval_id.clone());
            let approval = json!({
              "approvalId": pa.approval_id,
              "provider": pa.provider,
              "summary": pa.summary,
              "displayHint": pa.display_hint,
              "options": pa.options.iter().map(|o| json!({
                "label": o.label, "decision": o.decision, "destructive": o.destructive,
              })).collect::<Vec<_>>(),
              "model": target.model,
              "requestId": request_id,
              "resolve": format!("POST /v1/tasks/{request_id}/approval {{\"decision\":\"approve\"|\"deny\"|<option decision>}}"),
            });
            update_task(&request_id, |r| r.approval = Some(approval.clone()));
            let ev = record_task_event(
              &request_id,
              "waiting_approval",
              json!({"approval": approval}),
            );
            emit(&opts, ev);
          }
        }
        // Menunggu approval bukan timeout tugas: tenggat digeser,
        // dibatasi total tunggu approval 30 menit.
        if approval_since
          .map(|t| t.elapsed() < Duration::from_secs(1800))
          .unwrap_or(false)
        {
          deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
        }
      } else {
        approval_since = None;
        if msg.stage_label != last_stage {
          last_stage = msg.stage_label.clone();
          if let Some(stage) = &msg.stage_label {
            if !stage.trim().is_empty() {
              let ev = record_task_event(
                &request_id,
                kind,
                json!({"stage": stage}),
              );
              emit(&opts, ev);
            }
          }
        }
      }
      match msg.status {
        GroupReplyStatus::Done => {
          clear_account_cooldown(&target.provider_id, &target.uuid);
          let media = media_to_json(&msg.media);
          update_task(&request_id, |r| {
            r.content = Some(msg.content.clone());
            r.media = media.clone();
            r.approval = None;
          });
          let ev = record_task_event(
            &request_id,
            "done",
            json!({"media": media, "contentLength": msg.content.len()}),
          );
          emit(&opts, ev);
          return Ok(AskOutcome {
            model: target.model.clone(),
            content: msg.content.clone(),
            request_id: request_id.clone(),
            session: session.clone(),
            media,
          });
        }
        GroupReplyStatus::Error | GroupReplyStatus::NeedsAuth => {
          return Err(fail(
            &opts,
            GatewayError::upstream(
              msg.error
                .as_deref()
                .unwrap_or("account failed to reply"),
              &target.model,
            ),
          ));
        }
        _ => {}
      }
    }
    if tokio::time::Instant::now() >= deadline {
      mark_account_cooldown(&target.provider_id, &target.uuid);
      return Err(fail(
        &opts,
        GatewayError::Timeout(format!(
          "account {} did not finish within {} seconds; check GET /v1/tasks/{} (it may be waiting for approval)",
          target.model, timeout, request_id
        )),
      ));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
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

fn status_line_for(status: u16) -> &'static str {
  match status {
    200 => "200 OK",
    202 => "202 Accepted",
    400 => "400 Bad Request",
    404 => "404 Not Found",
    409 => "409 Conflict",
    429 => "429 Too Many Requests",
    503 => "503 Service Unavailable",
    501 => "501 Not Implemented",
    502 => "502 Bad Gateway",
    504 => "504 Gateway Timeout",
    _ => "500 Internal Server Error",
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
  let method = parts.next().unwrap_or("").to_string();
  let path = parts
    .next()
    .unwrap_or("")
    .split('?')
    .next()
    .unwrap_or("")
    .to_string();
  let header_session = headers
    .get("x-diehao-session")
    .cloned()
    .filter(|v| !v.trim().is_empty());
  let header_request_id = headers
    .get("x-diehao-request-id")
    .cloned()
    .filter(|v| !v.trim().is_empty());

  // Streaming SSE ditangani terpisah karena menulis bertahap.
  if method == "POST" && path == "/v1/chat/completions" {
    if let Ok(req) = serde_json::from_slice::<Value>(&body) {
      if req.get("stream").and_then(|v| v.as_bool()).unwrap_or(false) {
        return handle_chat_stream(&mut stream, &mgr, &app, &req, header_session, header_request_id)
          .await;
      }
    }
  }

  let (status, payload): (u16, Value) = match (method.as_str(), path.as_str()) {
    ("GET", "/v1/models") => {
      let models = list_gateway_models_cached(&mgr).await;
      let mut data: Vec<Value> = models.iter().map(|m| m.to_openai_json()).collect();
      // Tahap 1 spark-auto: model mentah ber-tool via engine
      // muse-web sidecar, hanya diterbitkan bila engine.key ada.
      let spark_cfg = crate::spark_sidecar::SparkConfig::from_env();
      if spark_cfg.configured() {
        data.push(json!({
          "id": crate::spark_sidecar::SPARK_AUTO_MODEL,
          "object": "model",
          "owned_by": "diehao-spark",
          "diehao": {
            "kind": "spark_sidecar",
            "tools": true,
            "engine": spark_cfg.base_url,
          },
        }));
      }
      (200, json!({ "object": "list", "data": data }))
    }
    ("POST", "/v1/chat/completions") => {
      match handle_chat_completions(&mgr, &app, &body, header_session, header_request_id).await {
        Ok(v) => v,
        Err(e) => (e.status_code(), e.to_openai_json()),
      }
    }
    ("GET", "/v1/tasks") => (200, list_tasks_json()),
    ("GET", p) if p.starts_with("/v1/tasks/") => {
      let id = p.trim_start_matches("/v1/tasks/").trim_matches('/');
      match task_status_json(id) {
        Some(v) => (200, v),
        None => (
          404,
          json!({"error": {"message": format!("request id '{id}' not found"), "type": "diehao_gateway_error", "code": 404}}),
        ),
      }
    }
    ("POST", p) if p.starts_with("/v1/tasks/") && p.ends_with("/approval") => {
      let id = p
        .trim_start_matches("/v1/tasks/")
        .trim_end_matches("/approval")
        .trim_matches('/');
      let decision = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| {
          v.get("decision")
            .and_then(|d| d.as_str())
            .map(|d| d.to_string())
        })
        .unwrap_or_default();
      if decision.trim().is_empty() {
        (
          400,
          json!({"error": {"message": "field decision is required (approve|deny|<option decision>)", "type": "diehao_gateway_error", "code": 400}}),
        )
      } else {
        match resolve_task_approval(&mgr, &app, id, &decision).await {
          Ok(v) => (200, v),
          Err(e) => (e.status_code(), e.to_openai_json()),
        }
      }
    }
    _ => (
      404,
      json!({"error": {"message": format!("route not found: {method} {path}"), "type": "diehao_gateway_error", "code": 404}}),
    ),
  };

  let _ = write_http_response(&mut stream, status_line_for(status), &payload.to_string()).await;
  Ok(())
}

struct ParsedChat {
  model: String,
  prompt: String,
  timeout: u64,
  attachments: Vec<DirectUploadAttachment>,
  session: Option<String>,
  request_id: Option<String>,
  async_mode: bool,
}

/// Parse request chat OpenAI. Field `tools`, `tool_choice`,
/// `response_format`, `temperature`, dll SENGAJA tidak dibaca dan
/// tidak diteruskan: akun Muse direct chat tidak punya OpenAI
/// tool calling, dan definisi tools agent raksasa (Hermes/OpenBot)
/// tidak boleh bocor ke prompt. Hanya messages (dipangkas
/// flatten_messages), model, lampiran, sesi yang dipakai.
/// Dikunci test parse_chat_request_ignores_tools.
fn parse_chat_request(
  req: &Value,
  header_session: Option<String>,
  header_request_id: Option<String>,
) -> Result<ParsedChat, GatewayError> {
  let model = req
    .get("model")
    .and_then(|v| v.as_str())
    .ok_or_else(|| GatewayError::BadRequest("field model is required".to_string()))?
    .to_string();
  let messages = req
    .get("messages")
    .and_then(|v| v.as_array())
    .ok_or_else(|| GatewayError::BadRequest("field messages must be an array".to_string()))?;
  let attachments = parse_attachments(messages)?;
  let prompt = match flatten_messages(messages) {
    Ok(p) => p,
    Err(e) => {
      if attachments.is_empty() {
        return Err(e);
      }
      "Please process the attached file(s).".to_string()
    }
  };
  Ok(ParsedChat {
    model,
    prompt,
    timeout: req
      .get("diehao_timeout_secs")
      .and_then(|v| v.as_u64())
      .unwrap_or(DEFAULT_TIMEOUT_SECS),
    attachments,
    session: req
      .get("diehao_session")
      .and_then(|v| v.as_str())
      .map(|s| s.to_string())
      .filter(|s| !s.trim().is_empty())
      .or(header_session),
    request_id: req
      .get("diehao_request_id")
      .and_then(|v| v.as_str())
      .map(|s| s.to_string())
      .filter(|s| !s.trim().is_empty())
      .or(header_request_id),
    async_mode: req
      .get("diehao_async")
      .and_then(|v| v.as_bool())
      .unwrap_or(false),
  })
}

fn completion_json(outcome: &AskOutcome) -> Value {
  json!({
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
    "diehao": {
      "requestId": outcome.request_id,
      "session": outcome.session,
      "media": outcome.media,
      "taskUrl": format!("/v1/tasks/{}", outcome.request_id),
    },
  })
}

async fn handle_chat_completions(
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  body: &[u8],
  header_session: Option<String>,
  header_request_id: Option<String>,
) -> Result<(u16, Value), GatewayError> {
  let req: Value = serde_json::from_slice(body)
    .map_err(|e| GatewayError::BadRequest(format!("invalid JSON: {e}")))?;
  // spark-auto/spark/<akun>: proxy utuh ke engine muse-web,
  // tools diteruskan (beda jalur akun personal yang membuangnya).
  if crate::spark_sidecar::is_spark_model(req.get("model").and_then(|v| v.as_str()).unwrap_or("")) {
    let cfg = crate::spark_sidecar::SparkConfig::from_env();
    return Ok(crate::spark_sidecar::forward_chat(&cfg, &req).await);
  }
  let parsed = parse_chat_request(&req, header_session, header_request_id)?;
  let request_id = parsed
    .request_id
    .clone()
    .unwrap_or_else(|| uuid::Uuid::new_v4().hyphenated().to_string());
  let opts = AskOptions {
    attachments: parsed.attachments.clone(),
    session: parsed.session.clone(),
    request_id: Some(request_id.clone()),
    event_tx: None,
  };
  if parsed.async_mode {
    // Tugas jalan di latar; pantau /v1/tasks/{id}, jawab approval
    // lewat POST /v1/tasks/{id}/approval.
    let mgr2 = Arc::clone(mgr);
    let app2 = app.clone();
    let model2 = parsed.model.clone();
    let prompt2 = parsed.prompt.clone();
    let timeout2 = parsed.timeout;
    register_task(&request_id, &parsed.model, parsed.session.clone());
    tauri::async_runtime::spawn(async move {
      let _ = ask_account_ex(&mgr2, &app2, &model2, &prompt2, timeout2, opts).await;
    });
    return Ok((
      202,
      json!({
        "requestId": request_id,
        "status": "queued",
        "model": parsed.model,
        "session": parsed.session,
        "taskUrl": format!("/v1/tasks/{request_id}"),
        "approvalUrl": format!("/v1/tasks/{request_id}/approval"),
      }),
    ));
  }
  let outcome = ask_account_ex(mgr, app, &parsed.model, &parsed.prompt, parsed.timeout, opts).await?;
  Ok((200, completion_json(&outcome)))
}

/// Chunk SSE OpenAI chat.completion.chunk.
pub fn sse_chunk(id: &str, model: &str, delta: Value, finish: Option<&str>) -> String {
  let payload = json!({
    "id": id,
    "object": "chat.completion.chunk",
    "created": now_unix_secs(),
    "model": model,
    "choices": [{
      "index": 0,
      "delta": delta,
      "finish_reason": finish,
    }],
  });
  format!("data: {payload}\n\n")
}

async fn handle_chat_stream(
  stream: &mut TcpStream,
  mgr: &Arc<SessionManager>,
  app: &AppHandle,
  req: &Value,
  header_session: Option<String>,
  header_request_id: Option<String>,
) -> Result<(), String> {
  // spark-auto streaming: engine dipanggil non-stream, hasilnya
  // dibungkus SSE satu chunk (content/tool_calls utuh). Streaming
  // token-per-token dari engine belum di tahap 1.
  let req_model = req.get("model").and_then(|v| v.as_str()).unwrap_or("");
  if crate::spark_sidecar::is_spark_model(req_model) {
    let cfg = crate::spark_sidecar::SparkConfig::from_env();
    let (status, body) = crate::spark_sidecar::forward_chat(&cfg, req).await;
    if status != 200 {
      let _ = write_http_response(stream, status_line_for(status), &body.to_string()).await;
      return Ok(());
    }
    let chunk_id = format!("chatcmpl-diehao-{}", uuid::Uuid::new_v4().simple());
    let choice = &body["choices"][0];
    let finish = choice["finish_reason"].as_str().unwrap_or("stop");
    let mut delta = json!({"role": "assistant"});
    if let Some(content) = choice["message"].get("content") {
      delta["content"] = content.clone();
    }
    if let Some(calls) = choice["message"].get("tool_calls") {
      delta["tool_calls"] = calls.clone();
    }
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream
      .write_all(sse_chunk(&chunk_id, req_model, delta, None).as_bytes())
      .await;
    let _ = stream
      .write_all(sse_chunk(&chunk_id, req_model, json!({}), Some(finish)).as_bytes())
      .await;
    let _ = stream.write_all(b"data: [DONE]\n\n").await;
    return Ok(());
  }
  let parsed = match parse_chat_request(req, header_session, header_request_id) {
    Ok(p) => p,
    Err(e) => {
      let _ = write_http_response(stream, status_line_for(e.status_code()), &e.to_openai_json().to_string()).await;
      return Ok(());
    }
  };
  let request_id = parsed
    .request_id
    .clone()
    .unwrap_or_else(|| uuid::Uuid::new_v4().hyphenated().to_string());
  let chunk_id = format!("chatcmpl-diehao-{}", uuid::Uuid::new_v4().simple());
  let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
  let opts = AskOptions {
    attachments: parsed.attachments.clone(),
    session: parsed.session.clone(),
    request_id: Some(request_id.clone()),
    event_tx: Some(tx),
  };
  let mgr2 = Arc::clone(mgr);
  let app2 = app.clone();
  let model2 = parsed.model.clone();
  let prompt2 = parsed.prompt.clone();
  let timeout2 = parsed.timeout;
  let task = tauri::async_runtime::spawn(async move {
    ask_account_ex(&mgr2, &app2, &model2, &prompt2, timeout2, opts).await
  });

  let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
  if stream.write_all(header.as_bytes()).await.is_err() {
    return Ok(());
  }
  let _ = stream
    .write_all(sse_chunk(&chunk_id, &parsed.model, json!({"role": "assistant", "content": ""}), None).as_bytes())
    .await;
  let _ = stream
    .write_all(
      format!(
        "event: diehao\ndata: {}\n\n",
        json!({"type": "queued", "requestId": request_id, "session": parsed.session, "taskUrl": format!("/v1/tasks/{request_id}")})
      )
      .as_bytes(),
    )
    .await;
  let _ = stream.flush().await;

  // arif9: heartbeat SSE tiap 10 detik selama akun berpikir.
  // Balasan Muse sehat 14-30 detik; tanpa byte apa pun klien
  // agent (Hermes/OpenBot) dan perantara (9Router) bisa menganggap
  // stream mati dan memutus di tengah. Komentar SSE ": ping"
  // diabaikan parser OpenAI.
  loop {
    let ev = match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
      Ok(Some(ev)) => ev,
      Ok(None) => break,
      Err(_) => {
        if stream.write_all(b": ping\n\n").await.is_err() {
          break;
        }
        let _ = stream.flush().await;
        continue;
      }
    };
    let ty = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let out = if ty == "delta" {
      let content = ev.get("content").and_then(|v| v.as_str()).unwrap_or("");
      sse_chunk(&chunk_id, &parsed.model, json!({"content": content}), None)
    } else {
      format!("event: diehao\ndata: {ev}\n\n")
    };
    if stream.write_all(out.as_bytes()).await.is_err() {
      break;
    }
    let _ = stream.flush().await;
  }

  match task.await {
    Ok(Ok(outcome)) => {
      let mut delta = json!({});
      if !outcome.media.is_empty() {
        delta = json!({"diehao_media": outcome.media});
      }
      let _ = stream
        .write_all(sse_chunk(&chunk_id, &outcome.model, delta, Some("stop")).as_bytes())
        .await;
    }
    Ok(Err(e)) => {
      let _ = stream
        .write_all(
          format!("event: diehao\ndata: {}\n\n", json!({"type": "error", "requestId": request_id, "error": e.message()})).as_bytes(),
        )
        .await;
      let _ = stream
        .write_all(sse_chunk(&chunk_id, &parsed.model, json!({}), Some("stop")).as_bytes())
        .await;
    }
    Err(_) => {}
  }
  let _ = stream.write_all(b"data: [DONE]\n\n").await;
  let _ = stream.flush().await;
  Ok(())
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
      vec!["muse-1", "muse-2", "gemini-1", "gemini-2", "m365-1", "claude-1"]
    );
    assert!(models[0].direct);
    assert_eq!(models[0].alias_model.as_deref(), Some("muse-utama"));
    assert!(models[2].alias_model.is_some());
    assert!(!models[2].direct && models[2].webview_chat && models[2].ready());
    assert!(!models[3].direct && models[3].webview_chat);
    // gemini-1, m365-1, claude-1 semua webview; muse tidak.
    let by_id = |id: &str| models.iter().find(|m| m.model == id).unwrap();
    assert!(by_id("m365-1").webview_chat && by_id("claude-1").webview_chat);
    assert!(!by_id("muse-1").webview_chat);
    assert_eq!(by_id("gemini-1").to_openai_json()["diehao"]["webviewChat"], true);
  }

  #[test]
  fn duplicate_alias_logged_out_never_takes_muse_1() {
    // Regresi live: muse-1 entri lama logged_out, muse-2 aktif,
    // alias sama. Routing harus memilih yang authenticated.
    let mut stale = account("muse", "ariefwork28");
    stale.auth_state = AuthState::LoggedOut;
    let active = account("muse", "ariefwork28");
    let active_uuid = active.uuid.clone();
    let models = build_gateway_models(&[stale, active], &[]);
    assert_eq!(models[0].model, "muse-1");
    assert_eq!(models[0].uuid, active_uuid);
    assert_eq!(models[0].auth_state, "authenticated");
    assert!(models[0].ready());
    assert_eq!(models[1].model, "muse-2");
    assert_eq!(models[1].auth_state, "logged_out");
    assert!(!models[1].ready());
    assert!(models[0].duplicate_alias && models[1].duplicate_alias);
    let action = models[1].action_needed().unwrap();
    assert!(action.contains("logged out") && action.contains("duplicate"));
    let j = models[1].to_openai_json();
    assert_eq!(j["diehao"]["duplicateAlias"], true);
    assert_eq!(j["diehao"]["ready"], false);
  }

  #[test]
  fn flatten_messages_sends_only_last_user_message() {
    // arif8: system prompt raksasa + riwayat dibuang, hanya user
    // terakhir (pola shim GPA-Multi, exact-reply terbukti).
    let huge_system = "aturan agent ".repeat(2000);
    let messages = vec![
      json!({"role": "system", "content": huge_system}),
      json!({"role": "user", "content": "pertanyaan lama"}),
      json!({"role": "assistant", "content": "jawaban lama"}),
      json!({"role": "user", "content": [{"type": "text", "text": "Balas persis: hermes-ok"}]}),
    ];
    let prompt = flatten_messages(&messages).unwrap();
    assert_eq!(prompt, "Balas persis: hermes-ok");
    assert!(flatten_messages(&[]).is_err());
    assert!(flatten_messages(&[json!({"role": "system", "content": "x"})]).is_err());
  }

  #[test]
  fn flatten_messages_keeps_tool_turn_after_last_user() {
    let messages = vec![
      json!({"role": "system", "content": "sys"}),
      json!({"role": "user", "content": "cek file"}),
      json!({"role": "assistant", "content": "memanggil tool"}),
      json!({"role": "tool", "content": "isi file: ok"}),
    ];
    let prompt = flatten_messages(&messages).unwrap();
    assert!(prompt.starts_with("cek file"));
    assert!(prompt.contains("[Hasil tool]\nisi file: ok"));
    assert!(!prompt.contains("sys"));
  }

  #[test]
  fn parse_chat_request_ignores_tools() {
    // arif9: Hermes mengirim definisi tools raksasa. Gateway tidak
    // boleh meneruskannya ke akun Muse; prompt harus persis pesan
    // user terakhir.
    let huge_tools: Vec<Value> = (0..80)
      .map(|i| {
        json!({"type": "function", "function": {
          "name": format!("tool_{i}"),
          "description": "deskripsi tool ".repeat(200),
          "parameters": {"type": "object", "properties": {}}
        }})
      })
      .collect();
    let req = json!({
      "model": "muse-1",
      "stream": true,
      "tools": huge_tools,
      "tool_choice": "auto",
      "response_format": {"type": "json_object"},
      "messages": [
        {"role": "system", "content": "aturan agent ".repeat(2000)},
        {"role": "user", "content": "Balas persis: hermes-ok"}
      ]
    });
    let parsed = parse_chat_request(&req, None, None).unwrap();
    assert_eq!(parsed.prompt, "Balas persis: hermes-ok");
    assert!(!parsed.prompt.contains("tool_"));
    assert_eq!(parsed.model, "muse-1");
  }

  #[test]
  fn cooldown_marks_account_unready_until_expiry() {
    let now = 1_000_000u64;
    assert_eq!(cooldown_remaining_ms(None, now), 0);
    assert_eq!(cooldown_remaining_ms(Some(now + 60_000), now), 60_000);
    assert_eq!(cooldown_remaining_ms(Some(now - 1), now), 0);
    mark_account_cooldown("muse", "uuid-cooldown-test");
    let until = cooldown_until("muse", "uuid-cooldown-test").unwrap();
    assert!(until > now_ms());
    let mut models = build_gateway_models(&[account("muse", "a")], &[]);
    models[0].cooldown_until_ms = Some(now_ms() + 60_000);
    assert!(models[0].cooling_down());
    assert!(!models[0].ready());
    models[0].cooldown_until_ms = Some(now_ms().saturating_sub(1));
    assert!(!models[0].cooling_down());
    assert!(models[0].ready());
    clear_account_cooldown("muse", "uuid-cooldown-test");
    assert!(cooldown_until("muse", "uuid-cooldown-test").is_none());
  }

  #[test]
  fn parse_attachments_image_file_audio_and_rejects_url() {
    let msgs = vec![json!({"role": "user", "content": [
      {"type": "text", "text": "lihat ini"},
      {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}},
      {"type": "file", "file": {"filename": "a.pdf", "file_data": "data:application/pdf;base64,JVBERi0="}},
      {"type": "input_audio", "input_audio": {"data": "QUJD", "format": "mp3"}},
    ]})];
    let atts = parse_attachments(&msgs).unwrap();
    assert_eq!(atts.len(), 3);
    assert_eq!(atts[0].mime_type, "image/png");
    assert_eq!(atts[0].name, "image-1.png");
    assert_eq!(atts[1].name, "a.pdf");
    assert_eq!(atts[2].mime_type, "audio/mp3");
    let bad = vec![json!({"role": "user", "content": [
      {"type": "image_url", "image_url": {"url": "https://example.com/x.png"}}
    ]})];
    assert!(parse_attachments(&bad).is_err());
  }

  #[test]
  fn delta_and_status_and_sse_chunk() {
    assert_eq!(text_delta("hal", "halo"), "o");
    assert_eq!(text_delta("halo", "halo"), "");
    assert_eq!(text_delta("halo", "baru"), "baru");
    assert_eq!(status_kind(&GroupReplyStatus::Queued, None), "queued");
    assert_eq!(status_kind(&GroupReplyStatus::Streaming, Some("tool: bash")), "tool");
    assert_eq!(status_kind(&GroupReplyStatus::WaitingApproval, None), "waiting_approval");
    let chunk = sse_chunk("chatcmpl-x", "muse-1", json!({"content": "hi"}), None);
    assert!(chunk.starts_with("data: {"));
    assert!(chunk.contains("chat.completion.chunk"));
    assert!(chunk.ends_with("\n\n"));
  }

  #[test]
  fn task_registry_events_and_approval_mapping() {
    register_task("req-test-1", "muse-1", Some("sesi-a".to_string()));
    record_task_event("req-test-1", "running", json!({"phase": "sending"}));
    let approval = json!({"options": [
      {"label": "Allow once", "decision": "allow_once", "destructive": false},
      {"label": "Deny", "decision": "deny", "destructive": false},
      {"label": "Delete", "decision": "allow_delete", "destructive": true},
    ]});
    update_task("req-test-1", |r| r.approval = Some(approval.clone()));
    record_task_event("req-test-1", "waiting_approval", json!({"approval": approval}));
    let st = task_status_json("req-test-1").unwrap();
    assert_eq!(st["status"], "waiting_approval");
    assert_eq!(st["session"], "sesi-a");
    assert!(st["events"].as_array().unwrap().len() >= 3);
    assert_eq!(map_approval_decision(&approval, "approve"), "allow_once");
    assert_eq!(map_approval_decision(&approval, "deny"), "deny");
    assert_eq!(map_approval_decision(&approval, "allow_delete"), "allow_delete");
  }

  #[test]
  fn upstream_chinese_errors_become_english_with_action() {
    // Fixture live 9Router: 502 {"message":"请先完成该..."}
    let (status, code, msg, action) =
      translate_upstream_error("请先完成该 Muse 账号的登录授权", "muse-1");
    assert_eq!(status, 409);
    assert_eq!(code, "account_not_authenticated");
    assert!(msg.contains("muse-1") && !contains_cjk(&msg));
    assert!(action.unwrap().contains("Diehao-Arif"));
    let (status, code, msg, _) = translate_upstream_error("额度已用尽", "muse-2");
    assert_eq!((status, code), (429, "quota_exhausted"));
    assert!(!contains_cjk(&msg));
    let (status, code, msg, _) = translate_upstream_error("某种未知错误发生了", "muse-1");
    assert_eq!((status, code), (502, "upstream_error"));
    assert!(!contains_cjk(&msg));
    let err = GatewayError::upstream("请先完成该 Muse 账号的登录授权", "muse-1");
    let j = err.to_openai_json();
    assert_eq!(j["error"]["code"], "account_not_authenticated");
    assert_eq!(j["error"]["diehao"]["httpStatus"], 409);
    assert!(!contains_cjk(&j.to_string()));
  }
}
