# SimpleStudio backlog and requirements status

Status: living document. Last updated 2026-11-27.
This file exists so nothing discussed is silently dropped. It is a plan, not a claim that
anything below is built. `DONE` means verified in this repo; `OPEN` means not built.

## Current verified state (2026-11-27)

- Rust suite: 40 library tests + 26 integration tests, all passing.
- Frontend: app tests and Markdown XSS tests pass; contract script run at session end.
- llama.cpp GGUF chat works with LFM3-1.7B and LFM3-Omni-2B. Inkling is unsupported by
  the pinned b12359 build (`inkling2_loop`) and must not be loaded.
- MLX models are discovered but not runnable yet.
- Chats persist in the webview's `localStorage`; images are not persisted and the image
  button is hidden.
- API binds loopback only; no auth token yet.

## Done this session (top 5 foundation)

| Item | Status | Evidence |
| --- | --- | --- |
| Git version control | DONE | repo initialized; baseline commit `9b6f0e8`; `.gitignore` |
| Persistent logs with rotation | DONE | `src/logs.rs`; 5 MiB, 3 files; `/api/logs` still reads memory |
| Single-instance enforcement | DONE | `src/single_instance.rs`; lock held before engine reaping |
| Secure defaults (CORS + CSP) | DONE | CORS allowlist in `src/api/server.rs`; strict CSP in `tauri.conf.json` |
| Privacy + legal baseline docs | DONE (draft) | `PRIVACY.md`; `docs/legal-baseline.md`; placeholders remain |
| Markdown XSS fix | DONE | `frontend/markdown.js` + `frontend/markdown_test.mjs` |
| Settings 0600 + atomic write | DONE | `write_atomic` in `src/settings.rs` |

## Must do later — pinned

### Security and privacy (highest priority before server mode)

- [ ] Per-install API token / auth for all routes; store in macOS Keychain, never JSON.
- [ ] Server-side `Origin` and `Host` validation (CORS alone is not authorization).
- [ ] Remove/guard unauthenticated `POST /api/settings` ability to set `llama_server_path`
      and `auto_start_llama`; require explicit UI confirmation.
- [ ] Gate `/api/logs`; redact home paths, tokens, and prompt-derived text; cap line length.
- [ ] Redact absolute model paths from `/api/models` and the inventory artifact.
- [ ] Verify the strict CSP in a real Tauri build; add a real-webview smoke test.
- [ ] Request body limits, timeouts, rate limits for `/v1/chat/completions`.
- [ ] Verify engine/model downloads (SHA-256/signature); `cargo audit` + `cargo deny` in CI.
- [ ] Replace `ps`/`kill`-via-`PATH` reaper with robust process identity (start time/argv).
- [ ] Verify `/health` responder belongs to the spawned child (port TOCTOU).
- [ ] Remove or fully harden dormant image handlers.
- [ ] Chat retention/clear/export controls; decide ephemeral mode.
- [ ] Add LICENSE, NOTICE, SPDX, SBOM, third-party notices, model licenses/provenance,
      asset licenses, trademark/branding decision, contributor rights.
- [ ] Fill privacy placeholders `[CONTACT]`, `[JURISDICTION]`, `[EFFECTIVE DATE]`,
      `[VERSION]`, `[HOLDER]`, `[YEAR]`; add kid comprehension test; counsel review.
- [ ] No telemetry by default; if ever added, opt-in + retention + rights.

### Core v0.1 features still open

- [ ] MLX backend for the 3 on-disk MLX models.
- [ ] `niko1221/strata` backend — immediately after MLX, before additional GGUF work,
      Ollama, vLLM, HF store, etc. Not yet verified: format, binary/package, license,
      platform, architecture. Check before implementing.
- [ ] Additional GGUF work: newer llama.cpp, more architectures, store/download flow.
- [ ] Ollama backend.
- [ ] vLLM backend.
- [ ] Hugging Face store with provenance/license display and verified downloads.
- [ ] Remote-server sharing (explicit opt-in, auth, per-user isolation).
- [ ] Image chat (honest state; never silently drop images).
- [ ] Auto titles.
- [ ] Songe downloader integration (optional component).
- [ ] Optional efficient Memory layer (#6): off by default; tiny token budget (default
      256–512, proportional cap, inject nothing when tight); relevant top-k facts only;
      local-only; inspect/edit/delete/export; no raw-chat recall; no extra LLM call by
      default; prompt-injection safe; token-budget tests at 1k/4k/8k contexts.
- [ ] Safe default model; never default to an unsupported model.
- [ ] RAM/context watchdog and resource guardrails.
- [ ] Persisted chat store beyond localStorage (export/delete/retention) if required.

### Packaging, quality, operations

- [ ] DMG, real icon, `bundle.active=true`, signing, notarization, update policy.
- [ ] Real-browser/webview tests; human click-through checklist.
- [ ] Mutation-check every new guardrail; keep adversarial tests.
- [ ] CI: build, test, clippy, fmt, contract, security audit, docs checks.
- [ ] Accessibility (keyboard, screen reader, contrast, focus, reduced motion, scaling).
- [ ] i18n/RTL/Unicode.
- [ ] Backups, migrations, downgrade safety, uninstall/data deletion.
- [ ] Enterprise/SSO/multi-user decision; if no, document that it is single-user.
- [ ] SOC2/ISO-style controls only if pursuing enterprise; incident response; vendor review.
- [ ] Terms of service if any service exists; otherwise state local-only clearly.
- [ ] Export-control/encryption review before distributing security code broadly.
- [ ] Accurate docs: changelog, known issues, limitations, support/security contact.

## Ordering (agreed direction)

1. Existing GGUF/llama.cpp baseline (already built; cannot be un-ordered).
2. Core reliability and security hardening.
3. MLX.
4. `niko1221/strata`.
5. Additional GGUF work.
6. Optional efficient Memory layer.
7. Ollama / vLLM / HF store / remote / images / titles / Songe.
8. v1.0 large-company requirements.

## Rules for this file

- If work is skipped, add it here with the reason.
- Do not mark an item DONE without a test or verified manual evidence.
- Update `docs/handoff.md` at the end of each session.
