// Fork Arif: menu Proxy API (ProxyScrape free proxy list).
// Ambil daftar proxy dari API URL yang bisa diedit, tes koneksi,
// lalu Connect menerapkan proxy terpilih. Proxy gratis pihak ketiga
// bisa mengintip lalu lintas: hanya dipakai atas klik pengguna.
use serde::{Deserialize, Serialize};

pub const DEFAULT_PROXY_API_URL: &str = "https://api.proxyscrape.com/v4/free-proxy-list/get?request=display_proxies&proxy_format=protocolipport&format=text&country=sg";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyApiEntry {
  pub protocol: String,
  pub ip: String,
  pub port: u16,
  pub country: String,
  pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyApiListResult {
  pub entries: Vec<ProxyApiEntry>,
  pub fetched_at_ms: u64,
  pub source_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyApiTestResult {
  pub url: String,
  pub ok: bool,
  pub latency_ms: u64,
  pub exit_ip: Option<String>,
  pub exit_location: Option<String>,
  pub message: String,
}

fn now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0)
}

fn entry_from_url(raw: &str, country: &str) -> Option<ProxyApiEntry> {
  let parsed = url::Url::parse(raw.trim()).ok()?;
  let protocol = parsed.scheme().to_lowercase();
  if !["http", "https", "socks5", "socks4"].contains(&protocol.as_str()) {
    return None;
  }
  let ip = parsed.host_str()?.to_string();
  let port = parsed.port()?;
  Some(ProxyApiEntry {
    protocol,
    ip,
    port,
    country: country.to_uppercase(),
    url: raw.trim().to_string(),
  })
}

/// Parse daftar proxy: teks protocolipport per baris, atau JSON
/// (array string / array objek / objek {proxies:[...]}).
pub fn parse_proxy_list(body: &str, country: &str) -> Vec<ProxyApiEntry> {
  let trimmed = body.trim();
  let mut out: Vec<ProxyApiEntry> = Vec::new();
  let mut push = |e: ProxyApiEntry, out: &mut Vec<ProxyApiEntry>| {
    if !out.iter().any(|x| x.url == e.url) && out.len() < 500 {
      out.push(e);
    }
  };
  if trimmed.starts_with('[') || trimmed.starts_with('{') {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
      let items: Vec<serde_json::Value> = match &value {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Object(o) => o
          .get("proxies")
          .or_else(|| o.get("data"))
          .and_then(|v| v.as_array().cloned())
          .unwrap_or_default(),
        _ => Vec::new(),
      };
      for item in items {
        match item {
          serde_json::Value::String(s) => {
            if let Some(e) = entry_from_url(&s, country) {
              push(e, &mut out);
            }
          }
          serde_json::Value::Object(o) => {
            let ctry = o
              .get("country")
              .or_else(|| o.get("country_code"))
              .and_then(|v| v.as_str())
              .unwrap_or(country);
            if let Some(s) = o
              .get("proxy")
              .or_else(|| o.get("url"))
              .and_then(|v| v.as_str())
            {
              if let Some(e) = entry_from_url(s, ctry) {
                push(e, &mut out);
                continue;
              }
            }
            let protocol = o
              .get("protocol")
              .and_then(|v| v.as_str())
              .unwrap_or("http");
            let ip = o.get("ip").and_then(|v| v.as_str()).unwrap_or("");
            let port = o
              .get("port")
              .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
            if let Some(port) = port {
              if let Some(e) = entry_from_url(&format!("{protocol}://{ip}:{port}"), ctry) {
                push(e, &mut out);
              }
            }
          }
          _ => {}
        }
      }
      return out;
    }
  }
  for line in trimmed.lines() {
    let line = line.trim().trim_matches(',');
    if line.is_empty() {
      continue;
    }
    // Baris bisa "socks5://ip:port" atau "ip:port" (anggap http).
    let candidate = if line.contains("://") {
      line.to_string()
    } else {
      format!("http://{line}")
    };
    if let Some(e) = entry_from_url(&candidate, country) {
      push(e, &mut out);
    }
  }
  out
}

/// Ganti parameter country di URL API bila pengguna memilih negara;
/// kosong = hapus parameter (semua negara).
pub fn apply_country(api_url: &str, country: &str) -> String {
  let Ok(mut parsed) = url::Url::parse(api_url.trim()) else {
    return api_url.trim().to_string();
  };
  let pairs: Vec<(String, String)> = parsed
    .query_pairs()
    .filter(|(k, _)| k != "country")
    .map(|(k, v)| (k.into_owned(), v.into_owned()))
    .collect();
  {
    let mut q = parsed.query_pairs_mut();
    q.clear();
    for (k, v) in &pairs {
      q.append_pair(k, v);
    }
    let c = country.trim().to_lowercase();
    if !c.is_empty() {
      q.append_pair("country", &c);
    }
  }
  parsed.to_string()
}

