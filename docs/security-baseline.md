# SimpleStudio security & privacy baseline

Status: read-only audit (no source files changed). Date: 2026-11-27.
Repo: `/Users/giathinh/code/SimpleStudio` (Tauri 2 + axum, local GGUF/MLX models).

This document records what the code does today, the risks that follow from it, and concrete
defaults to adopt. It makes no claims about laws or external certifications.

---

## 1. Scope and method

Files read for this audit:

- `src/api/server.rs`, `src/main.rs`, `src/settings.rs`, `src/logs.rs`
- `src/backend/llama.rs`, `src/backend/pidfile.rs`, `src/backend/manager.rs`, `src/backend/mod.rs`
- `src/models.rs`, `tauri.conf.json`, `Cargo.toml`, `Cargo.lock`, `.gitignore`
- `frontend/index.html`, `frontend/app.js`, `frontend/markdown.js`, `frontend/dist/*`
- `scripts/fetch_llama.sh`, `tests/server_mode.rs`, `artifacts/models-inventory.json`

Method: static reading plus one local, non-repo-modifying check of `frontend/markdown.js` under Node
to confirm Markdown-to-HTML output. No build, no running app, no git commands, and no edits to
existing files were performed. Recommendations below are proposals, not applied changes.

## 2. Threat model

| Actor | Capability assumed | Relevant assets |
| --- | --- | --- |
| Local user / local process | Can connect to `127.0.0.1` ports, read files under the user's home, see `ps` output, influence `PATH` | Prompts and replies, model paths, logs, settings, ability to start/stop engines |
| Malicious webpage (browser of the same user) | Can issue cross-origin `fetch` to loopback; can attempt DNS rebinding; can read any response the browser allows | Same as above, plus durable control via `POST /api/settings` |
| Second app instance | Can start while the first is running; shares settings file and PID file | Engine process ownership, bound ports, PID record integrity |
| Hostile model file (downloaded GGUF/MLX or poisoned inventory) | Attacker controls file bytes and/or metadata; native llama.cpp parser consumes it | Process memory, availability, paths, prompt data |
| Logs as a leak channel | Anyone who can call `/api/logs` or use the UI's "Copy" button | Absolute paths, PIDs, engine diagnostics, possible prompt fragments |
| XSS in chat rendering | Attacker controls model output (prompt injection or hostile model), which is rendered as HTML in the webview | Webview JS context, Tauri IPC commands, localStorage chats |
| Future LAN/server mode | API bound to a non-loopback interface | All of the above, now reachable by other devices |

Two positive baseline facts were verified: the API binds only `127.0.0.1` (`src/api/server.rs:38,42`)
and the llama engine is forced to `127.0.0.1` (`src/backend/llama.rs:30-31`). No telemetry or cloud
API calls were found in `src/` or `frontend/app.js`; the only HTTP endpoints are loopback.
`scripts/fetch_llama.sh` downloads a GitHub release as developer tooling, not at app runtime.

One supplied assumption is corrected by the code: **chat is not memory-only**. Messages and titles are
persisted to `localStorage` by `frontend/app.js:58-81,115-126,165,395`. Only image data URLs are
deliberately excluded from persistence (`frontend/app.js:115-126`); the image input and attach button
are hidden (`frontend/index.html:40-41`) though their JS handlers remain wired
(`frontend/app.js:651-663`). Logs **are** memory-only (`src/logs.rs:1-5,14,24-40`).

## 3. Findings

Severity is a relative engineering priority for this app, not a score. The first three findings
form a single practical attack chain: an unauthenticated, any-origin API can write an arbitrary
executable path into settings and persist it for auto-start.

