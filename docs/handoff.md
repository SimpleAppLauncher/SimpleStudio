# SimpleStudio — session handoff

Append one entry per working session. Keep it short.

## S1 — 2026-11-24

Done:
- Launched the real Tauri app (`cargo run`) and verified the window renders.
- Fixed webview↔API integration: UI now calls `http://127.0.0.1:<port>` using
  `server_status` via `window.__TAURI__` (`withGlobalTauri: true`), plus a CORS
  layer on axum (`access-control-allow-origin: *`, loopback-only server).
- API server falls back to an ephemeral port when the configured port is busy
  (LM Studio owns 1234 by default).
- UI renders `reasoning_content` deltas (LFM3 emits ~1082 reasoning chunks
  before 4 content chunks; previously the window looked frozen).
- `/v1/models` sorts GGUF before MLX so the default selection is runnable.
- Tests added: CORS/preflight, busy-port fallback, GGUF-first ordering,
  frontend absolute-base contract. Each was mutation-checked (fix removed ->
  test fails -> fix restored).
- `docs/rename-checklist.md` generated (60 occurrences, SimpleStudio ->
  SimpleStudio); rename not applied yet.

Broken / known:
- No UI to load/stop models yet; smoke test relied on `auto_start_llama: true`
  + `last_llama_model_path` in settings. S2 must add Load/Stop.
- Image attach button collects images but they are never sent; hide it.
- llama-server stderr goes to /dev/null; no logs surface (S4 logs drawer).
- Aborting a stream client-side (curl `head`) left llama-server returning
  `Compute error` until restart — backend slot poisoning; needs handling.
- Force-quitting the app once left `llama-server` orphaned; verify kill-on-quit.
- Default model is Inkling GGUF (unsupported arch by llama.cpp b12359); needs a
  "can't run" badge and a sane default (loaded model).
- Synthetic keystrokes into the webview are blocked by macOS TCC, so UI typing
  still needs one manual check.

Tests (end of session):
- lib 21/21, api_real 4/4, server_mode 1/1, pm_real 2/2, llama_real 1/1,
  stream_real 1/1, gguf_llama 3/3 (Inkling skipped), frontend_real PASS.
- App idle memory observed: ~34.6 MB (budget 200 MB).

Next: S2 — settings page (path/port/threads, backend as source of truth) +
model list with Load/Stop and runnability badges.

## S2 — 2026-11-25

Done:
- Renamed the project to SimpleStudio (S0): crate, identifier
  `ai.simple-studio.macos`, UI strings, env vars, settings dir. Old
  `~/Library/Application Support/LiteStudio/settings.json` is read once and
  migrated to `SimpleStudio/settings.json`. Backup of the pre-rename tree:
  `$TMPDIR/simplestudio-pre-rename.tgz`.
- Model manager: `GET /api/models` now returns `{llama_build, models, loaded}`
  with per-model `runnable`/`reason`/`weights_path`; `POST /api/models/load`
  and `POST /api/models/unload`. Runnability comes from the exact
  architecture list of llama.cpp b12359 (172 names, verified against
  `llama-arch.cpp`; see `docs/llama-arch-support.md`). mmproj/clip files are
  never chosen as chat weights.
- Chat without a loaded model returns 409 `{error:{code:"no_model"}}` instead
  of the old 503 stub.
- Settings: `/api/settings` validates ports (1–65535, must differ) and threads
  (1–256); failed merges no longer mutate saved settings. New settings dialog
  in the UI (llama path/port, threads, API port, auto-start) with a restart
  hint for the API port.
- UI: Load/Stop button with loaded-state dot, unsupported models labelled with
  the reason, no-model empty state, chat blocked until a model is loaded,
  text-only messages (image attach hidden until the pipeline exists).
- Tests: Rust 48/48 (lib 27, api_real 4, api_surface 11, server_mode 1,
  llama_real 1, stream_real 1, pm_real 2, gguf_llama 1), frontend node 7/7,
  `tests/frontend_real.sh` PASS. Mutation-checked: allowing unsupported
  architectures and changing the `no_model` code both turn tests red.
