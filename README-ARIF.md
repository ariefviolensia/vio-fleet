# Vio Fleet — Arif's Diehao Fork

A fork of Diehao v0.7.0 (`ldjx7/multi-agent-account-manager`,
Apache-2.0, upstream commit `cd2d411`). Goal: Diehao accounts can be
called by other AI agents as per-account models (`muse-1`..`muse-10`,
`gemini-1`..N, `m365-1`..N, `claude-1`..N) through 9Router, Magpie,
Hermes, or OpenBot, without losing Diehao's built-in add-account flow,
per-account proxy, and quota tracking.

Upstream baseline commits and Arif's patch commits are kept separate so
merging upstream updates stays easy.

## What this fork adds

1. **OpenAI-compatible account gateway** (`src-tauri/src/account_gateway.rs`)
   - `GET http://127.0.0.1:19733/v1/models` — one model per account, in
     account order, with provider/alias/quota/login-status metadata.
     No account cookies or tokens are exposed.
   - `POST http://127.0.0.1:19733/v1/chat/completions` — standard
     OpenAI body (`model`, `messages`), non-streaming
     `chat.completion` reply.
   - Bearer token required. The token is generated on first run and
     stored in the local settings store (`accountGateway.token` in
     `accounts.json` inside the app data folder). Port and on/off switch
     live in the same settings (`accountGateway.port`, `.enabled`);
     Tauri commands `get_account_gateway_status` /
     `update_account_gateway_server` serve the UI.
   - Per-account queue: one active task per account, other accounts run
     in parallel.
   - Default timeout 300 seconds, overridable per request with the
     extra field `diehao_timeout_secs` (10–900).
2. **Account MCP tools** on the existing local MCP server
   (`http://127.0.0.1:19732/mcp`, MCP server Bearer token):
   `ask_account`, `list_accounts`, `quota_status`, alongside the 9
   desktop tools. Account tools are not gated by the computer-use
   switch. The local MCP server must be enabled in Diehao settings
   first.
3. **Microsoft 365 Copilot preset** in the custom-site add-account
   menu: entry `https://m365.cloud.microsoft/chat`, Microsoft login
   hosts allowed. M365 accounts appear as models `m365-1`..N.
4. **"Inject into 9Router" + "Patch 9Router" buttons** (stage 2, see
   below).
5. **ProxyScrape Proxy API menu** in the Proxy Pool modal (stage 3):
   fetch free proxies by country, test connection/latency/exit IP, and
   click Connect to save the proxy to the pool and attach it to the
   active account with exit-IP verification. Free proxies can snoop on
   traffic; the panel says so.

## Honest limits at this stage

- Only native providers (Muse, Hark, Cue, ChatGPT Dot, Doubao) can
  answer through the gateway/MCP, using Diehao's built-in direct-chat
  path. Custom-site accounts (Gemini, Claude, M365, ChatGPT web) are
  registered as models with quota/login/proxy managed, but
  `chat/completions`/`ask_account` return **501** until WebView
  automation for custom sites is built.
- Streaming is not supported yet; send `stream: false`.
- `messages` are flattened into a single prompt; the account's
  direct-chat thread is stateful, so history accumulates there.
- OpenAI attachments/tool-calling are not translated yet.
- A Muse account tool approval can make a request wait until timeout;
  approve it in the Diehao window or enable auto-approve per Arif's
  policy.
- The gateway binds `127.0.0.1` only. For access from another machine
  use Tailscale Serve; never expose it publicly.

## Windows build (Arif's laptop/PC)

Prerequisites: Rust stable (rustup), Node.js LTS, Visual Studio Build
Tools (MSVC), WebView2 Runtime.

```bat
cd diehao-arif
npm ci
npm run build
cd src-tauri
cargo build --release
```

Tauri installer (NSIS) when the Tauri CLI is available:

```bat
npm run tauri build
```

The exe lands in `src-tauri\target\release\`, the installer in
`src-tauri\target\release\bundle\nsis\`. Do not overwrite the Diehao
installation in use before the fork build is proven; run the fork exe
separately and log in one test account first.

## Injecting into 9Router

1. Run the fork and confirm the gateway is alive:
   `GET http://127.0.0.1:19733/v1/models` with header
   `Authorization: Bearer <gateway token>`.