| # | Severity | Finding | Evidence (file:line) | Impact | Recommended fix |
| --- | --- | --- | --- | --- | --- |
| 1 | Critical | CORS allows every origin, method and header | `src/api/server.rs:92-99` (`allow_origin(Any)`, `allow_methods(Any)`, `allow_headers(Any)`) | Any webpage the user visits can read `/api/*` and `/v1/*` responses and issue preflighted JSON `POST`s, including `POST /api/settings`. DNS rebinding is unnecessary because the API echoes `Access-Control-Allow-Origin: *`. | Replace with an explicit origin allowlist and narrow methods/headers (Section 4.2). Also validate `Origin`/`Host` server-side; CORS is browser-enforced only. |
| 2 | High | No authentication or authorization on any route | `src/api/server.rs:80-100` (router with no auth layer), `src/main.rs:3-11` (Tauri commands are a separate, unauthenticated IPC surface) | Any local process or any webpage via finding 1 can read chats indirectly through prompts/logs, load/unload models, change settings, and spend local compute. | Add an auth middleware now for all `/api/*` and `/v1/*` routes even on loopback (Section 4.3), or at minimum enforce `Origin`/`Host` checks plus a per-install token. Require auth before any non-loopback bind. |
| 3 | Critical | Unauthenticated settings write can designate an arbitrary executable, then auto-start it | `src/api/server.rs:106-121` (`POST /api/settings`), `src/settings.rs:160-176` (merge accepts any field, including `llama_server_path` and `auto_start_llama`), `src/settings.rs:118-136` (validation covers only ports/threads), `src/main.rs:72-79` (auto-start on launch), `src/backend/llama.rs:64-71` (`Command::new(&path)` with that value), `src/backend/manager.rs:166-178` | A malicious page can set `llama_server_path` to any user-executable file and enable auto-start, giving durable local code execution as the app user on every launch. No shell is involved, so this is arbitrary-program execution rather than shell injection. | Never accept executable paths over the unauthenticated API. Restrict settings mutation to the Tauri IPC command with explicit user consent, allowlist/canonicalize the binary path, sign or hash-pin it, show a confirmation before auto-start, and store auto-start paths only after user approval. |
| 4 | High | Markdown link renderer permits HTML attribute injection; model output is inserted as HTML | `frontend/markdown.js:5-7` (quotes not escaped), `:19-23` (URL interpolated into `href` after only a scheme prefix check); sinks at `frontend/app.js:204,368,390` (`insertAdjacentHTML`/`innerHTML`). Locally reproduced: `[x](https://e.com" onmouseover="alert(1))` renders `<a href="https://e.com" onmouseover="alert(1)" ...>` | Any attacker-influenced model reply can execute JavaScript in the Tauri webview, reach `window.__TAURI__.core.invoke` (`tauri.conf.json:10`, `frontend/app.js:16-27`), read/modify localStorage chats, and call settings commands. | Do not concatenate untrusted data into attributes. Escape `"`, `'`, `<`, `>`, `&` in URLs and text, `encodeURI`/validate URL protocol+host, or use DOM APIs (`createElement`, `setAttribute`) exclusively. Prefer a maintained, tested Markdown sanitizer. Add regression tests for quote, `javascript:`, `data:`, and entity payloads. |
| 5 | High | CSP is disabled | `tauri.conf.json:21-23` (`"csp": null`) | Finding 4 has no browser-level containment; injected script can also load remote resources. | Set the CSP in Section 4.1 and verify it in a real Tauri build. Keep `script-src` free of `'unsafe-inline'` and forbid remote script/style sources. |
| 6 | Medium | Log data is sensitive and unauthenticated | `src/logs.rs:29-40,55-66`, `src/api/server.rs:137-142`, `frontend/app.js:546-559,686-688` | Logs include absolute model/binary paths, PIDs, ports (`src/backend/llama.rs:80-83`) and raw engine stdout/stderr; `/api/logs` exposes them to any origin and the UI offers one-click clipboard copy. Engine output may contain request-derived text. | Keep logs local, require auth for `/api/logs`, redact home-directory prefixes and tokens, truncate per-line length, cap retention by time as well as count, and avoid copying full logs by default. |
| 7 | Medium | Absolute filesystem paths are exposed by the model inventory | `artifacts/models-inventory.json` (`models[].path` contains `/Users/...`), `src/models.rs:71-82,144-186`, `src/api/server.rs:149-156` | `/api/models` reveals the username, home layout and model collection to any caller; combined with finding 1 this is remotely readable by a webpage. | Store relative paths in the inventory, resolve them at runtime, expose only display names over the API, and require auth for inventory endpoints. |
| 8 | Medium | Conversations persist in webview `localStorage` | `frontend/app.js:58-81,115-126,165,395` | Chat history is plaintext in browser storage, readable by any script in the origin and by processes with access to the webview profile. This contradicts "in memory only". | Offer an explicit "ephemeral session" mode, add a "clear all chats" control, document where data lives, avoid storing sensitive content by default, and consider encrypting at rest with a key held outside the webview. |
| 9 | Medium | Settings file is written with default permissions and non-atomic writes | `src/settings.rs:54-63,104-114`; validation at `:118-136`; silent fallback at `:93-102` | `fs::write` uses the process umask (commonly 0644), so paths, ports, binary location and the future LAN token may be readable by other local accounts or backups. A crash during write can truncate settings; load then silently reverts to defaults, possibly changing startup behavior. | Create with mode `0600` on Unix (`OpenOptionsExt::mode`), set directory to `0700`, write to a temp file and atomically rename, reject world-readable existing files, and surface parse errors instead of silently resetting. Keep secrets in the macOS Keychain, not JSON. |
| 10 | Medium | No single-instance enforcement | `src/main.rs:46-83` (setup only reaps an engine by PID file), `src/api/server.rs:33-45` (port conflict falls back to ephemeral port), `src/backend/pidfile.rs:45-49` (single shared PID file) | Two instances can run, each with a full API and Tauri command surface; the second silently uses a different port, the shared PID file is overwritten, and one instance's `kill()` unconditionally removes the record (`src/backend/llama.rs:220-236`). This complicates ownership and can leave an engine untracked. | Acquire an exclusive lock (e.g. `flock` on a file in the app data dir) at startup; if held, focus the existing window and exit. Scope the PID file to the owning instance and remove it only after that instance's child is confirmed dead. |
| 11 | Medium | PID/reaper identity checks are weak and use external binaries | `src/backend/pidfile.rs:56-87` (`ps`/`kill` via `PATH`), `:119-143` (`app_pid` liveness by PID only; command matching by substring; `kill -TERM`/`-KILL`) | Substring matches can identify the wrong process; PID reuse of `app_pid` can cause an orphan engine to be skipped or an unrelated process to be signalled. `PATH` hijack could substitute `ps`/`kill`. Errors are ignored and the PID file is removed even if termination failed. | Use absolute binary paths or libc calls (`kill(pid, 0)`, `waitpid`), compare canonical binary path and exact argv tokens, bind identity to process start time rather than PID alone, hold the reap under a lock, and only delete the PID record after confirmed death. |
| 12 | Medium | Engine spawn has a TOCTOU port check and trusts caller-supplied paths | `src/backend/llama.rs:51-62` (existence checks, bind-and-drop preflight), `:64-71` (`Command::new` + args, no shell), `:116-148` (readiness trusts any 200 on `/health`), `src/backend/manager.rs:152-178` | A foreign server can take the port between preflight and spawn; if the child stays alive while failing to bind, `/health` may be answered by that foreign server and prompts would be proxied to it. Arbitrary binary and model paths remain the core issue from finding 3. | Keep the preflight listener bound until the child is known healthy, verify the responder belongs to the spawned child (authenticated nonce/header or socket ownership check), canonicalize and constrain paths, add spawn/readiness timeouts, and cap request body size for `/v1/chat/completions`. |
| 13 | Medium | Hostile model files are parsed by native code without validation | `src/models.rs:104-119,144-186` (architecture from inventory metadata), `src/backend/llama.rs:54-56` (only `exists()` is checked), `artifacts/models-inventory.json` | Malformed GGUF/MLX files or metadata can crash or exploit the native llama.cpp parser, or poison the inventory with attacker-chosen paths and architectures. | Validate magic bytes, size limits, and expected directory roots; verify checksums/signatures for downloaded weights; treat inventory JSON as untrusted input; never auto-load a model that was not explicitly approved; keep the engine in a sandboxed/least-privilege process if feasible. |
| 14 | Medium | Dependency and binary supply chain is loose | `Cargo.toml:7-21` (minor-version ranges: `tauri = "2"`, `axum = "0.8"`, etc.), `Cargo.lock` (currently resolves tauri 2.12.7, axum 0.8.9, tower-http 0.6.11, reqwest 0.12.28, tokio 1.54.1), `scripts/fetch_llama.sh:5-20` (downloads a GitHub release with `curl`, no checksum or signature check), `:22-27` (executes the unpacked binary from a user-writable directory) | A compromised dependency update or release artifact could introduce code execution or data exfiltration into a local, sensitive app. | Commit and review `Cargo.lock`, run `cargo audit`/`cargo deny` in CI, pin exact versions for release builds, verify SHA-256 and publisher signature for the llama.cpp archive, refuse to execute binaries from user-writable locations without verification, and vendor or notarize the pinned engine build. |
| 15 | Medium | Future LAN/server mode is plausible but has no security gate | `src/settings.rs:15-21` (`host`, `server_running`, `server_port` fields), `src/main.rs:13-27` (`server_status` reports `host`), `tests/server_mode.rs:1-43` (tests only loopback), `src/api/server.rs:33-45` (host hardcoded to loopback today) | If a future change wires `settings.host` to `0.0.0.0` while keeping CORS Any and no auth, every finding above becomes remotely reachable. | Make non-loopback binds impossible without explicit opt-in plus mandatory auth, origin/Host checks, rate limits and a visible "LAN mode" indicator. Add tests that assert failure to bind non-loopback when auth is disabled. |
| 16 | Low | `withGlobalTauri` widens the value of any webview XSS | `tauri.conf.json:10`, `frontend/app.js:16-27` | Injected script can call registered commands (`src/main.rs:48-54`) directly. | Remove `withGlobalTauri` if not needed, or rely on CSP plus finding 4's fix and keep the command set minimal and input-validated. |
| 17 | Low | Chat input is text-only but image handlers remain active | `frontend/index.html:40-41` (hidden input/button), `frontend/app.js:237-240` (text-only API mapping), `:651-663` (FileReader to data URL), `:187-195` (`img.src` from stored data) | If the attach UI is re-enabled without review, arbitrary local image bytes can enter the message render path and future API payloads. | Remove or guard the dormant handlers until an image pipeline with type/size limits and safe rendering exists; add `img-src` restrictions (Section 4.1). |