- Real app E2E on port 49980 (1234 busy): inventory → load LFM3-1.7B →
  streamed reasoning+content → second load 409 → unload → chat 409. Idle app
  RSS 97 MB (debug build).

Known / next:
- Inkling GGUF still cannot run (architecture absent from b12359).
- MLX models remain listed but not runnable until S6–S8.
- Client abort can still poison the llama-server slot; logs still go to
  /dev/null; force-quit can orphan llama-server (S4/S5).
- Repo folder is still `~/code/LiteStudio`; rename to `~/code/SimpleStudio`
  when convenient.
- Settings left as: auto_start off, last model LFM3-1.7B, llama port 1245.

## S3 — 2026-11-26

Done:
- Repo folder moved to `~/code/SimpleStudio`.
- Abort investigation (no code change): aborting a streamed request does **not**
  poison `llama-server`. Direct and through the app proxy it logs
  `srv stop: cancel task`, releases the slot, and the next request returns 200
  in ~0.25s. The S1 note about a poisoned slot was wrong or transient.
- Logs: `src/logs.rs` keeps an 800-line ring buffer; engine stdout/stderr are
  piped into it instead of /dev/null. `GET /api/logs?limit=N` returns
  `{lines:[{ts,source,line}]}`; the sidebar "Logs" button opens a drawer that
  polls every 2s and can copy the buffer.
- Orphans: `src/backend/pidfile.rs` records `{pid,port,binary,model_path}` in
  `llama.pid` under the app data dir. On startup the app reaps a leftover
  engine only when the process is alive, its command line contains the
  configured binary, `--port`, and the recorded port (zombies count as dead;
  SIGTERM then SIGKILL). Unrelated/recycled PIDs are never killed.
- Crashes: `ProcessManager::reconcile()` clears stale records when the engine
  died; `/api/models` reports `loaded: null`, `/api/backends` is empty, and a
  fresh load works without duplicate entries. Crash is logged.
- Tests: Rust 54/54 (lib 32, api_surface 12, api_real 4, gguf 1, llama 1,
  pm 2, server_mode 1, stream 1), frontend node 8/8, `frontend_real.sh` PASS.
  Mutation-checked: disabling the PID match killed the unrelated-process test;
  skipping the record clear killed the reconcile test.
- Real E2E: load → logs show engine output → `kill -9` app → orphan confirmed →
  relaunch reaps it ("reaped orphan engine", old PID gone) → load/chat work →
  `kill -9` engine → models/backends empty → reload works, one record.

Known:
- SIGKILL still leaves the engine running until the next launch reaps it; this
  is the designed fallback. Normal quit kills it via `backend::shutdown()`.
- MLX backend still pending (S6–S8); Inkling GGUF remains unsupported.

### S3 adversarial round (same day)

The first S3 suite passed on the first try, so it was tightened until it failed.
Four real bugs surfaced and are fixed:

1. Concurrent `/api/models/load` calls all returned 200 (4/4). Losers raced past
   the "already loaded" check, readied against the winner's `/health`, and the
   registry replacement killed each other's engines. A global async start lock
   now serializes starts; losers get `409 {"code":"already_loaded"}`.
   Test: `tests/reliability.rs::concurrent_loads_have_one_winner_and_conflicts`.
2. A foreign `/health` on the configured port made a child that failed to bind
   look ready. `llama::start` now preflights the port (clear "already in use"
   error) and `wait_until_ready` aborts as soon as the child dies.
   Test: `load_fails_when_port_is_owned_by_another_server`.
3. The reaper trusted the *current* settings binary and ignored the model, so
   changing `llama_server_path` leaked orphans and a recycled PID could be
   killed for a different model. It now matches the recorded binary **and**
   model path from the PID file. Tests:
   `reaps_recorded_engine_even_if_settings_changed`,
   `does_not_reap_when_recorded_model_differs`.
