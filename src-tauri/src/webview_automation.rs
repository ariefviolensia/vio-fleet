// Fork Arif tahap 5: otomasi WebView akun custom-site
// (Gemini/M365/Claude). Bagian murni di sini: klasifikasi error
// terstruktur Inggris, keputusan sesi/chat-baru, dan ekstraksi
// teks balasan dari fixture DOM. Eksekusi DOM nyata memakai
// send/poll JS grup yang sudah terbukti di session_manager.

#[derive(Debug, Clone)]
pub struct WebviewChatFailure {
  pub status: u16,
  pub code: &'static str,
  pub message: String,
  pub action: Option<String>,
}

impl WebviewChatFailure {
  pub fn new(status: u16, code: &'static str, message: String, action: Option<String>) -> Self {
    Self { status, code, message, action }
  }
}

fn open_action(model: &str) -> Option<String> {
  Some(format!(
    "Open account {model} in Diehao-Arif, complete sign-in/verification there, then retry."
  ))
}

/// Slug layanan custom-site yang punya adapter WebView terpusat.
pub fn webview_chat_supported_slug(slug: &str) -> bool {
  matches!(slug, "gemini" | "m365" | "claude")
}

/// Petakan status hasil injeksi prompt (build_group_send_js) ke
/// error terstruktur. None = status tidak dikenal, perlakukan
/// sebagai upstream_error oleh pemanggil.
pub fn classify_send_status(status: &str, model: &str) -> Option<WebviewChatFailure> {
  let f = match status {
    "logged_out" | "needs_auth" => WebviewChatFailure::new(
      409,
      "account_not_authenticated",
      format!("Account {model} is not signed in in its web view, or sign-in expired."),
      open_action(model),
    ),
    "verification" | "captcha" => WebviewChatFailure::new(
      409,
      "verification_required",
      format!("Account {model} requires verification before it can reply."),
      open_action(model),
    ),
    "no_composer" => WebviewChatFailure::new(
      409,
      "composer_not_found",
      format!(
        "Account {model} web view has no chat composer right now (page may still be loading, signed out, or the site layout changed)."
      ),
      open_action(model),
    ),
    "page_error" => WebviewChatFailure::new(
      502,
      "webview_page_error",
      format!("Account {model} web view reported a page error."),
      open_action(model),
    ),
    _ => return None,
  };
  Some(f)
}

/// Petakan state poll balasan (build_group_poll_js) yang gagal.
pub fn classify_poll_state(state: &str, model: &str) -> Option<WebviewChatFailure> {
  let f = match state {
    "needs_auth" => WebviewChatFailure::new(
      409,
      "verification_required",
      format!("Account {model} is waiting for an authorization/verification confirmation in its web view."),
      open_action(model),
    ),
    "waiting_approval" => WebviewChatFailure::new(
      409,
      "waiting_approval",
      format!("Account {model} is waiting for approval in its web view."),
      open_action(model),
    ),
    "stalled_retry" => WebviewChatFailure::new(
      502,
      "webview_send_stalled",
      format!("Account {model} web view did not submit the prompt (send stalled)."),
      open_action(model),
    ),
    "error" => WebviewChatFailure::new(
      502,
      "upstream_error",
      format!("Account {model} failed to reply in its web view."),
      open_action(model),
    ),
    _ => return None,
  };
  Some(f)
}

/// Sesi per tugas: tanpa diehao_session tiap panggilan mulai chat
/// baru (prompt gateway sudah membawa konteks lengkap). Dengan
/// sesi, chat baru hanya saat sesi berganti untuk akun itu.
/// Batas jujur: satu webview per akun, jadi sesi lama tidak bisa
/// dilanjutkan sesudah sesi lain memakai akun yang sama; chat
/// baru dimulai lagi dan konteks sesi lama di situs hilang.
pub fn should_start_new_chat(previous_session: Option<&str>, session: Option<&str>) -> bool {
  match session {
    None => true,
    Some(s) => previous_session != Some(s),
  }
}

/// Ekstraksi teks balasan assistant terakhir dari fixture HTML.
/// Penanda kontainer per layanan (selaras assistant_message_selectors
/// di site_adapters): Gemini <model-response>, M365
/// data-role="assistant"/cib-message, Claude .font-claude-message.
/// Ini jalur uji fixture tanpa akun live; ekstraksi live tetap
/// oleh poll JS di halaman.
pub fn extract_last_assistant_text(html: &str) -> Option<String> {
  const MARKERS: &[&str] = &[
    "<model-response",
    "data-role=\"assistant\"",
    "data-message-author-role=\"assistant\"",
    "font-claude-message",
    "cib-message",
  ];
  let lower = html.to_ascii_lowercase();
  let mut best: Option<(usize, usize)> = None; // (start konten, marker idx)
  for (idx, marker) in MARKERS.iter().enumerate() {
    if let Some(pos) = lower.rfind(marker) {
      if best.map(|(p, _)| pos > p).unwrap_or(true) {
        best = Some((pos, idx));
      }
    }
  }
  let (pos, _) = best?;
  // Konten mulai sesudah '>' penutup tag pembuka penanda.
  let content_start = html[pos..].find('>').map(|i| pos + i + 1)?;
  let rest = &html[content_start..];
  // Berhenti di penanda assistant berikutnya / akhir kontainer
  // kasar: ambil sampai tag penutup blok terakhir yang masuk akal
  // dengan membuang semua tag; fixture memakai satu kontainer
  // per pesan sehingga sisa sesudah pesan terakhir hanya chrome.
  let text = strip_tags(rest);
  let text = text.trim().to_string();
  if text.is_empty() {
    None
  } else {
    Some(text)
  }
}