pub async fn fetch_proxy_list(api_url: &str, country: &str) -> Result<ProxyApiListResult, String> {
  let raw_url = if api_url.trim().is_empty() {
    DEFAULT_PROXY_API_URL.to_string()
  } else {
    api_url.trim().to_string()
  };
  let final_url = apply_country(&raw_url, country);
  let parsed = url::Url::parse(&final_url).map_err(|_| "API URL proxy tidak valid".to_string())?;
  if parsed.scheme() != "https" && parsed.scheme() != "http" {
    return Err("API URL proxy harus http/https".to_string());
  }
  let client = crate::platform::new_reqwest_client_builder()
    .timeout(std::time::Duration::from_secs(20))
    .build()
    .map_err(|e| format!("gagal membuat klien HTTP: {e}"))?;
  let resp = client
    .get(parsed)
    .header("user-agent", "Diehao-Arif proxy-api")
    .send()
    .await
    .map_err(|e| format!("gagal mengambil daftar proxy: {e}"))?;
  let status = resp.status();
  if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
    return Err("API proxy rate-limit (429), tunggu sebentar lalu coba lagi".to_string());
  }
  if !status.is_success() {
    return Err(format!("API proxy menjawab HTTP {}", status.as_u16()));
  }
  let body = resp
    .text()
    .await
    .map_err(|e| format!("gagal membaca daftar proxy: {e}"))?;
  let entries = parse_proxy_list(&body, country);
  if entries.is_empty() {
    return Err("daftar proxy kosong atau format tidak dikenali".to_string());
  }
  Ok(ProxyApiListResult {
    entries,
    fetched_at_ms: now_ms(),
    source_url: final_url,
  })
}

pub async fn test_proxy_entry(proxy_url: &str) -> ProxyApiTestResult {
  let started = std::time::Instant::now();
  let (res, exit) = tokio::join!(
    crate::platform::test_account_proxy("https://muse.ai", proxy_url),
    crate::platform::probe_proxy_exit_ip(proxy_url)
  );
  match res {
    Ok(r) => ProxyApiTestResult {
      url: proxy_url.to_string(),
      ok: r.ok,
      latency_ms: if r.latency_ms > 0 {
        r.latency_ms
      } else {
        started.elapsed().as_millis() as u64
      },
      exit_ip: exit.as_ref().map(|(ip, _)| ip.clone()).or(r.exit_ip),
      exit_location: exit.and_then(|(_, loc)| loc).or(r.exit_location),
      message: r.message,
    },
    Err(e) => ProxyApiTestResult {
      url: proxy_url.to_string(),
      ok: false,
      latency_ms: started.elapsed().as_millis() as u64,
      exit_ip: None,
      exit_location: None,
      message: e,
    },
  }
}

/// Tes massal terbatas: maks 50 proxy, konkurensi 5.
pub async fn test_proxy_entries(proxy_urls: Vec<String>) -> Vec<ProxyApiTestResult> {
  let urls: Vec<String> = proxy_urls.into_iter().take(50).collect();
  let mut results = Vec::with_capacity(urls.len());
  for chunk in urls.chunks(5) {
    let futs: Vec<_> = chunk.iter().map(|u| test_proxy_entry(u)).collect();
    results.extend(futures_util::future::join_all(futs).await);
  }
  results
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_text_protocolipport() {
    let body = "socks5://43.156.199.142:1080\nhttp://47.237.107.41:443\n\nbukan-proxy\nsocks5://43.156.199.142:1080\n";
    let entries = parse_proxy_list(body, "sg");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].protocol, "socks5");
    assert_eq!(entries[0].port, 1080);
    assert_eq!(entries[0].country, "SG");
    assert_eq!(entries[1].protocol, "http");
  }

  #[test]
  fn parse_json_variants() {
    let arr = parse_proxy_list(r#"["socks5://1.2.3.4:1080"]"#, "sg");
    assert_eq!(arr.len(), 1);
    let obj = parse_proxy_list(
      r#"{"proxies":[{"protocol":"http","ip":"5.6.7.8","port":8080,"country":"id"}]}"#,
      "sg",
    );
    assert_eq!(obj.len(), 1);
    assert_eq!(obj[0].url, "http://5.6.7.8:8080");
    assert_eq!(obj[0].country, "ID");
  }

  #[test]
  fn country_param_replaced_or_removed() {
    let u = apply_country(DEFAULT_PROXY_API_URL, "id");
    assert!(u.contains("country=id") && !u.contains("country=sg"));
    let all = apply_country(DEFAULT_PROXY_API_URL, "");
    assert!(!all.contains("country="));
  }
}
