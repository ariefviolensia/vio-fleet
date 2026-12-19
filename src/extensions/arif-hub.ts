// Tab Hub Arif (arif11).
//
// Hub tidak dirender ulang di sini dan tidak di-iframe: CSP manager menolak
// origin Hub, dan melonggarkannya berarti melemahkan halaman yang memegang
// seluruh IPC akun. Tab ini cuma menyiapkan lubangnya di stage, lalu Rust
// menaruh child webview Hub persis di lubang itu, sama seperti webview akun.
//
// Satu layar: strip status tipis di atas, Hub mengisi sisanya. Selama Hub
// belum siap lubangnya menampilkan status, bukan halaman kosong.

import { invoke } from "@tauri-apps/api/core";
import type { DesktopExtension, DesktopExtensionContext } from "./index";

interface HubState {
  phase: "idle" | "starting" | "ready" | "error";
  detail: string;
  url: string;
  started: boolean;
}

const state: HubState = { phase: "idle", detail: "", url: "", started: false };
let ensuring: Promise<void> | null = null;
let shownKey = "";
let resizeBound = false;
let resizeTimer: number | undefined;

function mount(): HTMLElement | null {
  return document.getElementById("arif-hub-mount");
}

async function hideWebview(): Promise<void> {
  shownKey = "";
  try {
    await invoke("hub_hide");
  } catch {
    // Jendela sedang ditutup atau backend belum siap; tab berikutnya
    // akan menyembunyikan lagi lewat bindEvents.
  }
}

async function placeWebview(force = false): Promise<void> {
  const el = mount();
  if (!el || state.phase !== "ready") return;
  const rect = el.getBoundingClientRect();
  if (rect.width < 8 || rect.height < 8) return;
  const key = [rect.x, rect.y, rect.width, rect.height, window.innerWidth, window.innerHeight]
    .map((n) => Math.round(n * 2))
    .join(":");
  if (!force && key === shownKey) return;
  shownKey = key;
  try {
    await invoke("hub_show", {
      x: rect.x,
      y: rect.y,
      width: rect.width,
      height: rect.height,
      viewportWidth: window.innerWidth,
      viewportHeight: window.innerHeight,
    });
  } catch (err) {
    shownKey = "";
    state.phase = "error";
    state.detail = `Hub hidup, tapi webview-nya gagal dipasang: ${String(err)}`;
    renderStatusInPlace();
  }
}

function schedulePlace(force = false): void {
  window.requestAnimationFrame(() => void placeWebview(force));
}

async function ensureHub(ctx: DesktopExtensionContext): Promise<void> {
  if (ensuring) return ensuring;
  // Sudah tampil? Periksa diam-diam di belakang; layar jangan berkedip
  // cuma karena tab-nya diklik lagi.
  if (state.phase !== "ready") {
    state.phase = "starting";
    state.detail = "Memeriksa Hub, dan menyalakannya kalau mati…";
  }
  ensuring = (async () => {
    try {
      const result = await invoke<{
        state: string;
        started?: boolean;
        detail?: string;
        url?: string;
      }>("hub_ensure");
      state.url = result.url ?? state.url;
      state.started = Boolean(result.started);
      if (result.state === "ready") {
        state.phase = "ready";
        state.detail = result.started ? "Hub baru dinyalakan." : "Hub hidup.";
      } else {
        state.phase = "error";
        state.detail = result.detail || "Hub belum naik.";
      }
    } catch (err) {
      state.phase = "error";
      state.detail = `Gagal memeriksa Hub: ${String(err)}`;
    } finally {
      ensuring = null;
    }
    // Rerender penuh hanya kalau tab-nya masih di layar; kalau Arif sudah
    // pindah tab selama Hub dinyalakan, jangan ganggu layar yang sekarang.
    if (mount()) {
      ctx.rerender();
    }
  })();
  return ensuring;
}

function statusHtml(): string {
  const dot =
    state.phase === "ready" ? "#2fbf71" : state.phase === "error" ? "#e5484d" : "#e5a100";
  const label =
    state.phase === "ready"
      ? state.detail
      : state.phase === "error"
        ? "Hub belum tampil"
        : "Menyiapkan Hub…";
  return `<span style="width:8px;height:8px;border-radius:50%;background:${dot};flex:0 0 8px"></span><span>${label}</span>`;
}

function renderStatusInPlace(): void {
  const el = document.getElementById("arif-hub-status");
  if (el) el.innerHTML = statusHtml();
  const body = mount();
  if (body && state.phase !== "ready") body.innerHTML = bodyHtml();
  bindBodyButtons();
}

