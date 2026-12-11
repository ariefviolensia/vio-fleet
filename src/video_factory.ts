// Fork Arif stage 6 (arif6): Video Factory panel (English UI).
// Production queue + Flow quota scheduler. Rendering in Flow stays manual;
// this panel plans, assigns quota, tracks QC and exports packages.
import { invoke } from "@tauri-apps/api/core";
import { escapeHtml } from "./i18n";

interface VfAccount { id: string; label: string; plan: string; dailyCredits: number; monthlyBonus: number; usedToday: number; usageDate: string }
interface VfClip { id: string; scene: string; prompt: string; durationSecs: number; tier: string; accountId: string | null; status: string; qc: string; retakes: number; notes: string }
interface VfProject { id: string; title: string; idea: string; script: string; voNotes: string; srt: string; editStatus: string; uploadStatus: string; clips: VfClip[] }
interface VfState { settings: { liteCost: number; fastCost: number; defaultDailyCredits: number; busyStartHour: number; busyEndHour: number; avoidBusyForFree: boolean }; accounts: VfAccount[]; projects: VfProject[] }

let state: VfState | null = null;
let selectedProject = "";
let notice = "";

const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

async function mutate(action: string, payload: Record<string, unknown>): Promise<void> {
  const res = await invoke<{ result: Record<string, unknown>; state: VfState }>("vf_mutate", { action, payload, today: today() });
  state = res.state;
  const log = (res.result as { log?: string[] }).log;
  notice = log ? log.join("\n") : `${action} done`;
  renderPanel();
}

function accountLabel(id: string | null): string {
  return state?.accounts.find((a) => a.id === id)?.label ?? "unassigned";
}

function clipButtons(p: VfProject, c: VfClip): string {
  const btn = (status: string, label: string) =>
    `<button class="vf-btn" data-vf-clip="${p.id}|${c.id}|${status}">${label}</button>`;
  switch (c.status) {
    case "assigned": return btn("rendering", "Start render (manual in Flow)") + btn("retake", "Retake");
    case "rendering": return btn("rendered", "Rendered") + btn("retake", "Retake");
    case "rendered": return btn("qc_pass", "QC pass") + btn("qc_fail", "QC fail") + btn("retake", "Retake");
    case "qc_pass": return btn("done", "Done") + btn("retake", "Retake");
    case "qc_fail": return btn("retake", "Retake (other account)");
    default: return "";
  }
}