4. A second app instance would reap the first instance's engine, and corrupt
   PID files lingered. `PidRecord` now stores `app_pid`; reaping is skipped
   while the owning app is alive, and unreadable PID files are removed.
   Tests: `does_not_reap_engine_owned_by_a_live_app`,
   `removes_a_corrupt_pid_file_without_killing_anything`.

Mutation checks (each mutation failed its test, then was restored): live-app
guard removed, port preflight removed, start lock removed, model identity
removed. Full suite after fixes: Rust 61 pass / 0 fail, frontend 8/8, contract
script PASS.

## S4 — 2026-11-27

Done:
- Git repo initialized with `.gitignore`; baseline commit `9b6f0e8`.
- Single-instance lock (`src/single_instance.rs`): second copy exits before it
  can reap the first copy's engine. Held for the whole process lifetime.
- Logs now also append to `~/Library/Application Support/SimpleStudio/logs/simplestudio.log`
  with 5 MiB rotation and at most 3 files. Disk writes are best-effort; the
  in-memory 800-line buffer and `/api/logs` still work. Tests cover disk append,
  double-init, rotation, and concurrent log tests are serialized.
- CORS is an explicit allowlist (`tauri://localhost`, `http://tauri.localhost`,
  `https://tauri.localhost`) instead of `*`; methods GET/POST/OPTIONS; only
  content-type is allowed. A hostile origin gets no allow-origin header.
- Strict CSP added to `tauri.conf.json` (no inline/eval scripts, no remote
  scripts, `object-src 'none'`, IPC + loopback API reachable).
- Markdown link attribute injection fixed (`frontend/markdown.js`): URLs are
  validated, quotes are escaped, `rel="noopener noreferrer"`; regression tests
  in `frontend/markdown_test.mjs` cover quotes, `javascript:`, `data:`, `file:`
  and escaped link text.
- Settings writes are atomic and mode 0600 on Unix (`write_atomic`).
- Drafted `PRIVACY.md`, `docs/legal-baseline.md`, `docs/security-baseline.md`,
  and the durable pin list `docs/backlog.md`.
- Subagents used: seaglass-alpha-free (logs), big-pickle (security audit),
  hy4-flash-free (privacy/legal docs). No stealth-named model exists; seaglass
  was the newest alpha.

Tests:
- `cargo test`: 40 lib + 26 integration, 0 failures.
- `node --test frontend/app_test.mjs frontend/markdown_test.mjs`: 16/16.
- `tests/frontend_real.sh`: PASS (also now runs the Markdown suite).
- Mutation checks (each failed its test, then restored): single-instance lock
  disabled, CORS evil origin allowed, CSP set to null, Markdown escaping
  removed, settings mode changed to 0644, log rotation disabled.
- Final commit: `ee38b74 feat: harden foundation with logs, single instance,
  CSP/CORS, and XSS fix`.

Known:
- No auth token yet. CORS/CSP reduce the browser attack chain, but a local
  process can still call the loopback API. `POST /api/settings` can still set
  `llama_server_path` / auto-start; this is pinned as high priority.
- Logs and `/api/models` still expose absolute paths.
- CSP has not been validated in a real Tauri build.
- MLX and `niko1221/strata` are not implemented. Inkling remains unsupported.
- See `docs/backlog.md` for everything deliberately deferred.

## S5 — 2026-11-27 (MLX)

Done:
- `src/backend/mlx.rs`: MLX adapter using `python -m mlx_lm server --model <dir>
  --host 127.0.0.1 --port <port>`. Health polling (180 s), piped stdout/stderr into
  the logs drawer, PID file, port preflight, child-liveness checks.
- Generic `EngineAdapter` in `src/backend/mod.rs`; one engine slot for llama.cpp or
  MLX. `manager` can start/stop/restart either format; `/api/backends` reports the live
  one.
- Settings: `mlx_python_path`, `mlx_port` (default 1246), `auto_start_mlx`,
  `last_mlx_model_path`; port-collision validation; venv resolution with
  `SIMPLESTUDIO_MLX_PYTHON` override.
- Model inventory: MLX models get runnability checks (weights dir, Python env,
  unsupported `inkling2_loop`). `LoadedModel` includes `engine`.