2. In 9Router add an OpenAI-compatible provider:
   - Base URL: `http://127.0.0.1:19733/v1`
   - API key: the gateway token above.
   - Models: `muse-1`, `muse-2`, ... as listed by `/v1/models`.
3. Create combos in 9Router, e.g. `muse-auto` containing
   `muse-1 -> muse-2 -> muse-3` as quota fallback, and `gemini-video`
   for Gemini accounts with Flow quota (Gemini gateway chat is still
   501; that combo is for the WebView automation stage).
4. Magpie: map agents to those models/combos, e.g.
   `magpie <agent> 9router/muse-auto` per the installed Magpie syntax;
   save it as a profile snapshot.

Direct call example:

```bat
curl http://127.0.0.1:19733/v1/chat/completions ^
  -H "Authorization: Bearer <gateway token>" ^
  -H "Content-Type: application/json" ^
  -d "{\"model\":\"muse-1\",\"messages\":[{\"role\":\"user\",\"content\":\"reply: muse-1-ok\"}]}"
```

MCP example (Hermes/OpenBot): register the HTTP server
`http://127.0.0.1:19732/mcp` with the local MCP Bearer token, then call
the `ask_account` tool with
`{"model":"muse-1","prompt":"reply: muse-1-ok"}`.

## Stage 1 verification

- Frontend: `npm ci` + `npm run build` pass in the VM (exit 0).
- Model-mapping unit tests live in `account_gateway.rs`
  (`cargo test account_gateway`).
- Full Rust compile and real-account tests run on the Windows laptop
  because the VM has no Windows GUI/WebView2 toolchain.

## Stage 2: "Inject into 9Router" + "Patch 9Router" buttons

