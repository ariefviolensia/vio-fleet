// AI Fleet fase 1: layar Tim satu layar tiga zona + strip
// kesehatan + chat agent dasar. Modul terpisah, bukan tumpukan
// main.ts (risiko spek: main.ts 27 ribu baris).
import { invoke } from "@tauri-apps/api/core";
import type { GroupChatRecord } from "./types";

export interface FleetHealthItem {
  nama: string;
  hidup: boolean;
  sebab: string;
  ms: number;
}

export interface FleetToolEvidence {
  tool: string;
  target: string;
  ok: boolean;
  exitCode: number;
  hasil: string;
}

const esc = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

let health: FleetHealthItem[] = [];
let healthLoaded = false;
const chatLog: string[] = [];
let fleetBound = false;

// Wiring panel: tujuan -> commander, izin batch satu klik.
function bindFleetPanel(): void {
  if (fleetBound || typeof document === "undefined") return;
  fleetBound = true;
  document.addEventListener("click", (ev) => {
    const el = (ev.target as HTMLElement).closest<HTMLElement>("[data-fleet-action]");
    if (!el) return;
    const action = el.dataset.fleetAction;
    if (action === "submit") {
      const input = document.getElementById("fleet-goal-input") as HTMLInputElement | null;
      const sel = document.getElementById("fleet-goal-kategori") as HTMLSelectElement | null;
      const goal = input?.value.trim() ?? "";
      if (!goal) return;
      void invoke("ai_fleet_submit_goal", { goal, kategori: sel?.value ?? "biasa" })
        .then(() => { if (input) input.value = ""; })
        .catch((e) => chatLog.push(`gagal kirim tujuan: ${String(e)}`));
    } else if (action === "approve" || action === "reject") {
      void invoke("ai_fleet_approve_batch", {
        groupId: el.dataset.groupId ?? "",
        batchId: el.dataset.batchId ?? "",
        izinkan: action === "approve",
      }).catch((e) => chatLog.push(`gagal izin batch: ${String(e)}`));
    }
  });
}

function healthStripHtml(): string {
  return health.length
    ? health
        .map(
          (h) =>
            `<span title="${esc(h.sebab)} ${h.ms}ms" style="color:${h.hidup ? "#1a7f37" : "#b42318"}">● ${esc(h.nama)}</span>`
        )
        .join(" · ")
    : "strip kesehatan tidak terbaca";
}

export async function fleetRefreshHealth(): Promise<void> {
  try {
    health = await invoke<FleetHealthItem[]>("ai_fleet_health");
  } catch {
    health = [];
  }
  healthLoaded = true;
  const el = typeof document !== "undefined" ? document.getElementById("fleet-health-strip") : null;
  if (el) el.innerHTML = healthStripHtml();
}

export async function fleetAgentTool(tool: string, target: string): Promise<FleetToolEvidence> {
  const ev = await invoke<FleetToolEvidence>("ai_fleet_agent_tool", { tool, target });
  chatLog.push(
    `tool ${ev.tool} ${ev.target} -> ${ev.ok ? "ok" : "gagal"} exit ${ev.exitCode}: ${ev.hasil.slice(0, 300)}`
  );
  return ev;
}

const STATUS_LABEL: Record<string, string> = {
  todo: "Siap",
  in_progress: "Jalan",
  blocked: "Blocked",
  done: "Done",
  menunggu_izin: "Menunggu izin",
  gagal: "Gagal",
};

export function renderFleetPanel(groups: GroupChatRecord[]): string {
  bindFleetPanel();
  if (!healthLoaded) void fleetRefreshHealth();
  const strip = healthLoaded ? healthStripHtml() : "strip kesehatan memuat…";
  const cards = groups.flatMap((g) => (g.taskCards ?? []).map((c) => ({ g, c })));
  const perluKeputusan = cards.filter(
    ({ c }) => c.status === "menunggu_izin" || c.status === "blocked" || c.status === "gagal"
  );
  const zona2 = perluKeputusan.length
    ? `<section><h3>Perlu keputusan</h3>${perluKeputusan
        .map(
          ({ g, c }) =>
            `<div>${esc(c.title)} — ${STATUS_LABEL[c.status] ?? c.status}${
              c.kategori && c.kategori !== "biasa" ? ` (${esc(c.kategori)})` : ""
            }${c.lastError ? `: ${esc(c.lastError)}` : ""}${
              c.status === "menunggu_izin" && c.batchId
                ? ` <button data-fleet-action="approve" data-group-id="${esc(g.id)}" data-batch-id="${esc(c.batchId)}">Izinkan batch</button> <button data-fleet-action="reject" data-group-id="${esc(g.id)}" data-batch-id="${esc(c.batchId)}">Tolak</button>`
                : ""
            }</div>`
        )
        .join("")}</section>`
    : "";
  const zona3 = cards.length
    ? cards
        .map(
          ({ c }) =>
            `<div>${esc(c.title)} — ${STATUS_LABEL[c.status] ?? c.status} · ${esc(c.currentOwnerName || "-")}${
              c.deliverables?.length ? ` · bukti ${c.deliverables.length}` : ""
            }${c.laporan?.bukti ? `<div style="font-size:12px">${esc(c.laporan.bukti.slice(0, 300))}</div>` : ""}</div>`
        )
        .join("")
    : "<div>Belum ada kartu. Tulis tujuan, leader membagi jadi kartu.</div>";
  const chat = chatLog.length
    ? chatLog.map((l) => `<div style="font-family:monospace;font-size:12px">${esc(l)}</div>`).join("")
    : "";
  return `<div style="padding:12px;display:flex;flex-direction:column;gap:12px">
    <div id="fleet-health-strip" style="font-size:12px">${strip}</div>
    <section><h3>AI Fleet</h3>
      <input id="fleet-goal-input" placeholder="Tulis tujuan…" style="width:100%" />
      <select id="fleet-goal-kategori">
        <option value="biasa">Biasa</option><option value="publish">Publish</option>
        <option value="hapus">Hapus</option><option value="deploy">Deploy</option>
        <option value="uang">Uang</option><option value="data_bpk">Data BPK</option>
      </select>
      <button data-fleet-action="submit">Kirim tujuan ke leader</button>
      <div style="font-size:12px">Chat agent: tool dasar baca_file / cek_layanan, bukti tampil di thread.</div>
      ${chat}
    </section>
    ${zona2}
    <section><h3>Kerja tim live</h3>${zona3}</section>
  </div>`;
}
