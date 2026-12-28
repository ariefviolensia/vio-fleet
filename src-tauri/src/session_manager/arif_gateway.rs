use super::*;

// Fork Arif: gateway akun, inject/patch 9Router, Magpie, Proxy API,
// dan chat WebView akun custom-site. Dipindah dari session_manager.rs
// lama saat merge upstream v0.8.0 (modul dipecah upstream).
impl SessionManager {
  #[cfg(desktop)]
  pub fn get_account_gateway_status(&self) -> crate::storage::AccountGatewayStatus {
    self.account_gateway.status()
  }

  #[cfg(desktop)]
  pub async fn update_account_gateway_server(
    self: &Arc<Self>,
    app: &AppHandle,
    enabled: bool,
    port: u16,
    regenerate_token: bool,
  ) -> Result<(ManagerSnapshot, crate::storage::AccountGatewayStatus), String> {
    if port < 1024 {
      return Err("端口号须在 1024 ~ 65535 之间".to_string());
    }
    let (next_cfg, snap) = {
      let mut locked = self.inner.lock().await;
      let mut cfg = locked.store.settings.account_gateway.clone();
      cfg.enabled = enabled;
      cfg.port = port;
      if regenerate_token || cfg.token.trim().is_empty() {
        cfg.token = crate::browser_bridge::generate_bridge_token();
      }
      locked.store.settings.account_gateway = cfg.clone();
      locked.persist_metadata()?;
      self.mark_store_dirty();
      let snap = Self::snapshot_from_locked(&locked);
      (cfg, snap)
    };
    self.emit_snapshot(app, &snap);
    self
      .account_gateway
      .sync_with_config(Arc::clone(self), app.clone(), next_cfg)
      .await;
    Ok((snap, self.account_gateway.status()))
  }

  // Fork Arif tahap 2: suntik/patch 9Router.
  #[cfg(desktop)]
  async fn router_health_and_cfg(
    &self,
  ) -> (Vec<crate::router_inject::AccountHealth>, crate::storage::AccountGatewayConfig) {
    let snap = self.get_snapshot().await;
    let now = crate::router_inject::now_ms();
    // list_gateway_models mengisi last_direct_ok + last_error;
    // hanya model numerik (muse-1, gemini-1, m365-1, claude-1),
    // model alias tidak masuk combo.
    let health = crate::account_gateway::list_gateway_models(self)
      .await
      .into_iter()
      .filter(|m| {
        m.model.rsplit_once('-').is_some_and(|(slug, n)| {
          matches!(slug, "muse" | "gemini" | "m365" | "claude")
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
        })
      })
      .map(|m| {
        let mut h = crate::router_inject::AccountHealth {
          model: m.model.clone(),
          alias: m.alias.clone(),
          auth_state: m.auth_state.clone(),
          quota_percent: m.quota_percent,
          quota_text: m.quota_text.clone(),
          last_direct_ok_ms: m.last_direct_ok_ms,
          last_error: m.last_error.clone(),
          ready: m.ready(),
          score: 0,
          reason: String::new(),
        };
        h.score = crate::router_inject::health_score(&h, now);
        h.reason = crate::router_inject::health_reason(&h);
        h
      })
      .collect();
    (health, snap.settings.account_gateway.clone())
  }

  #[cfg(desktop)]
  pub async fn get_router_inject_status(
    &self,
  ) -> crate::router_inject::RouterInjectStatus {
    let (health, cfg) = self.router_health_and_cfg().await;
    crate::router_inject::status(&health, cfg.auto_inject_9router, cfg.last_inject_9router_at)
  }

  #[cfg(desktop)]
  pub async fn inject_9router(
    self: &Arc<Self>,
    app: &AppHandle,
  ) -> Result<crate::router_inject::RouterActionResult, String> {
    let (health, cfg) = self.router_health_and_cfg().await;
    let include_spark = crate::spark_sidecar::SparkConfig::from_env().configured();
    let mut notes =
      crate::router_inject::inject(&health, cfg.port, &cfg.token, include_spark)?;
    // Expose katalog Magpie otomatis sesudah inject, hanya bila
    // Magpie terdeteksi dan 9router/muse-auto belum ada di
    // katalognya. Gagal expose tidak menggagalkan inject.
    {
      let status = self.get_router_inject_status().await;
      if status.magpie.detected && !status.magpie.muse_auto_in_catalog {
        let mut models: Vec<String> =
          status.combos.iter().map(|c| c.name.clone()).collect();
        models.extend(status.models.iter().cloned());
        if include_spark {
          models.push(format!(
            "{}/spark-auto",
            crate::router_inject::ROUTER_PREFIX
          ));
        }
        match crate::router_inject::expose_magpie(&models) {
          Ok(mut n) => notes.append(&mut n),
          Err(e) => notes.push(format!("auto-expose Magpie gagal: {e}")),
        }
      }
    }
    let stamp = crate::router_inject::inject_stamp();
    {
      let mut locked = self.inner.lock().await;
      locked.store.settings.account_gateway.last_inject_9router_at = Some(stamp);
      locked.persist_metadata()?;
      self.mark_store_dirty();
    }
    self.emit_current_snapshot(app).await;
    Ok(crate::router_inject::RouterActionResult {
      ok: true,
      action: "inject".to_string(),
      notes,
      status: self.get_router_inject_status().await,
    })
  }