function renderPanel(): void {
  const root = document.getElementById("vf-panel");
  if (!root || !state) return;
  const s = state.settings;
  const project = state.projects.find((p) => p.id === selectedProject) ?? state.projects[0];
  if (project) selectedProject = project.id;
  root.innerHTML = `
  <div class="vf-head"><strong>Video Factory</strong><span>Flow quota queue · render stays manual in Flow · upload manual</span>
    <button class="vf-btn" id="vf-close">Close</button></div>
  ${notice ? `<pre class="vf-notice">${escapeHtml(notice)}</pre>` : ""}
  <section><h4>Flow accounts &amp; daily quota</h4>
    <div class="vf-row">${state.accounts.map((a) => `<span class="vf-pill">${escapeHtml(a.label)} (${a.plan}) ${a.dailyCredits - a.usedToday}/${a.dailyCredits} left${a.monthlyBonus ? ` · +${a.monthlyBonus}/mo` : ""}</span>`).join("") || "No accounts yet"}</div>
    <div class="vf-row"><input id="vf-acc-label" placeholder="Account label (e.g. gemini-1)">
      <select id="vf-acc-plan"><option value="free">free</option><option value="plus">plus</option></select>
      <input id="vf-acc-daily" type="number" value="${s.defaultDailyCredits}" title="Daily credits">
      <button class="vf-btn" id="vf-acc-add">Add account</button></div>
    <div class="vf-row"><span>Costs: Lite ${s.liteCost} · Fast ${s.fastCost} · busy window ${s.busyStartHour}:00-${s.busyEndHour}:00 (free skipped: ${s.avoidBusyForFree ? "yes" : "no"}) · credits reset daily, no rollover</span>
      <button class="vf-btn primary" id="vf-assign">Auto-assign queued clips</button>
      <button class="vf-btn" id="vf-ffmpeg">Check ffmpeg</button></div>
  </section>
  <section><h4>Projects</h4>
    <div class="vf-row">${state.projects.map((p) => `<button class="vf-btn ${p.id === selectedProject ? "primary" : ""}" data-vf-project="${p.id}">${escapeHtml(p.title)} (${p.clips.length} clips)</button>`).join("")}</div>
    <div class="vf-row"><input id="vf-proj-title" placeholder="Project title / topic"><input id="vf-proj-idea" placeholder="Idea">
      <button class="vf-btn" id="vf-proj-add">Add project</button></div>
  </section>
  ${project ? `<section><h4>${escapeHtml(project.title)}</h4>
    <label>Script<textarea id="vf-script" rows="4">${escapeHtml(project.script)}</textarea></label>
    <label>Voice-over notes (own voice / ElevenLabs / CapCut)<textarea id="vf-vo" rows="2">${escapeHtml(project.voNotes)}</textarea></label>
    <label>SRT<textarea id="vf-srt" rows="3">${escapeHtml(project.srt)}</textarea></label>
    <div class="vf-row"><button class="vf-btn" id="vf-proj-save">Save script / VO / SRT</button>
      <select id="vf-tier"><option value="lite">Veo Lite (${s.liteCost})</option><option value="fast">Veo Fast (${s.fastCost})</option></select>
      <button class="vf-btn" id="vf-split">Split script into clips (one line per scene, "Scene | prompt")</button></div>
    <div class="vf-row"><input id="vf-clip-scene" placeholder="Scene"><input id="vf-clip-prompt" placeholder="Veo prompt (visual only)" style="flex:1">
      <button class="vf-btn" id="vf-clip-add">Add clip</button></div>
    ${project.clips.map((c) => `<div class="vf-clip"><strong>${escapeHtml(c.scene)}</strong> · ${c.durationSecs}s · ${c.tier} · ${c.status} · QC ${c.qc} · retakes ${c.retakes} · ${escapeHtml(accountLabel(c.accountId))}<br><span>${escapeHtml(c.prompt)}</span><div class="vf-row">${clipButtons(project, c)}</div></div>`).join("") || "<p>No clips yet</p>"}
    <div class="vf-row"><label>Edit <select id="vf-edit"><option ${project.editStatus === "pending" ? "selected" : ""}>pending</option><option ${project.editStatus === "editing" ? "selected" : ""}>editing</option><option ${project.editStatus === "done" ? "selected" : ""}>done</option></select></label>
      <label>Upload (manual) <select id="vf-upload"><option ${project.uploadStatus === "pending" ? "selected" : ""}>pending</option><option ${project.uploadStatus === "ready" ? "selected" : ""}>ready</option><option value="uploaded_manual" ${project.uploadStatus === "uploaded_manual" ? "selected" : ""}>uploaded manually</option></select></label>
      <button class="vf-btn" id="vf-status-save">Save edit/upload status</button>
      <button class="vf-btn primary" id="vf-export">Export production package</button></div>
    <pre class="vf-notice" id="vf-export-out" style="display:none"></pre>
  </section>` : ""}`;

  const on = (id: string, fn: () => void) => document.getElementById(id)?.addEventListener("click", () => { void Promise.resolve(fn()).catch((e) => { notice = String(e); renderPanel(); }); });
  const val = (id: string) => (document.getElementById(id) as HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement | null)?.value ?? "";
  on("vf-close", () => { root.style.display = "none"; });
  on("vf-acc-add", () => mutate("upsert_account", { label: val("vf-acc-label"), plan: val("vf-acc-plan"), dailyCredits: Number(val("vf-acc-daily")) || s.defaultDailyCredits }));
  on("vf-assign", () => mutate("assign", { today: today(), hour: new Date().getHours() }));
  on("vf-ffmpeg", async () => {
    const r = await invoke<Record<string, unknown>>("vf_ffmpeg_status");
    notice = `ffmpeg: ${r.ffmpegAvailable ? r.ffmpegVersion : "not found"} · ffprobe: ${r.ffprobeAvailable ? r.ffprobeVersion : "not found"}\n${r.hint}`;
    renderPanel();
  });
  on("vf-proj-add", async () => { await mutate("add_project", { title: val("vf-proj-title"), idea: val("vf-proj-idea"), today: today() }); selectedProject = state?.projects[state.projects.length - 1]?.id ?? ""; renderPanel(); });
  document.querySelectorAll<HTMLButtonElement>("[data-vf-project]").forEach((b) => b.addEventListener("click", () => { selectedProject = b.dataset.vfProject ?? ""; renderPanel(); }));
  if (!project) return;
  on("vf-proj-save", () => mutate("update_project", { projectId: project.id, script: val("vf-script"), voNotes: val("vf-vo"), srt: val("vf-srt") }));
  on("vf-split", () => mutate("split_script", { projectId: project.id, script: val("vf-script"), tier: val("vf-tier") }));
  on("vf-clip-add", () => mutate("add_clip", { projectId: project.id, scene: val("vf-clip-scene"), prompt: val("vf-clip-prompt"), tier: val("vf-tier"), durationSecs: 8 }));
  on("vf-status-save", () => mutate("update_project", { projectId: project.id, editStatus: val("vf-edit"), uploadStatus: val("vf-upload") }));
  on("vf-export", async () => {
    const pkg = await invoke<{ markdown: string; srt: string; ffmpeg: string }>("vf_export", { projectId: project.id });
    const out = document.getElementById("vf-export-out");
    if (out) { out.style.display = "block"; out.textContent = `${pkg.markdown}\n--- subtitles.srt ---\n${pkg.srt}\n--- ffmpeg commands ---\n${pkg.ffmpeg}`; }
  });
  document.querySelectorAll<HTMLButtonElement>("[data-vf-clip]").forEach((b) => b.addEventListener("click", () => {
    const [pid, cid, status] = (b.dataset.vfClip ?? "").split("|");
    void mutate("update_clip", { projectId: pid, clipId: cid, status }).catch((e) => { notice = String(e); renderPanel(); });
  }));
}