- UI: settings fields for MLX Python/port; MLX reasoning deltas (`delta.reasoning`)
  are shown like `reasoning_content`.
- `.gitignore` expanded for secrets, signing material, local data, model weights and
  Python venvs.
- Real E2E with `gemma-4-12B-it-qat-uncensored-heretic-mlx-4Bit`: load (HTTP 200),
  streamed chat through the app proxy, unload, force-quit leaves the MLX child alive,
  relaunch reaps it. 27B Ternary Bonsai not run; Inkling not run.

Bugs found by real E2E (all fixed):
1. MLX received the UI display name in `model`, so mlx-lm tried to download a
   nonexistent Hugging Face repo. The proxy now replaces `model` with the local model
   directory. Test: `proxy_replaces_the_display_name_with_the_local_model_path`.
2. MLX streams reasoning as `delta.reasoning`, not `reasoning_content`; the UI showed
   nothing. Frontend now accepts both. Test: "MLX-style delta.reasoning is shown...".
3. Stopping an engine left the dead adapter in the global slot; the next start replaced
   it, and its `Drop` deleted the **new** PID file. `manager::stop` now takes the
   engine slot before killing. Test asserts the slot is empty after stop.
4. A venv Python re-execs the framework interpreter, so `ps` does not show the venv
   path recorded at spawn. MLX PID records use the stable `mlx_lm` identity; reaper
   test covers this. PID-file removal is also PID-guarded so a stale adapter cannot
   delete a newer engine's file.

Tests:
- `cargo test`: 48 lib + 26 integration, 0 failures.
- `node --test frontend/app_test.mjs frontend/markdown_test.mjs`: 17/17.
- `tests/frontend_real.sh`: PASS.
- Mutation checks (each failed its test, then restored): MLX model-field override,
  `delta.reasoning` fallback, engine-slot release on stop, PID-guarded file removal.
- Final commit: see `git log` for the MLX commit.

Known:
- MLX server defaults `--allowed-origins` to `*`; it binds loopback only, but this is
  pinned in `docs/backlog.md`.
- 27B Ternary Bonsai is marked runnable but unverified; Inkling remains unsupported.
- UI visual redesign is still deferred by user request.

## S6 — 2026-11-28 (UI audit fixes and real settings recovery)

Done:
- Recovered the real settings file after tests had pointed `llama_server_path` at the
  fake Python backend. The app now loads LFM3 through the real llama-server again.
- Fixed test isolation: manager tests redirect `HOME` to a unique temp directory and
  serialize settings-reading tests; real settings are verified unchanged after a run.
- GGUF runnability now checks that `llama_server_path` points at an existing file.
  Without it, Load is disabled with a Settings hint instead of failing later.
- `/api/models/unload` now returns 500 `{code:"stop_failed"}` when the engine cannot be
  stopped; it no longer claims success.
- External Markdown links are intercepted and opened through a validated `open_url`
  Tauri command (http/https only, macOS `open`); the webview no longer navigates away.
- Chat HTTP errors are translated into actionable text (e.g. check the configured
  engine in Settings) instead of only `HTTP 501`.
- Reasoning is persisted with chats; localStorage quota failures are surfaced.
- Sidebar can be reopened after collapsing; collapsed state persists.
- Logs no longer force-scroll to the bottom; Copy has Copied/Failed feedback.
- MLX auto-start checkbox added; empty streams show feedback; unload failures are shown.
- App-like CSS: chrome is not selectable/draggable; messages and inputs remain selectable.
- Stop/model action is disabled while a response is streaming.
- Accessibility: focus-visible outlines, model select label, status `aria-live`, dialog
  labels.
- UI audit report (30 findings) delivered; visual redesign remains deliberately pinned.

Tests:
- `cargo test`: 51 lib + 1 bin + 26 integration, 0 failures.
- `node --test frontend/app_test.mjs frontend/markdown_test.mjs`: 21 app + 8 Markdown.
- `tests/frontend_real.sh`: PASS.
- Real E2E: app launched on 127.0.0.1:1234; loaded LFM3-1.7B; chat returned HTTP 200
  through the app proxy. (Response was reasoning-only because `max_tokens` was 24.)