fn strip_tags(html: &str) -> String {
  let mut out = String::new();
  let mut in_tag = false;
  let mut chars = html.chars().peekable();
  while let Some(c) = chars.next() {
    match c {
      '<' => {
        in_tag = true;
        // Blok baru -> baris baru agar paragraf tidak menyatu.
        out.push('\n');
      }
      '>' => in_tag = false,
      '&' if !in_tag => {
        let mut ent = String::new();
        for n in chars.by_ref() {
          if n == ';' || ent.len() > 8 {
            break;
          }
          ent.push(n);
        }
        out.push_str(match ent.as_str() {
          "amp" => "&",
          "lt" => "<",
          "gt" => ">",
          "quot" => "\"",
          "#39" | "apos" => "'",
          "nbsp" => " ",
          _ => "",
        });
      }
      _ if !in_tag => out.push(c),
      _ => {}
    }
  }
  out
    .lines()
    .map(|l| l.trim())
    .filter(|l| !l.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn supported_slugs() {
    assert!(webview_chat_supported_slug("gemini"));
    assert!(webview_chat_supported_slug("m365"));
    assert!(webview_chat_supported_slug("claude"));
    assert!(!webview_chat_supported_slug("muse"));
    assert!(!webview_chat_supported_slug("custom"));
  }

  #[test]
  fn send_and_poll_errors_are_english_structured() {
    let f = classify_send_status("logged_out", "gemini-1").unwrap();
    assert_eq!((f.status, f.code), (409, "account_not_authenticated"));
    assert!(f.message.contains("gemini-1"));
    assert!(f.action.unwrap().contains("Diehao-Arif"));
    let f = classify_send_status("no_composer", "m365-1").unwrap();
    assert_eq!((f.status, f.code), (409, "composer_not_found"));
    let f = classify_poll_state("needs_auth", "claude-1").unwrap();
    assert_eq!((f.status, f.code), (409, "verification_required"));
    let f = classify_poll_state("waiting_approval", "gemini-1").unwrap();
    assert_eq!(f.code, "waiting_approval");
    assert!(classify_send_status("ok", "gemini-1").is_none());
    assert!(classify_poll_state("streaming", "gemini-1").is_none());
    assert!(classify_poll_state("done", "gemini-1").is_none());
  }

  #[test]
  fn session_new_chat_decision() {
    assert!(should_start_new_chat(None, None));
    assert!(should_start_new_chat(Some("a"), None));
    assert!(should_start_new_chat(None, Some("a")));
    assert!(!should_start_new_chat(Some("a"), Some("a")));
    assert!(should_start_new_chat(Some("a"), Some("b")));
  }

  #[test]
  fn fixture_gemini_extracts_last_model_response() {
    let html = r#"<div class="conversation">
      <user-query><p>halo</p></user-query>
      <model-response><message-content><p>Jawaban pertama.</p></message-content></model-response>
      <user-query><p>lagi</p></user-query>
      <model-response><message-content><p>Jawaban &amp; terakhir.</p><p>Baris dua.</p></message-content></model-response>
    </div>"#;
    // Ekstraktor fixture mengambil dari penanda terakhir; sisa
    // chrome sesudahnya tidak ada pada fixture ini.
    let text = extract_last_assistant_text(html).unwrap();
    assert!(text.contains("Jawaban & terakhir."));
    assert!(text.contains("Baris dua."));
    assert!(!text.contains("Jawaban pertama."));
  }

  #[test]
  fn fixture_m365_and_claude_extract() {
    let m365 = r#"<div data-role="user"><p>tanya</p></div>
      <div data-role="assistant"><p>Halo dari M365.</p></div>"#;
    assert_eq!(extract_last_assistant_text(m365).unwrap(), "Halo dari M365.");
    let claude = r#"<div class="font-claude-message"><p>Halo dari Claude.</p></div>"#;
    assert_eq!(extract_last_assistant_text(claude).unwrap(), "Halo dari Claude.");
    assert!(extract_last_assistant_text("<div>tidak ada balasan</div>").is_none());
  }
}
