// Fork Arif stage 6 (arif6): Video Factory — production queue + Flow quota
// scheduler. Store lives in video-factory.json inside app_data_dir, fully
// separate from accounts.json; account credentials are never read here.
// Flow rendering itself stays manual (no automated render, no credit spend
// from this app): the queue only plans, assigns and exports packages.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VfSettings {
  pub lite_cost: u32,
  pub fast_cost: u32,
  pub default_daily_credits: u32,
  pub busy_start_hour: u32,
  pub busy_end_hour: u32,
  pub avoid_busy_for_free: bool,
}
impl Default for VfSettings {
  fn default() -> Self {
    Self { lite_cost: 10, fast_cost: 20, default_daily_credits: 50, busy_start_hour: 21, busy_end_hour: 24, avoid_busy_for_free: true }
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VfAccount {
  pub id: String,
  pub label: String,
  pub plan: String, // free | plus
  pub daily_credits: u32,
  pub monthly_bonus: u32,
  pub used_today: u32,
  pub usage_date: String,
}
impl Default for VfAccount {
  fn default() -> Self {
    Self { id: String::new(), label: String::new(), plan: "free".into(), daily_credits: 50, monthly_bonus: 0, used_today: 0, usage_date: String::new() }
  }
}
impl VfAccount {
  pub fn remaining(&self) -> u32 { self.daily_credits.saturating_sub(self.used_today) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VfClip {
  pub id: String,
  pub scene: String,
  pub prompt: String,
  pub duration_secs: u32,
  pub tier: String, // lite | fast
  pub account_id: Option<String>,
  pub previous_account_id: Option<String>,
  pub status: String, // queued|assigned|rendering|rendered|qc_pass|qc_fail|retake|done
  pub qc: String,     // pending|pass|fail
  pub retakes: u32,
  pub notes: String,
}
impl Default for VfClip {
  fn default() -> Self {
    Self { id: String::new(), scene: String::new(), prompt: String::new(), duration_secs: 8, tier: "lite".into(), account_id: None, previous_account_id: None, status: "queued".into(), qc: "pending".into(), retakes: 0, notes: String::new() }
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VfProject {
  pub id: String,
  pub title: String,
  pub idea: String,
  pub script: String,
  pub vo_notes: String,
  pub srt: String,
  pub edit_status: String,   // pending|editing|done
  pub upload_status: String, // pending|ready|uploaded_manual
  pub created_at: String,
  pub clips: Vec<VfClip>,
}
impl Default for VfProject {
  fn default() -> Self {
    Self { id: String::new(), title: String::new(), idea: String::new(), script: String::new(), vo_notes: String::new(), srt: String::new(), edit_status: "pending".into(), upload_status: "pending".into(), created_at: String::new(), clips: Vec::new() }
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VfStore {
  pub version: u32,
  pub settings: VfSettings,
  pub accounts: Vec<VfAccount>,
  pub projects: Vec<VfProject>,
}
impl Default for VfStore {
  fn default() -> Self { Self { version: 1, settings: VfSettings::default(), accounts: Vec::new(), projects: Vec::new() } }
}

pub fn store_path(app_data_dir: &Path) -> PathBuf { app_data_dir.join("video-factory.json") }

pub fn load_store(app_data_dir: &Path) -> VfStore {
  let path = store_path(app_data_dir);
  let Ok(raw) = std::fs::read_to_string(&path) else { return VfStore::default() };
  serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_store(app_data_dir: &Path, store: &VfStore) -> Result<(), String> {
  std::fs::create_dir_all(app_data_dir).map_err(|e| e.to_string())?;
  let path = store_path(app_data_dir);
  let tmp = path.with_extension("json.tmp");
  let raw = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
  std::fs::write(&tmp, raw).map_err(|e| e.to_string())?;
  std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn new_id(prefix: &str) -> String { format!("{prefix}-{}", uuid::Uuid::new_v4().simple()) }

pub fn clip_cost(settings: &VfSettings, tier: &str) -> u32 {
  if tier == "fast" { settings.fast_cost } else { settings.lite_cost }
}

/// Daily reset: credits do not roll over.
pub fn apply_daily_reset(store: &mut VfStore, today: &str) {
  for acc in &mut store.accounts {
    if acc.usage_date != today {
      acc.used_today = 0;
      acc.usage_date = today.to_string();
    }
  }
}

fn in_busy_window(settings: &VfSettings, hour: u32) -> bool {
  if settings.busy_start_hour <= settings.busy_end_hour {
    hour >= settings.busy_start_hour && hour < settings.busy_end_hour
  } else {
    hour >= settings.busy_start_hour || hour < settings.busy_end_hour
  }
}

/// Assign queued/retake clips to accounts with enough remaining credit.
/// Picks the account with the most remaining credit (spreads load), skips
/// free accounts during the busy window when configured, and never reuses
/// the previous account for a retake when another account can take it.
/// Credits are reserved (deducted) at assignment time.
pub fn assign_clips(store: &mut VfStore, today: &str, hour: u32) -> Vec<String> {
  apply_daily_reset(store, today);
  let settings = store.settings.clone();
  let busy = in_busy_window(&settings, hour);
  let mut log = Vec::new();
  let mut pending: Vec<(usize, usize)> = Vec::new();
  for (pi, p) in store.projects.iter().enumerate() {
    for (ci, c) in p.clips.iter().enumerate() {
      if c.status == "queued" || c.status == "retake" { pending.push((pi, ci)); }
    }
  }
  for (pi, ci) in pending {
    let (tier, prev, scene) = {
      let c = &store.projects[pi].clips[ci];
      (c.tier.clone(), c.previous_account_id.clone(), c.scene.clone())
    };
    let cost = clip_cost(&settings, &tier);
    let eligible = |acc: &VfAccount, exclude_prev: bool| {
      acc.remaining() >= cost
        && !(busy && settings.avoid_busy_for_free && acc.plan == "free")
        && !(exclude_prev && prev.as_deref() == Some(acc.id.as_str()))
    };
    let pick = store.accounts.iter().enumerate()
      .filter(|(_, a)| eligible(a, true))
      .max_by_key(|(_, a)| a.remaining())
      .map(|(i, _)| i)
      .or_else(|| store.accounts.iter().enumerate()
        .filter(|(_, a)| eligible(a, false))
        .max_by_key(|(_, a)| a.remaining())
        .map(|(i, _)| i));
    match pick {
      Some(ai) => {
        store.accounts[ai].used_today += cost;
        let acc_id = store.accounts[ai].id.clone();
        let label = store.accounts[ai].label.clone();
        let clip = &mut store.projects[pi].clips[ci];
        clip.account_id = Some(acc_id);
        clip.status = "assigned".into();
        log.push(format!("{scene}: assigned to {label} ({cost} credits reserved)"));
      }
      None => log.push(format!("{scene}: no account with {cost} credits available{}", if busy { " (busy window: free accounts skipped)" } else { "" })),
    }
  }
  log
}

const CLIP_TRANSITIONS: &[(&str, &[&str])] = &[
  ("queued", &["assigned", "retake"]),
  ("assigned", &["rendering", "queued", "retake"]),
  ("rendering", &["rendered", "retake", "queued"]),
  ("rendered", &["qc_pass", "qc_fail", "retake"]),
  ("qc_pass", &["done", "retake"]),
  ("qc_fail", &["retake"]),
  ("retake", &["assigned", "queued"]),
  ("done", &["retake"]),
];

pub fn valid_transition(from: &str, to: &str) -> bool {
  CLIP_TRANSITIONS.iter().any(|(f, tos)| *f == from && tos.contains(&to))
}

fn find_project<'a>(store: &'a mut VfStore, id: &str) -> Result<&'a mut VfProject, String> {
  store.projects.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("project not found: {id}"))
}

fn s(v: &Value, key: &str) -> String { v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string() }
fn u(v: &Value, key: &str, dflt: u32) -> u32 { v.get(key).and_then(|x| x.as_u64()).map(|n| n as u32).unwrap_or(dflt) }

/// Single mutation entry point shared by the Tauri command and MCP tools.
pub fn mutate(store: &mut VfStore, action: &str, payload: &Value) -> Result<Value, String> {
  match action {
    "add_project" => {
      let title = s(payload, "title");
      if title.is_empty() { return Err("title is required".into()); }
      let p = VfProject { id: new_id("proj"), title, idea: s(payload, "idea"), script: s(payload, "script"), vo_notes: s(payload, "voNotes"), srt: s(payload, "srt"), created_at: s(payload, "today"), ..Default::default() };
      let id = p.id.clone();
      store.projects.push(p);
      Ok(json!({ "projectId": id }))
    }
    "update_project" => {
      let p = find_project(store, &s(payload, "projectId"))?;
      for (key, field) in [("title", &mut p.title), ("idea", &mut p.idea), ("script", &mut p.script), ("voNotes", &mut p.vo_notes), ("srt", &mut p.srt), ("editStatus", &mut p.edit_status), ("uploadStatus", &mut p.upload_status)] {
        if let Some(v) = payload.get(key).and_then(|x| x.as_str()) { *field = v.to_string(); }
      }
      Ok(json!({ "ok": true }))
    }
    "delete_project" => {
      let id = s(payload, "projectId");
      store.projects.retain(|p| p.id != id);
      Ok(json!({ "ok": true }))
    }
    "add_clip" => {
      let tier: String = { let t = s(payload, "tier"); if t == "fast" { "fast".into() } else { "lite".into() } };
      let clip = VfClip { id: new_id("clip"), scene: s(payload, "scene"), prompt: s(payload, "prompt"), duration_secs: u(payload, "durationSecs", 8).clamp(1, 60), tier, notes: s(payload, "notes"), ..Default::default() };
      if clip.scene.is_empty() || clip.prompt.is_empty() { return Err("scene and prompt are required".into()); }
      let id = clip.id.clone();
      find_project(store, &s(payload, "projectId"))?.clips.push(clip);
      Ok(json!({ "clipId": id }))
    }
    "split_script" => {
      // One clip per non-empty script line: "Scene | Veo prompt" or plain line.
      let tier: String = { let t = s(payload, "tier"); if t == "fast" { "fast".into() } else { "lite".into() } };
      let lines: Vec<String> = s(payload, "script").lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
      if lines.is_empty() { return Err("script is empty".into()); }
      let p = find_project(store, &s(payload, "projectId"))?;
      let base = p.clips.len();
      for (i, line) in lines.iter().enumerate() {
        let (scene, prompt) = match line.split_once('|') {
          Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
          None => (format!("Scene {}", base + i + 1), line.clone()),
        };
        p.clips.push(VfClip { id: new_id("clip"), scene, prompt, tier: tier.clone(), ..Default::default() });
      }
      Ok(json!({ "added": lines.len() }))
    }
    "update_clip" => {
      let pid = s(payload, "projectId");
      let cid = s(payload, "clipId");
      let p = find_project(store, &pid)?;
      let clip = p.clips.iter_mut().find(|c| c.id == cid).ok_or_else(|| format!("clip not found: {cid}"))?;
      if let Some(to) = payload.get("status").and_then(|x| x.as_str()) {
        if to != clip.status {
          if !valid_transition(&clip.status, to) {
            return Err(format!("invalid clip transition {} -> {}", clip.status, to));
          }
          if to == "retake" {
            clip.previous_account_id = clip.account_id.take();
            clip.retakes += 1;
            clip.qc = "pending".into();
          }
          if to == "qc_pass" { clip.qc = "pass".into(); }
          if to == "qc_fail" { clip.qc = "fail".into(); }
          clip.status = to.to_string();
        }
      }
      if let Some(v) = payload.get("prompt").and_then(|x| x.as_str()) { clip.prompt = v.to_string(); }
      if let Some(v) = payload.get("notes").and_then(|x| x.as_str()) { clip.notes = v.to_string(); }
      if let Some(v) = payload.get("accountId").and_then(|x| x.as_str()) {
        clip.account_id = if v.is_empty() { None } else { Some(v.to_string()) };
      }
      Ok(json!({ "ok": true }))
    }
    "delete_clip" => {
      let cid = s(payload, "clipId");
      find_project(store, &s(payload, "projectId"))?.clips.retain(|c| c.id != cid);
      Ok(json!({ "ok": true }))
    }
    "upsert_account" => {
      let label = s(payload, "label");
      if label.is_empty() { return Err("label is required".into()); }
      let plan = { let p = s(payload, "plan"); if p == "plus" { "plus".into() } else { "free".into() } };
      let daily = u(payload, "dailyCredits", store.settings.default_daily_credits);
      let id = s(payload, "id");
      if let Some(acc) = store.accounts.iter_mut().find(|a| a.id == id && !id.is_empty()) {
        acc.label = label; acc.plan = plan; acc.daily_credits = daily;
        acc.monthly_bonus = u(payload, "monthlyBonus", acc.monthly_bonus);
        return Ok(json!({ "accountId": acc.id }));
      }
      let acc = VfAccount { id: new_id("flow"), label, plan: plan.clone(), daily_credits: daily, monthly_bonus: if plan == "plus" { 200 } else { 0 }, ..Default::default() };
      let id = acc.id.clone();
      store.accounts.push(acc);
      Ok(json!({ "accountId": id }))
    }
    "delete_account" => {
      let id = s(payload, "id");
      store.accounts.retain(|a| a.id != id);
      Ok(json!({ "ok": true }))
    }
    "set_used" => {
      let id = s(payload, "id");
      let today = s(payload, "today");
      let acc = store.accounts.iter_mut().find(|a| a.id == id).ok_or_else(|| format!("account not found: {id}"))?;
      acc.used_today = u(payload, "usedToday", 0).min(acc.daily_credits);
      if !today.is_empty() { acc.usage_date = today; }
      Ok(json!({ "ok": true }))
    }
    "update_settings" => {
      let st = &mut store.settings;
      st.lite_cost = u(payload, "liteCost", st.lite_cost);
      st.fast_cost = u(payload, "fastCost", st.fast_cost);
      st.default_daily_credits = u(payload, "defaultDailyCredits", st.default_daily_credits);
      st.busy_start_hour = u(payload, "busyStartHour", st.busy_start_hour).min(23);
      st.busy_end_hour = u(payload, "busyEndHour", st.busy_end_hour).min(24);
      if let Some(v) = payload.get("avoidBusyForFree").and_then(|x| x.as_bool()) { st.avoid_busy_for_free = v; }
      Ok(json!({ "ok": true }))
    }
    "assign" => {
      let today = s(payload, "today");
      let hour = u(payload, "hour", 12).min(23);
      let log = assign_clips(store, &today, hour);
      Ok(json!({ "log": log }))
    }
    other => Err(format!("unknown video factory action: {other}")),
  }
}

pub fn state_json(store: &VfStore, today: &str) -> Value {
  let mut view = store.clone();
  if !today.is_empty() { apply_daily_reset(&mut view, today); }
  serde_json::to_value(&view).unwrap_or_else(|_| json!({}))
}

/// Production package: Markdown brief + JSON + SRT + ffmpeg edit commands.
/// Commands are text only — nothing is executed here.
pub fn export_package(store: &VfStore, project_id: &str) -> Result<Value, String> {
  let p = store.projects.iter().find(|p| p.id == project_id).ok_or_else(|| format!("project not found: {project_id}"))?;
  let label_of = |id: &Option<String>| id.as_ref()
    .and_then(|id| store.accounts.iter().find(|a| &a.id == id))
    .map(|a| a.label.clone()).unwrap_or_else(|| "unassigned".into());
  let mut md = format!("# {} — production package\n\nIdea: {}\n\n## Script\n\n{}\n\n## Voice-over notes\n\n{}\n\n## Clips (Flow/Veo, visual only)\n", p.title, p.idea, p.script, p.vo_notes);
  let mut concat = String::new();
  for (i, c) in p.clips.iter().enumerate() {
    md.push_str(&format!("\n### {} — {} ({}s, Veo {}, status {}, QC {}, retakes {})\nAccount: {}\nPrompt: {}\n{}\n",
      i + 1, c.scene, c.duration_secs, c.tier, c.status, c.qc, c.retakes, label_of(&c.account_id), c.prompt,
      if c.notes.is_empty() { String::new() } else { format!("Notes: {}", c.notes) }));
    concat.push_str(&format!("file 'clip-{:02}.mp4'\n", i + 1));
  }
  md.push_str(&format!("\n## Edit / upload\n\nEdit: {} · Upload (manual): {}\n\nRender note: Flow/Veo generates visuals only; voice-over is recorded separately (own voice / ElevenLabs / CapCut TTS). Upload is manual — this app never publishes automatically.\n", p.edit_status, p.upload_status));
  let ffmpeg = format!(
    "# 1) Save rendered clips as clip-01.mp4, clip-02.mp4, ... next to this package.\n# 2) concat.txt contents:\n{concat}# 3) Join clips (stream copy; re-encode if codecs differ):\nffmpeg -f concat -safe 0 -i concat.txt -c copy joined.mp4\n# 4a) Soft subtitles:\nffmpeg -i joined.mp4 -i subtitles.srt -c copy -c:s mov_text final.mp4\n# 4b) Or burn subtitles in:\nffmpeg -i joined.mp4 -vf \"subtitles=subtitles.srt\" -c:a copy final-burned.mp4\n# 5) Verify:\nffprobe -hide_banner final.mp4\n");
  Ok(json!({
    "markdown": md,
    "json": serde_json::to_string_pretty(p).unwrap_or_default(),
    "srt": p.srt,
    "ffmpeg": ffmpeg,
    "concatList": concat,
  }))
}

/// Detect ffmpeg/ffprobe without running any edit.
pub fn ffmpeg_status() -> Value {
  let probe = |bin: &str| {
    std::process::Command::new(bin).arg("-version").output().ok()
      .filter(|o| o.status.success())
      .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
  };
  let ffmpeg = probe("ffmpeg");
  let ffprobe = probe("ffprobe");
  json!({
    "ffmpegAvailable": ffmpeg.is_some(),
    "ffmpegVersion": ffmpeg,
    "ffprobeAvailable": ffprobe.is_some(),
    "ffprobeVersion": ffprobe,
    "hint": "If missing, export the package and run the ffmpeg commands on a machine that has ffmpeg (or via GPA-Multi). This app does not install ffmpeg or run heavy edits.",
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn acc(id: &str, plan: &str, daily: u32, used: u32) -> VfAccount {
    VfAccount { id: id.into(), label: id.into(), plan: plan.into(), daily_credits: daily, used_today: used, usage_date: "2026-12-12".into(), ..Default::default() }
  }
  fn clip(scene: &str, tier: &str) -> VfClip {
    VfClip { id: format!("clip-{scene}"), scene: scene.into(), prompt: "p".into(), tier: tier.into(), ..Default::default() }
  }
  fn store_with(accounts: Vec<VfAccount>, clips: Vec<VfClip>) -> VfStore {
    VfStore { accounts, projects: vec![VfProject { id: "proj-1".into(), title: "T".into(), clips, ..Default::default() }], ..Default::default() }
  }

  #[test]
  fn assign_respects_quota_and_reserves_credits() {
    // 50 credits: five Lite (10) fit, the sixth does not.
    let mut st = store_with(vec![acc("a1", "free", 50, 0)], (1..=6).map(|i| clip(&format!("S{i}"), "lite")).collect());
    assign_clips(&mut st, "2026-12-12", 10);
    let assigned = st.projects[0].clips.iter().filter(|c| c.status == "assigned").count();
    assert_eq!(assigned, 5);
    assert_eq!(st.accounts[0].used_today, 50);
    assert_eq!(st.accounts[0].remaining(), 0);
  }

  #[test]
  fn assign_spreads_across_accounts_and_fast_cost() {
    let mut st = store_with(
      vec![acc("a1", "plus", 50, 0), acc("a2", "free", 50, 0)],
      vec![clip("S1", "fast"), clip("S2", "fast"), clip("S3", "fast")],
    );
    assign_clips(&mut st, "2026-12-12", 10);
    assert!(st.projects[0].clips.iter().all(|c| c.status == "assigned"));
    // Most-remaining-first spreads: 20+20 on one side max, total reserved 60.
    assert_eq!(st.accounts.iter().map(|a| a.used_today).sum::<u32>(), 60);
    assert!(st.accounts.iter().all(|a| a.used_today <= 40));
  }

  #[test]
  fn busy_window_skips_free_but_not_plus() {
    let mut st = store_with(
      vec![acc("free1", "free", 50, 0), acc("plus1", "plus", 50, 0)],
      vec![clip("S1", "lite"), clip("S2", "lite")],
    );
    assign_clips(&mut st, "2026-12-12", 22); // 21-24 busy
    assert!(st.projects[0].clips.iter().all(|c| c.account_id.as_deref() == Some("plus1")));
    assert_eq!(st.accounts[0].used_today, 0);
  }

  #[test]
  fn daily_reset_no_rollover() {
    let mut st = store_with(vec![acc("a1", "free", 50, 50)], vec![clip("S1", "lite")]);
    assign_clips(&mut st, "2026-12-13", 10); // next day
    assert_eq!(st.projects[0].clips[0].status, "assigned");
    assert_eq!(st.accounts[0].used_today, 10);
    assert_eq!(st.accounts[0].usage_date, "2026-12-13");
  }

  #[test]
  fn retake_goes_to_other_account() {
    let mut st = store_with(
      vec![acc("a1", "free", 50, 0), acc("a2", "free", 50, 0)],
      vec![clip("S1", "lite")],
    );
    assign_clips(&mut st, "2026-12-12", 10);
    let first = st.projects[0].clips[0].account_id.clone().unwrap();
    mutate(&mut st, "update_clip", &json!({"projectId":"proj-1","clipId":"clip-S1","status":"rendering"})).unwrap();
    mutate(&mut st, "update_clip", &json!({"projectId":"proj-1","clipId":"clip-S1","status":"rendered"})).unwrap();
    mutate(&mut st, "update_clip", &json!({"projectId":"proj-1","clipId":"clip-S1","status":"qc_fail"})).unwrap();
    mutate(&mut st, "update_clip", &json!({"projectId":"proj-1","clipId":"clip-S1","status":"retake"})).unwrap();
    assert_eq!(st.projects[0].clips[0].retakes, 1);
    assign_clips(&mut st, "2026-12-12", 10);
    let second = st.projects[0].clips[0].account_id.clone().unwrap();
    assert_ne!(first, second);
  }

  #[test]
  fn state_machine_rejects_illegal_transition() {
    assert!(valid_transition("queued", "assigned"));
    assert!(!valid_transition("queued", "done"));
    assert!(!valid_transition("qc_fail", "done"));
    let mut st = store_with(vec![], vec![clip("S1", "lite")]);
    let err = mutate(&mut st, "update_clip", &json!({"projectId":"proj-1","clipId":"clip-S1","status":"done"})).unwrap_err();
    assert!(err.contains("invalid clip transition"));
  }

  #[test]
  fn split_script_and_export_package() {
    let mut st = VfStore::default();
    mutate(&mut st, "add_project", &json!({"title":"W202 LPG","idea":"fuel test","script":"s","voNotes":"own voice","srt":"1\n00:00:00,000 --> 00:00:08,000\nHalo\n","today":"2026-12-12"})).unwrap();
    let pid = st.projects[0].id.clone();
    mutate(&mut st, "split_script", &json!({"projectId":pid,"script":"Opening | W202 driving at dawn\nplain line prompt","tier":"fast"})).unwrap();
    assert_eq!(st.projects[0].clips.len(), 2);
    assert_eq!(st.projects[0].clips[0].scene, "Opening");
    assert_eq!(st.projects[0].clips[0].tier, "fast");
    let pkg = export_package(&st, &pid).unwrap();
    assert!(pkg["markdown"].as_str().unwrap().contains("W202 driving at dawn"));
    assert!(pkg["ffmpeg"].as_str().unwrap().contains("ffmpeg -f concat"));
    assert!(pkg["srt"].as_str().unwrap().contains("Halo"));
  }

  #[test]
  fn store_roundtrip_separate_file() {
    let dir = std::env::temp_dir().join(format!("vf-test-{}", uuid::Uuid::new_v4().simple()));
    let mut st = VfStore::default();
    mutate(&mut st, "upsert_account", &json!({"label":"gemini-a","plan":"plus"})).unwrap();
    assert_eq!(st.accounts[0].monthly_bonus, 200);
    save_store(&dir, &st).unwrap();
    assert!(dir.join("video-factory.json").exists());
    assert!(!dir.join("accounts.json").exists());
    let loaded = load_store(&dir);
    assert_eq!(loaded.accounts[0].label, "gemini-a");
    let _ = std::fs::remove_dir_all(&dir);
  }
}