  #[cfg(desktop)]
  pub async fn patch_9router(
    self: &Arc<Self>,
    app: &AppHandle,
  ) -> Result<crate::router_inject::RouterActionResult, String> {
    // Patch sesudah 9Router update: suntik ulang provider/combo
    // (update bisa menimpanya) + patch cookie __Host-* Muse Web.
    let mut notes = Vec::new();
    match self.inject_9router(app).await {
      Ok(res) => notes.extend(res.notes),
      Err(e) => notes.push(format!("suntik ulang dilewati: {e}")),
    }
    match crate::router_inject::patch_cookie() {
      Ok(mut n) => notes.append(&mut n),
      Err(e) => notes.push(format!("patch cookie: {e}")),
    }
    let stamp = crate::router_inject::inject_stamp();
    {
      let mut locked = self.inner.lock().await;
      locked.store.settings.account_gateway.last_patch_9router_at = Some(stamp);
      locked.persist_metadata()?;
      self.mark_store_dirty();
    }
    self.emit_current_snapshot(app).await;
    Ok(crate::router_inject::RouterActionResult {
      ok: true,
      action: "patch".to_string(),
      notes,
      status: self.get_router_inject_status().await,
    })
  }

  #[cfg(desktop)]
  pub async fn set_auto_inject_9router(
    &self,
    enabled: bool,
  ) -> Result<crate::router_inject::RouterInjectStatus, String> {
    {
      let mut locked = self.inner.lock().await;
      locked.store.settings.account_gateway.auto_inject_9router = enabled;
      locked.persist_metadata()?;
      self.mark_store_dirty();
    }
    Ok(self.get_router_inject_status().await)
  }

  #[cfg(desktop)]
  pub async fn expose_magpie_catalog(
    &self,
  ) -> Result<crate::router_inject::RouterActionResult, String> {
    // Tahap 7: daftarkan combo + model diehao siap ke katalog
    // Magpie lewat CLI resminya (backup config dulu di dalam).
    let status = self.get_router_inject_status().await;
    let mut models: Vec<String> = status.combos.iter().map(|c| c.name.clone()).collect();
    models.extend(status.models.iter().cloned());
    let notes = crate::router_inject::expose_magpie(&models)?;
    Ok(crate::router_inject::RouterActionResult {
      ok: true,
      action: "magpie-expose".to_string(),
      notes,
      status: self.get_router_inject_status().await,
    })
  }