## 4. Concrete recommended defaults

These are proposals for follow-up work; no configuration was changed by this audit.

### 4.1 Tauri CSP for this frontend

Verified facts that drive the string: `frontend/index.html:7,87-88` loads `/app.css`,
`/markdown.js` and `/app.js` from the bundled origin; there are no inline `<script>` or `<style>`
blocks; the UI fetches `http://127.0.0.1:<dynamic port>` (`frontend/app.js:12-27`); Tauri IPC needs
`ipc:` / `http://ipc.localhost` in `connect-src`. Tauri v2 injects hashes/nonces for bundled assets
at build time, so `'self'` is sufficient for local scripts and styles.

Proposed `tauri.conf.json` value (replace `"csp": null`):

```json
"security": {
  "csp": "default-src 'self'; connect-src 'self' ipc: http://ipc.localhost http://127.0.0.1:* http://localhost:*; img-src 'self' asset: http://asset.localhost data: blob:; style-src 'self'; script-src 'self'; font-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
}
```

Notes: `http://127.0.0.1:*` is required because the API may fall back to an ephemeral port
(`src/api/server.rs:38-43`). `data:` in `img-src` is only needed while the dormant image attach code
exists; drop it when that code is removed. Do not add `'unsafe-inline'` to `script-src`; if a future
Tauri-injected inline script is blocked, confirm the build-time nonce/hash is present rather than
weakening the policy. `frame-ancestors` may be ignored when CSP is delivered via a meta tag; keep it
as defence in depth. Validate with a real `tauri build` before relying on this string.