The 9Router provider form rejects localhost base URLs ("URL not
allowed"), so the app injects directly into the 9Router database
(`%APPDATA%\9router\db\data.sqlite`): back up first, upsert an
openai-compatible node with prefix `diehao` plus an apikey connection
holding the gateway token, and the `muse-auto` combo with fallback
`diehao/muse-1 -> diehao/muse-2 -> ...`. Idempotent; models appear
without restarting 9Router.

How to use: open the Brain modal, MCP tab, "9Router — Inject & Patch"
section. The **Inject into 9Router** button registers/refreshes the
provider. The **Patch 9Router** button is for after a 9Router update:
re-inject provider/combo plus apply the Muse Web `__Host-*` cookie
patch (ported from patch-muse-host-cookie.ps1), with backups first;
restart 9Router for the cookie patch to take effect. Auto-inject is on
by default: when the app runs and a local 9Router is detected, a stale
provider/combo is quietly re-injected.

## Stage 4 (arif4): English UI, streaming, attachments, events, approval, sessions

- **English UI**: English is now the default language (Chinese only when
  explicitly selected). All 1,327 `t()` UI strings have English entries
  (1 missing key fixed); fork-added Indonesian UI strings translated.
  Remaining CJK in source is i18n keys, backend-message matching, mention
  keywords, and the Simplified Chinese language option itself.
- **Streaming SSE**: `POST /v1/chat/completions` with `"stream": true`
  returns `text/event-stream` OpenAI `chat.completion.chunk` deltas polled
  from the account reply, `event: diehao` status lines, final chunk with
  `finish_reason: "stop"`, then `data: [DONE]`. Non-stream unchanged.
- **Attachments in**: OpenAI content parts `image_url` (data URI only),
  `file` (`file_data` data URI + `filename`), and `input_audio` are
  forwarded to the native direct-chat upload path (max 6). External
  http(s) URLs are rejected (no SSRF fetch). **Attachments out**: account
  reply media is returned structured as `diehao.media` (non-stream) /
  `diehao_media` delta (stream) / MCP text suffix.
- **Structured task events**: every request gets a request id (body
  `diehao_request_id` or header `X-Diehao-Request-Id`). `GET /v1/tasks`,
  `GET /v1/tasks/{id}` expose status
  queued/running/tool/waiting_approval/done/error plus the event log.
  `"diehao_async": true` returns 202 immediately for polling. MCP tools:
  `task_status`, `resolve_approval`; `ask_account` gained `session` and
  `async` arguments.
- **Approval forwarding**: when an account waits for approval, the task
  shows `waiting_approval` with summary and options; answer with
  `POST /v1/tasks/{id}/approval {"decision":"approve"|"deny"|<option>}`
  or MCP `resolve_approval`. This uses the same sentinel path as the UI
  (`resolve_direct_approval`). Approval wait does not consume the task
  timeout (capped at 30 minutes).
- **Per-task sessions**: body `diehao_session` or header
  `X-Diehao-Session` separates tasks in the registry and tags the prompt.
  Honest boundary: Diehao has one direct thread per account, so sessions
  are logical separation, not parallel native threads; tasks on one
  account still serialize.

## Stage 5 (arif5): Gemini/M365/Claude WebView chat via gateway

- Custom-site accounts for **Gemini, Microsoft 365 Copilot, and Claude**
  now answer through the gateway (`gemini-1`, `m365-1`, `claude-1`, ...)
  instead of returning 501. Other custom sites still return an honest
  501. `GET /v1/models` marks these with `diehao.webviewChat: true`.
- Mechanism: the account's own WebView is opened/prewarmed, the prompt
  is injected into the site composer, submitted, and the reply DOM is
  polled until done or timeout — the same send/poll automation the
  group chat already used. No account cookies/tokens are read or sent.
- Central per-service selector adapters (composer/send/stop/assistant/
  new-chat, layered fallbacks) live in `site_adapters.rs` and can be
  overridden per user via `site_adapters.json` when a site redesigns.
- Per-account queue still applies. Sessions: without `diehao_session`
  each call starts a new site chat (the gateway prompt already carries
  full context); with a session, a new chat starts only when the
  session changes for that account. Honest boundary: one WebView per
  account, so switching sessions abandons the previous site thread.
- Streaming deltas come from the growing reply text. Attachments are
  offered to the site composer; if the site rejects them the request
  fails with `attachment_failed` instead of silently dropping them.
- Structured English errors: `409 account_not_authenticated` (signed
  out), `409 verification_required` / `waiting_approval`,
  `409 composer_not_found` (layout changed or still loading),
  `502 webview_page_error` / `webview_send_stalled` / `empty_reply`,
  `503 webview_unavailable`, `504 upstream_timeout` — each with an
  action telling you to open the account in Diehao-Arif.

## Stage 6 (arif6): Video Factory — production queue + Flow quota scheduler

- English "Video Factory" panel (bottom-left button): projects (idea/topic,
  script, voice-over/SRT notes, edit status, manual upload status), clips per
  scene (Veo prompt, duration, tier, assigned Gemini/Flow account, status,
  QC pass/fail/retake), split-script into clips, auto-assign, quota view,
  production-package export (Markdown + JSON + SRT + ffmpeg commands).
- Quota scheduler: per-account daily credits (default 50, free and Plus the
  same), Veo Lite 10 / Fast 20, daily reset with no rollover, Plus +200/month
  noted, free accounts skipped in the busy window (default 21:00-24:00 local)
  when enabled, load spread to the account with most remaining credit,
  credits reserved at assignment, retakes re-queued to another account.
- Persistence: `video-factory.json` in the app data dir, separate from
  `accounts.json`; no account credentials are read.
- ffmpeg: detection only (ffmpeg/ffprobe version) plus exported concat /
  subtitle (soft + burn-in) commands to run manually or via GPA-Multi. The
  app does not install ffmpeg or run heavy edits.
- MCP tools on the local MCP server: `video_queue_list`, `video_queue_add`,
  `video_queue_update` so Hermes can fill and update the queue.
- Honest limits: Flow/Veo rendering is NOT automated — clips are rendered
  manually in Flow (visuals only, voice-over recorded separately), QC is a
  manual status (no vision QC), and upload is manual. Nothing publishes
  automatically and no Flow credits are spent by this app.

## Stage 7 (arif7): quota-aware layered combos + Magpie catalog

- `muse-auto` is now layered: ready Muse accounts first (health score =
  auth 40 + remaining quota 40 + recent direct-reply success 20 − recent
  error 25; logged-out accounts are skipped), then `gpa/muse-web` when the
  GPA provider is registered in 9Router, then the existing DeepSeek API
  fallback (`ds/deepseek-v4-flash`, `ds/deepseek-v4.1-flash`) when detected.
  No new credentials are created; undetected models are never invented.
- Derived combos are injected only when their supporting models are
  detected: `riset` (Muse → GPA gemini-web → DeepSeek), `dokumen-bpk`
  (M365 / GPA copilot-m365 first → Muse → DeepSeek), `gemini-video`
  (Gemini / GPA gemini-web → Muse; Flow render quota stays in Video
  Factory), `murah` (cheap/free models already in 9Router, Muse quota not
  spent). Inject stays idempotent with a 9Router DB backup first, and
  Patch 9Router re-injects the same chains after a 9Router update.
- The 9Router panel (English) shows every chain with the ordering reason,
  per-account health, detected GPA/fallback models, and what is currently
  in 9Router when it differs from the plan.
- Magpie: the panel probes the local catalog at `127.0.0.1:3425`.
  "Expose in Magpie catalog" registers the combos and ready `diehao/*`
  models through Magpie's official CLI
  (`magpie provider models 9router +<model>`) after backing up
  `~/.config/magpie` config; they then appear as `9router/<combo>` in
  Magpie's model list. "Copy agent mapping" copies a suggested
  agent → model JSON (project-lead → `9router/muse-auto`, researcher →
  `9router/riset`, document-specialist → `9router/dokumen-bpk`,
  video-director → `9router/gemini-video`, programmer →
  `9router/Ngoding-NIM`, qa → `9router/murah`). Nothing changes live
  agents automatically, and the Diehao built-in brain must stay on
  `9router/Ngoding-NIM` — pointing it at `muse-auto` would call its own
  accounts in a loop.
- Honest limits: quota percent is only as fresh as the account sync;
  Magpie's fetched 9Router list can be stale (exposed models are served
  as given); fallback health of GPA/DeepSeek is detected, not probed with
  a live chat, so a dead daemon still fails over at request time.