  // Fork Arif: Connect proxy dari menu Proxy API. Proxy terpilih
  // disimpan ke pool "ProxyScrape" dan diterapkan ke akun aktif
  // (bila ada) sebagai proxy khusus akun, relay dimatikan.
  pub async fn connect_proxy_api_entry(
    &self,
    raw_proxy_url: &str,
  ) -> Result<serde_json::Value, String> {
    let parsed = platform::parse_account_proxy(raw_proxy_url)?
      .ok_or_else(|| "alamat proxy kosong".to_string())?;
    let proxy_url = platform::format_account_proxy(&parsed);
    let exit = platform::probe_proxy_exit_ip(&proxy_url).await;
    let mut locked = self.inner.lock().await;
    // Upsert pool ProxyScrape.
    if let Some(pool) = locked
      .store
      .proxy_pools
      .iter_mut()
      .find(|pl| pl.name == "ProxyScrape")
    {
      if !pool.proxies.iter().any(|x| x == &proxy_url) {
        pool.proxies.push(proxy_url.clone());
      }
      pool.updated_at_ms = now_ms();
    } else {
      locked.store.proxy_pools.push(ProxyPool {
        id: uuid::Uuid::new_v4().hyphenated().to_string(),
        name: "ProxyScrape".to_string(),
        proxies: vec![proxy_url.clone()],
        timezone: None,
        subscription_url: None,
        node_filter: None,
        subscription_nodes: Vec::new(),
        subscription_updated_at_ms: None,
        bypass_tun: true,
        dynamic_rotating: false,
        updated_at_ms: now_ms(),
      });
    }
    // Terapkan ke akun aktif.
    let active_key = locked
      .active_slot
      .as_ref()
      .map(|slot| slot.account_key.clone());
    let mut applied_to: Option<String> = None;
    if let Some(key) = active_key {
      if let Some(acc) = locked
        .store
        .accounts
        .iter_mut()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
      {
        acc.proxy_url = Some(proxy_url.clone());
        acc.proxy_pool_id = None;
        acc.proxy_pool_node_id = None;
        acc.proxy_via_relay = false;
        applied_to = Some(format!("{} ({})", acc.alias, key.provider_id.as_str()));
      }
    }
    locked.persist_metadata()?;
    self.mark_store_dirty();
    crate::protocol_client::evict_protocol_http_client(Some(&parsed));
    Ok(serde_json::json!({
      "proxyUrl": proxy_url,
      "poolName": "ProxyScrape",
      "appliedTo": applied_to,
      "exitIp": exit.as_ref().map(|(ip, _)| ip.clone()),
      "exitLocation": exit.and_then(|(_, loc)| loc),
      "message": if applied_to.is_some() {
        "Proxy tersambung ke akun aktif dan disimpan ke pool ProxyScrape. Muat ulang akun agar sesi memakai proxy baru."
      } else {
        "Proxy disimpan ke pool ProxyScrape. Belum ada akun aktif, pilih proxy ini saat tambah/edit akun."
      }
    }))
  }