### 4.2 CORS allowlist

Replace the `Any` layer in `src/api/server.rs` with an explicit list. In tower-http 0.6 (resolved
version 0.6.11), `AllowOrigin::list` accepts `HeaderValue`s:

```rust
use axum::http::{
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE},
    HeaderValue, Method,
};
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};

let allowed = [
    "tauri://localhost",          // macOS / iOS webview origin
    "http://tauri.localhost",     // Windows / Android webview origin
    "https://tauri.localhost",
    "http://127.0.0.1:1420",      // loopback dev server, if used
    "http://localhost:1420",
]
.into_iter()
.map(HeaderValue::from_static)
.collect::<Vec<_>>();

CorsLayer::new()
    .allow_origin(AllowOrigin::list(allowed))
    .allow_methods([Method::GET, Method::POST])
    .allow_headers([ACCEPT, CONTENT_TYPE, AUTHORIZATION])
    .max_age(Duration::from_secs(600));
```

Add a server-side middleware that rejects unexpected `Origin` values outright and rejects `Host`
headers other than `127.0.0.1:<port>` / `localhost:<port>` while in loopback mode. CORS is not an
authorization mechanism: non-browser clients can set any `Origin`, so the auth in 4.3 is still
required. If the webview is observed using another origin on a target platform, add that exact
origin rather than falling back to `Any`.

### 4.3 Authentication for current and future LAN mode

- Loopback today: introduce a per-install random token (32 bytes from a CSPRNG, base64url) kept in
  the macOS Keychain, optionally required for mutating routes first (`/api/settings`,
  `/api/models/load`, `/api/models/unload`) and then for all routes.
- Bearer token in `Authorization: Bearer <token>` on every request; never in query strings, URLs,
  fragments, or cookies. This keeps CSRF from being a separate class of bug.
- Compare tokens in constant time; return 401 with no body detail; rate-limit failures; do not log
  tokens or full request headers.
- LAN mode must be opt-in per session with a confirmation that names the interface and URL. Bind
  non-loopback only when auth is enabled; generate or rotate the token on enable, on disable, and on
  suspected exposure; show a persistent "LAN mode active" indicator.