export function initVideoFactory(): void {
  if (document.getElementById("vf-open")) return;
  const style = document.createElement("style");
  style.textContent = `#vf-open{position:fixed;left:12px;bottom:12px;z-index:9998}
  #vf-panel{position:fixed;inset:4% 6%;z-index:9999;overflow:auto;background:var(--bg,#16181d);color:inherit;border:1px solid #555;border-radius:12px;padding:16px;display:none}
  .vf-head{display:flex;gap:12px;align-items:center}.vf-head span{opacity:.75;flex:1}
  .vf-row{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin:8px 0}
  .vf-btn{padding:4px 10px;border-radius:8px;cursor:pointer}.vf-btn.primary{font-weight:700}
  .vf-pill{border:1px solid #666;border-radius:999px;padding:2px 10px}
  .vf-clip{border:1px solid #444;border-radius:8px;padding:8px;margin:6px 0}
  .vf-notice{white-space:pre-wrap;border:1px solid #444;border-radius:8px;padding:8px;max-height:40vh;overflow:auto}
  #vf-panel textarea,#vf-panel input{width:100%;box-sizing:border-box}#vf-panel .vf-row input{width:auto}`;
  document.head.appendChild(style);
  const btn = document.createElement("button");
  btn.id = "vf-open";
  btn.className = "vf-btn";
  btn.textContent = "Video Factory";
  const panel = document.createElement("div");
  panel.id = "vf-panel";
  document.body.append(btn, panel);
  btn.addEventListener("click", () => {
    panel.style.display = "block";
    void invoke<VfState>("vf_get_state", { today: today() })
      .then((st) => { state = st; renderPanel(); })
      .catch((e) => { panel.innerHTML = `<p>${escapeHtml(String(e))}</p><button class="vf-btn" onclick="document.getElementById('vf-panel').style.display='none'">Close</button>`; });
  });
}