  /// Tahap 5 (fork Arif): chat akun custom-site (Gemini/M365/
  /// Claude) lewat WebView akunnya sendiri. Memakai mekanisme
  /// grup yang terbukti: ensure webview siap (prewarm), adapter
  /// selektor per host, injeksi prompt ke composer, poll DOM
  /// balasan sampai done/timeout. on_text menerima teks penuh
  /// terbaru tiap tumbuh (gateway mengubahnya jadi delta SSE).
  /// Tidak membaca/mengirim cookie atau token akun.
  #[cfg(desktop)]
  #[allow(clippy::too_many_arguments)]
  pub async fn ask_webview_account(
    self: &Arc<Self>,
    app: &AppHandle,
    provider_id: &str,
    uuid: &str,
    model: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    start_new_chat: bool,
    timeout_secs: u64,
    job_id: &str,
    on_text: &mut (dyn FnMut(&str) + Send),
  ) -> Result<(String, Vec<GroupMediaAttachment>), crate::webview_automation::WebviewChatFailure>
  {
    use crate::webview_automation::{classify_poll_state, classify_send_status, WebviewChatFailure};
    let fail = |status: u16, code: &'static str, message: String| {
      WebviewChatFailure::new(
        status,
        code,
        message,
        Some(format!(
          "Open account {model} in Diehao-Arif, check its web view, then retry."
        )),
      )
    };
    let Some(pid) = ProviderId::parse(provider_id) else {
      return Err(fail(404, "model_not_found", format!("Account {model} not found.")));
    };
    let key = AccountKey { provider_id: pid, uuid: uuid.to_string() };
    let (wv, _vid) = self
      .ensure_group_member_webview_ready(app, &key)
      .await
      .map_err(|e| {
        if e.contains("未登录") || e.contains("登录") {
          fail(
            409,
            "account_not_authenticated",
            format!("Account {model} is not signed in in its web view."),
          )
        } else {
          fail(
            503,
            "webview_unavailable",
            format!("Account {model} web view could not be opened or did not finish loading."),
          )
        }
      })?;
    Self::wake_and_settle_group_webview(&wv).await;
    let adapter = {
      let locked = self.inner.lock().await;
      let host = wv
        .url()
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default();
      site_adapters::resolve_adapter_for_host(&locked.app_data_dir, &host)
    };
    if start_new_chat {
      let clicked = if adapter.new_chat_selectors.is_empty() {
        false
      } else {
        Self::eval_json_callback(&wv, &build_new_chat_click_js(&adapter))
          .await
          .and_then(|v| v.get("clicked").and_then(|b| b.as_bool()))
          .unwrap_or(false)
      };
      if clicked {
        Self::wait_webview_settled(&wv, 14).await;
      } else if let Some(new_url) = adapter
        .new_chat_url
        .as_deref()
        .and_then(|u| Url::parse(u).ok())
      {
        let cur = wv.url().ok();
        let already = cur
          .as_ref()
          .map(|u| Self::normalize_url_for_thread(u) == Self::normalize_url_for_thread(&new_url))
          .unwrap_or(false);
        if !already && wv.navigate(new_url).is_ok() {
          Self::wait_webview_settled(&wv, 20).await;
        }
      }
      Self::wake_and_settle_group_webview(&wv).await;
    }
    if !attachments.is_empty()
      && !Self::try_attach_binary_files_in_webview(&wv, &adapter, attachments).await
    {
      return Err(fail(
        502,
        "attachment_failed",
        format!("Account {model} web view did not accept the attachment(s)."),
      ));
    }
    // Injeksi prompt; no_composer diulang sebentar (halaman
    // mungkin masih render sesudah chat baru).
    let send_js = build_group_send_js(&adapter, job_id, prompt);
    let mut send_failure: Option<WebviewChatFailure> = None;
    let mut sent = false;
    for attempt in 0..16 {
      match Self::eval_json_callback(&wv, &send_js).await {
        Some(res) => {
          if res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            sent = true;
            break;
          }
          let status = res.get("status").and_then(|v| v.as_str()).unwrap_or("error");
          if status == "no_composer" && attempt < 15 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            continue;
          }
          send_failure = Some(classify_send_status(status, model).unwrap_or_else(|| {
            fail(
              502,
              "upstream_error",
              format!("Account {model} web view rejected the prompt."),
            )
          }));
          break;
        }
        None => {
          if attempt == 15 {
            send_failure = Some(fail(
              503,
              "webview_unavailable",
              format!("Account {model} web view did not respond to prompt injection."),
            ));
          }
          tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
      }
    }
    if !sent {
      return Err(send_failure.unwrap_or_else(|| {
        fail(502, "upstream_error", format!("Account {model} failed to send."))
      }));
    }
    // Poll balasan DOM sampai done / error terklasifikasi /
    // timeout. Teks tumbuh diteruskan untuk streaming delta.
    let poll_js = build_group_poll_js(&adapter, job_id);
    let deadline =
      tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_secs.clamp(10, 900));
    let mut last_text = String::new();
    let mut eval_misses = 0usize;
    loop {
      if tokio::time::Instant::now() >= deadline {
        return Err(WebviewChatFailure::new(
          504,
          "upstream_timeout",
          format!("Account {model} did not finish within {timeout_secs} seconds."),
          Some("Retry, or check the account web view in Diehao-Arif.".to_string()),
        ));
      }
      tokio::time::sleep(std::time::Duration::from_millis(450)).await;
      let res = match Self::eval_json_callback(&wv, &poll_js).await {
        Some(v) => {
          eval_misses = 0;
          v
        }
        None => {
          eval_misses += 1;
          if eval_misses >= 8 {
            return Err(fail(
              503,
              "webview_unavailable",
              format!("Account {model} web view closed or stopped responding while replying."),
            ));
          }
          continue;
        }
      };
      let state = res.get("state").and_then(|v| v.as_str()).unwrap_or("streaming");
      let transient = res.get("transient").and_then(|v| v.as_bool()).unwrap_or(false);
      let raw = res.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
      let text = if transient {
        String::new()
      } else {
        Self::clean_extracted_reply_text(&raw)
      };
      if !text.is_empty() && text != last_text {
        last_text = text.clone();
        on_text(&last_text);
      }
      match state {
        "done" => {
          let final_text = if !text.is_empty() { text } else { last_text };
          if final_text.trim().is_empty() {
            return Err(fail(
              502,
              "empty_reply",
              format!("Account {model} finished without a readable reply."),
            ));
          }
          let media: Vec<GroupMediaAttachment> = res
            .get("media")
            .and_then(|v| v.as_array())
            .map(|arr| {
              arr
                .iter()
                .filter_map(|item| {
                  let url = item.get("url")?.as_str()?.trim();
                  if url.is_empty() {
                    return None;
                  }
                  let mime_type = item.get("mimeType").and_then(|v| v.as_str()).map(ToString::to_string);
                  let kind = crate::protocol_client::classify_media_kind(url, mime_type.as_deref(), None);
                  Some(GroupMediaAttachment {
                    kind: kind.to_string(),
                    url: url.to_string(),
                    mime_type,
                    name: item.get("name").and_then(|v| v.as_str()).map(ToString::to_string),
                    local_path: None,
                    text_preview: None,
                    size_bytes: None,
                    sync_blob_sha256: None,
                  })
                })
                .collect()
            })
            .unwrap_or_default();
          return Ok((final_text, media));
        }
        "streaming" => continue,
        other => {
          if let Some(f) = classify_poll_state(other, model) {
            return Err(f);
          }
        }
      }
    }
  }

}