- Prefer scoped tokens (`chat`, `models:read`, `settings:write`, `logs`) and per-client revocation;
  never let a chat-only client change `llama_server_path`. Add request size limits and per-token
  rate limits for `/v1/chat/completions`.
- Keep `Origin`/`Host` validation in LAN mode as DNS-rebinding defence, and consider mTLS or a
  pairing flow for higher-trust networks.

## 5. Prioritized worklist

**Do now (loopback build)**

1. Replace CORS `Any` with the 4.2 allowlist and add `Origin`/`Host` rejection.
2. Fix the Markdown attribute-injection sink (findings 4/5) and set the 4.1 CSP; add XSS regression tests.
3. Remove the unauthenticated ability to set `llama_server_path` and `auto_start_llama`; require explicit UI confirmation for binary changes and auto-start.
4. Gate `/api/logs` and inventory paths; redact absolute paths; add a "clear chats" action.
5. Tighten settings file creation to `0600` with atomic writes.

**Before any LAN/server mode**

6. Implement the token auth design from 4.3 across all HTTP routes; add tests that refuse non-loopback binds without it.
7. Add exclusive single-instance locking and correct PID-file ownership/reaping.
8. Add rate limits, request size limits, and timeouts to the chat proxy; verify the engine responder belongs to the spawned child.
9. Verify downloaded engine binaries and model files (hash/signature, path constraints).

**v1.0 hardening**

10. Run `cargo audit` / `cargo deny` in CI; pin release dependencies and the llama.cpp build; document update policy.
11. Replace substring PID matching and `PATH`-resolved `ps`/`kill` with robust process identity checks.
12. Decide and document chat retention (ephemeral vs persistent), log retention, and a minimal-permissions Tauri command surface; remove dormant image handlers or harden them.
13. Re-run this baseline against the final release build, including a real webview CSP check and an end-to-end browser CORS/rebinding test.

## 6. Verified vs inferred

**Verified directly from code or local execution**

- Loopback-only bind for API (`src/api/server.rs:38,42`) and engine (`src/backend/llama.rs:30-31`).
- CORS `Any`/`Any`/`Any` (`src/api/server.rs:94-99`); CSP null (`tauri.conf.json:21-23`); no auth layer on the router (`:80-100`).
- No single-instance lock; PID-file reaper only (`src/main.rs:55-66`, `src/backend/pidfile.rs:103-145`).
- Logs are an in-memory ring buffer (`src/logs.rs:14,24-40`) exposed by `/api/logs` (`src/api/server.rs:139-142`).
- Chats are written to `localStorage` (`frontend/app.js:58-81,115-126,165,395`); image data URLs are excluded; the image button/input are hidden (`frontend/index.html:40-41`).
- Markdown renderer emits attacker-controlled attributes into `href`: locally reproduced with Node against `frontend/markdown.js:19-23`; sinks are `frontend/app.js:204,368,390`.
- Settings use `fs::write` with default mode and simple validation/merge (`src/settings.rs:104-114,118-136,160-176`).
- PID reaper uses `ps` and `kill` from `PATH` and substring command matching (`src/backend/pidfile.rs:56-87,124-143`).
- Engine spawn uses `Command::new(...).args(...)` with no shell and a bind/drop port preflight (`src/backend/llama.rs:51-71`), and readiness trusts any 200 on `/health` while the child is alive (`:116-148`).
- `Cargo.toml:7-21` uses version ranges while `Cargo.lock` pins exact versions; `scripts/fetch_llama.sh:5-20` performs an unchecked release download.
- The inventory artifact contains absolute home paths, surfaced by `/api/models` (`src/models.rs:71-82,144-186`, `src/api/server.rs:149-156`).
- No telemetry/cloud endpoints in `src/` or `frontend/app.js`; outbound HTTP is loopback only.

**Inferred / not exercised end-to-end**

- Actual exploitability and impact of a DNS-rebinding or cross-origin page against a running app; depends on browser behaviour and victim interaction.
- Whether a local model can be induced to emit the exact Markdown payload; depends on model output and prompt injection.
- Whether the proposed CSP string renders correctly in the shipped WKWebView build; must be validated with a real build.
- Whether a hostile GGUF can trigger memory-safety issues in the pinned llama.cpp build; depends on native parser behaviour.
- Whether `PATH` hijack, PID reuse, or port-TOCTOU is reachable on a given machine; depends on local environment and timing.
- Concrete file permissions after `fs::write`; depends on umask and directory ACLs.
- Effects of a second instance in practice; the code path is visible, but no two-instance run was performed.