- Mutation checks (each failed its test, then restored): GGUF binary gate, unload error
  status, external URL allow-list, test HOME redirect, sidebar restore, logs scroll,
  unload `res.ok`, error mapping, reasoning persistence, localStorage warning.

Known still open:
- No API auth/Origin/Host validation; settings API can still change the engine path.
- UI visual redesign, model rescan, load progress/cancel, settings active-engine warning,
  chat ordering/delete/rename, image pipeline, native shortcuts, error boundary.
- Real Tauri CSP and external-link behavior not manually clicked through.
- See `docs/backlog.md`.


---

## S6 — 2026-12-01

Changed:
- Replaced the single in-memory chat with a persistent conversation library. Chats are
  versioned JSON (`schema_version: 1`) under
  `~/Library/Application Support/SimpleStudio/chats/`, written atomically with `0600`.
- Added sidebar chat list, new chat, rename, delete (with confirm page), and export.
  Exports are generated server-side into `~/Downloads/SimpleStudio/` as JSON or Markdown.
- Added per-chat max tokens, temperature, and stop sequences.
- Fixed a correctness bug: failed generations no longer append the error text to the
  transcript. Errors appear as a transient page notice above the composer.
- Model load/unload keeps the current chat (`return_to`) and reports errors with the
  model name, architecture, pinned llama.cpp build (`b12359`), and recent engine output.
- Downloaded GGUF files are now header-checked before they are offered as runnable, so
  an unsupported architecture is blocked with an explicit, searchable message.
- Added hermetic real-model test guards and `.github/workflows/ci.yml` (fmt, lib/bin
  clippy, tests, contract script).

Tests:
- `cargo fmt --check`, `cargo clippy --lib --bins -- -D warnings`, `cargo test`, and
  `sh tests/frontend_real.sh` pass.
- Hermetic check: `HOME=<empty temp> cargo test --test llama_real --test stream_real
  --test gguf_llama` passes with SKIP lines.
- Fresh-HOME HTTP smoke: onboarding, chat creation, no-model error notice, rename,
  delete confirm, and export were exercised through the real server.

Still unverified / open:
- Real GUI visual and click-through pass (the automation helper was unavailable here).
- Notarization and signed releases.
- Clean-Mac install-to-first-chat timing.
- No streaming in the no-JS UI; no API auth yet.

---

## S7 — 2026-12-01 (step 1: first-run discovery and 60-second path)

Changed:
- Model discovery now runs at runtime. `src/models.rs` scans every folder in
  `Settings.model_dirs` (defaults: `~/.lmstudio/models` and
  `~/.cache/lm-studio/models`) for GGUF files, reads the header architecture, and
  merges the results with the dev inventory and downloaded models. This fixes the
  fresh-install case where the inventory artifact pointed at paths that only existed
  on the development Mac.
- Onboarding now shows how many local models were found and, when one is runnable,
  offers **Continue and start chatting**. That form posts the model name, loads it
  synchronously, and opens a new chat. If nothing is runnable it falls back to the
  normal setup text and the Model downloader.
- Added `scripts/first_run_smoke.sh`: temporary HOME, real app, onboarding, model load,
  one chat message, hard 60-second limit.

Measured:
- Apple Silicon / 16 GB, LFM3 Omni 2B (2.8 GB) already on disk: **2.3 s** from launch
  to the first saved assistant reply (2.1 s to load, 0.2 s to reply). Warm
  memory-mapped load; a model download is not included.

Tests:
- `cargo test --lib`: 119 passed.
- `sh tests/frontend_real.sh`: PASS.
- `cargo test --test api_surface`: 12 passed (CI no longer requires a local model).

Still open:
- True clean-Mac install (download DMG, first launch) was not timed; the smoke script
  measures a fresh app state with the model already on disk.
- No real GUI click-through; layout is verified structurally.