## Stages 4–7 summary

Stage 4 (arif4): English UI, SSE streaming, attachments, task events,
approval forwarding, sessions, structured English errors. Stage 5
(arif5): Gemini/M365/Claude WebView chat through the account gateway.
Stage 6 (arif6): Video Factory queue + Flow quota scheduler + MCP video
tools. Stage 7 (arif7): quota-aware layered 9Router combos + Magpie
catalog registration + agent mapping export.

## Stage 8 (arif8): last-user-message gateway + account cooldown

Live finding on Arif's laptop (12 Dec 2026): `diehao/muse-2` timed
out at 90s while `muse-auto` answered exact `muse-ok` in 28.4s via
muse-1; Hermes CLI with `muse-auto` replied in 30s but off-target
because Hermes' long system prompt was forwarded to the Muse
account.

- Chat completions now send only the last user message (plus any
  assistant/tool messages after it, so agent tool turns stay
  intact). System prompt and earlier history are dropped: the
  per-account direct-chat thread is already stateful, and giant
  agent system prompts made Muse accounts slow and off-target.
  Same pattern as the GPA-Multi shim. Attachments are still parsed
  from all messages; sessions/streaming/approval unchanged.
- Default per-account timeout 300s -> 75s (healthy replies ~30s),
  still overridable per request with `diehao_timeout_secs`.
- A timed-out account enters a 300s cooldown: `ready` becomes
  false (combo inject ordering skips it), `/v1/models` exposes
  `cooldownUntilMs`, and direct requests fail fast with
  `503 account_cooldown` so 9Router combo fallback moves to the
  next account immediately. A successful reply clears cooldown.

## Stage 9 (arif9): SSE heartbeat + tools locked out of prompt

Live finding on Arif's laptop (12 Dec 2026): Hermes CLI exact
`hermes-ok` via `--provider 9router -m muse-auto` passes on arif8
(API latency 13.9s in Hermes log, 30s wall including Hermes
startup). The earlier empty replies were an undefined Hermes
`custom` provider (ambiguous Magpie/9Router path), not the
gateway: `parse_chat_request` never read `tools`/`tool_choice`.

- SSE streaming now sends a `: ping` heartbeat comment every 10s
  while the account thinks (healthy replies take 14-30s), so
  agent clients and 9Router do not treat the stream as dead.
- New unit test locks the contract: a request with 80 giant tool
  definitions still produces a prompt that is exactly the last
  user message.