function bodyHtml(): string {
  if (state.phase === "ready") return "";
  const detail =
    state.phase === "error"
      ? state.detail
      : "Hub dicek dulu. Kalau mati, dia dinyalakan di belakang layar tanpa jendela CMD, lalu ditunggu sampai menjawab.";
  const retry =
    state.phase === "error"
      ? `<button id="arif-hub-retry" type="button" style="margin-top:14px;padding:7px 16px;border-radius:8px;border:1px solid var(--wx-border, #444);background:var(--wx-header-bg, transparent);color:inherit;cursor:pointer;font:inherit">Coba lagi</button>`
      : "";
  return `
    <div style="height:100%;display:flex;align-items:center;justify-content:center;padding:24px">
      <div style="max-width:460px;text-align:center;line-height:1.55">
        <div style="font-size:15px;font-weight:600;margin-bottom:8px">${
          state.phase === "error" ? "Hub belum naik" : "Menyiapkan Hub"
        }</div>
        <div style="opacity:.75;font-size:13px">${detail.replace(
          /[&<>"']/g,
          (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] as string
        )}</div>
        ${retry}
      </div>
    </div>`;
}

let lastCtx: DesktopExtensionContext | null = null;

function bindBodyButtons(): void {
  document.getElementById("arif-hub-retry")?.addEventListener("click", () => {
    if (!lastCtx) return;
    state.phase = "starting";
    renderStatusInPlace();
    void ensureHub(lastCtx);
  });
}

export const arifHubExtension: DesktopExtension = {
  id: "arif-hub",
  desktopTabs: [
    {
      id: "arif-hub",
      label: () => "Hub",
      searchPlaceholder: () => "",
      plusTitle: () => "Hub",
      // Webview akun harus minggir, dan stage-nya selebar sisa jendela:
      // daftar akun di tengah cuma memakan tempat Hub.
      hidesNativeWebview: true,
      fullWidthStage: true,
      onSelect(ctx) {
        lastCtx = ctx;
        // Setiap klik tab memeriksa lagi. Hub bisa mati di tengah sesi,
        // dan tab yang percaya status lama akan menampilkan halaman beku.
        void ensureHub(ctx);
      },
      onDeselect() {
        void hideWebview();
      },
      renderList: () => "",
      renderStage() {
        return `
          <div style="display:flex;flex-direction:column;height:100%;min-height:0">
            <div style="height:36px;flex:0 0 36px;display:flex;align-items:center;gap:10px;padding:0 12px;border-bottom:1px solid var(--wx-border, #333);font-size:12.5px">
              <strong style="font-size:13px">Muse Team Hub</strong>
              <span id="arif-hub-status" style="display:inline-flex;align-items:center;gap:6px;opacity:.8">${statusHtml()}</span>
              <span style="flex:1"></span>
              <button id="arif-hub-reload" type="button" title="Muat ulang Hub" style="padding:4px 10px;border-radius:7px;border:1px solid var(--wx-border, #444);background:transparent;color:inherit;cursor:pointer;font:inherit">Muat ulang</button>
              <button id="arif-hub-browser" type="button" title="Buka Hub di browser" style="padding:4px 10px;border-radius:7px;border:1px solid var(--wx-border, #444);background:transparent;color:inherit;cursor:pointer;font:inherit">Browser</button>
            </div>
            <div id="arif-hub-mount" style="flex:1;min-height:0;min-width:0;position:relative">${bodyHtml()}</div>
          </div>`;
      },
      onPlusClick() {},
    },
  ],
  bindEvents(ctx) {
    lastCtx = ctx;
    if (!resizeBound) {
      resizeBound = true;
      window.addEventListener("resize", () => {
        window.clearTimeout(resizeTimer);
        resizeTimer = window.setTimeout(() => schedulePlace(), 60);
      });
    }
    if (!mount()) {
      // Tab lain yang tampil, atau modal menutup stage. Webview Hub tidak
      // boleh tertinggal melayang di atas akun.
      if (shownKey) void hideWebview();
      return;
    }
    if (ctx.hasOverlayModal) {
      // Modal dirender di manager, di bawah webview Hub. Minggir dulu,
      // nanti bindEvents sesudah modal tutup yang memasangnya lagi.
      if (shownKey) void hideWebview();
      return;
    }
    bindBodyButtons();
    document.getElementById("arif-hub-reload")?.addEventListener("click", () => {
      void (async () => {
        await hideWebview();
        state.phase = "starting";
        renderStatusInPlace();
        await ensureHub(ctx);
        try {
          await invoke("hub_reload");
        } catch {}
        schedulePlace(true);
      })();
    });
    document.getElementById("arif-hub-browser")?.addEventListener("click", () => {
      void invoke("hub_open_browser").catch(() => {});
    });
    if (state.phase === "ready") {
      schedulePlace();
    } else if (state.phase === "idle") {
      void ensureHub(ctx);
    }
  },
};
