//! AI Fleet fase 1: gerbang batch, Done hanya bukti, strip
//! kesehatan, tool dasar chat agent. Logika murni + probe lokal
//! timeout pendek. Tidak menyentuh gateway 19733/kontrak GPA.

use crate::storage::{FleetCardCategory, GroupTaskCard, GroupTaskCardStatus};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Batch berisiko berhenti menunggu satu klik izin Arif.
/// Kategori saja yang menentukan, bukan kata di brief.
pub fn batch_perlu_izin(cards: &[GroupTaskCard]) -> bool {
  cards.iter().any(|c| c.kategori.berisiko())
}

/// Terapkan keputusan Arif ke seluruh batch sekaligus.
pub fn terapkan_izin_batch(cards: &mut [GroupTaskCard], batch_id: &str, izinkan: bool) -> usize {
  let mut n = 0;
  for c in cards.iter_mut().filter(|c| c.batch_id == batch_id) {
    if c.kategori.berisiko() && c.status == GroupTaskCardStatus::MenungguIzin {
      c.status = if izinkan {
        GroupTaskCardStatus::Todo
      } else {
        GroupTaskCardStatus::Blocked
      };
      if !izinkan {
        c.last_error = Some("Batch ditolak Arif".into());
      }
      n += 1;
    }
  }
  n
}

/// Done hanya dengan deliverable/bukti. Tanpa bukti -> Err jujur.
pub fn tandai_done(card: &mut GroupTaskCard) -> Result<(), String> {
  let ada_bukti = !card.deliverables.is_empty()
    || card
      .laporan
      .as_ref()
      .map(|l| !l.bukti.trim().is_empty())
      .unwrap_or(false);
  if !ada_bukti {
    card.status = GroupTaskCardStatus::Blocked;
    card.last_error = Some("Tanpa deliverable/bukti, tidak bisa Done".into());
    return Err("tanpa_bukti".into());
  }
  card.status = GroupTaskCardStatus::Done;
  card.last_error = None;
  Ok(())
}

/// Kartu siap jalan: Todo, dependensi Done, bukan menunggu izin.
pub fn kartu_siap(card: &GroupTaskCard, semua: &[GroupTaskCard]) -> bool {
  card.status == GroupTaskCardStatus::Todo
    && card.depends_on.iter().all(|id| {
      semua
        .iter()
        .find(|c| &c.id == id)
        .map(|c| c.status == GroupTaskCardStatus::Done)
        .unwrap_or(false)
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthItem {
  pub nama: String,
  pub hidup: bool,
  pub sebab: String,
  pub ms: u64,
}

fn probe_tcp(nama: &str, addr: &str) -> HealthItem {
  let t = Instant::now();
  let hidup = addr
    .to_socket_addrs()
    .ok()
    .and_then(|mut a| a.next())
    .map(|sa| TcpStream::connect_timeout(&sa, Duration::from_millis(600)).is_ok())
    .unwrap_or(false);
  HealthItem {
    nama: nama.into(),
    hidup,
    sebab: if hidup { "port listen".into() } else { format!("{addr} tidak menjawab") },
    ms: t.elapsed().as_millis() as u64,
  }
}

/// Strip kesehatan satu baris: layanan lokal ekosistem Arif.
#[tauri::command]
pub fn ai_fleet_health() -> Vec<HealthItem> {
  [
    ("Gateway AI Fleet", "127.0.0.1:19733"),
    ("Magpie", "127.0.0.1:3425"),
    ("9Router", "127.0.0.1:20128"),
    ("Hermes", "127.0.0.1:8642"),
    ("GPA", "127.0.0.1:8769"),
  ]
  .iter()
  .map(|(n, a)| probe_tcp(n, a))
  .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolEvidence {
  pub tool: String,
  pub target: String,
  pub ok: bool,
  pub exit_code: i32,
  pub hasil: String,
}

/// Tool dasar chat agent fase 1: baca_file (maks 64KB) dan
/// cek_layanan. Hasil selalu berupa bukti terstruktur.
#[tauri::command]
pub fn ai_fleet_agent_tool(tool: String, target: String) -> ToolEvidence {
  match tool.as_str() {
    "baca_file" => match std::fs::File::open(&target) {
      Ok(mut f) => {
        let mut buf = Vec::new();
        let _ = f.by_ref().take(65_536).read_to_end(&mut buf);
        ToolEvidence {
          tool,
          target,
          ok: true,
          exit_code: 0,
          hasil: String::from_utf8_lossy(&buf).chars().take(2000).collect(),
        }
      }
      Err(e) => ToolEvidence { tool, target, ok: false, exit_code: 1, hasil: e.to_string() },
    },
    "cek_layanan" => {
      let h = probe_tcp("layanan", &target);
      ToolEvidence {
        tool,
        target,
        ok: h.hidup,
        exit_code: if h.hidup { 0 } else { 1 },
        hasil: format!("{} ({} ms)", h.sebab, h.ms),
      }
    }
    _ => ToolEvidence {
      tool,
      target,
      ok: false,
      exit_code: 2,
      hasil: "tool tidak dikenal fase 1".into(),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::storage::{FleetCardReport, TaskDeliverable};

  fn kartu(kategori: FleetCardCategory, brief: &str) -> GroupTaskCard {
    serde_json::from_value(serde_json::json!({
      "id": "k1", "title": "t", "status": "menunggu_izin",
      "currentOwnerName": "", "stepLabel": "", "hopCount": 0,
      "createdAtMs": 0, "updatedAtMs": 0,
      "brief": brief, "batchId": "b1",
      "kategori": serde_json::to_value(kategori).unwrap()
    }))
    .unwrap()
  }

  #[test]
  fn kata_hapus_di_brief_tidak_memicu_gerbang() {
    assert!(!batch_perlu_izin(&[kartu(FleetCardCategory::Biasa, "jangan hapus data")]));
    assert!(batch_perlu_izin(&[kartu(FleetCardCategory::Publish, "biasa saja")]));
  }

  #[test]
  fn izin_batch_satu_klik() {
    let mut v = vec![kartu(FleetCardCategory::Publish, "")];
    assert_eq!(terapkan_izin_batch(&mut v, "b1", true), 1);
    assert_eq!(v[0].status, GroupTaskCardStatus::Todo);
  }

  #[test]
  fn done_tanpa_bukti_ditolak() {
    let mut c = kartu(FleetCardCategory::Biasa, "");
    assert!(tandai_done(&mut c).is_err());
    c.laporan = Some(FleetCardReport { bukti: "file x hash y".into(), ..Default::default() });
    assert!(tandai_done(&mut c).is_ok());
    let mut c2 = kartu(FleetCardCategory::Biasa, "");
    c2.deliverables.push(TaskDeliverable {
      id: "d".into(), kind: "file".into(), label: "x".into(),
      path_or_url: "C:/x".into(), from_member: None,
      from_name: "".into(), created_at_ms: 0,
    });
    assert!(tandai_done(&mut c2).is_ok());
  }

  #[test]
  fn data_lama_tetap_terbaca() {
    let c: GroupTaskCard = serde_json::from_str(
      r#"{"id":"a","title":"t","status":"done","currentOwnerName":"","stepLabel":"","hopCount":0,"createdAtMs":0,"updatedAtMs":0}"#,
    )
    .unwrap();
    assert_eq!(c.kategori, FleetCardCategory::Biasa);
    assert!(c.batch_id.is_empty());
  }
}
