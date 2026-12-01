# Step 2 no-notarization + LM Studio-style rebuild Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship ad-hoc signed DMG/PKG without notarization, improve no-JS LM Studio-style downloader, add built-in server docs, rebuild artifacts.

**Architecture:** Keep current server-rendered `src/api/ui.rs`. Add small pure helpers and routes; no new API backend; no JS; no new dependency.

**Tech Stack:** Rust, Tauri 2, axum, existing no-JS HTML/CSS, `scripts/build_macos_release.sh`.

**Spec:** `docs/superpowers/specs/2026-11-28-step-2-lm-studio-rebuild-design.md`

## Global Constraints

- No JavaScript/Java. No `<script>`.
- No page-level scrolling; `.app-body` fixed viewport.
- No notarization, no Apple Developer $99/yr; ad-hoc signing.
- Keep DMG + PKG; artifacts <500 MB.
- No new third-party dependency.
- No push/merge/PR/upload without explicit authorization.
- No claim all models work; no unproven notarization/security claims.
- TDD: test first, watch RED, then minimal implementation, then GREEN + full suite.

## Review Focus

1. HF input edge cases: full URL, `owner/model`, trailing slash, query/fragment, extra path segments; sanitize safely.
2. Search/quantization: no hidden search; quant choices preserve repo/file; don't advertise unsupported model.
3. Models directory: comma-separated paths trimmed; empty ignored; no destructive writes.
4. Server docs: only actual `/v1` endpoints; no auth/Anthropic/remote claims.
5. Artifacts: no JS, no scroll, <500MB, ad-hoc signed, not notarized, checksums verified.

---

### Task 1: Downloader input + rendering helpers

**Files:**
- Modify: `src/api/ui.rs`
- Test: `src/api/ui.rs`

**Interfaces:**
- Produces: `fn normalize_hf_repo_input(input: &str) -> Option<String>`; `fn hf_model_url(repo: &str) -> String`.
- Consumes: existing `escape_html`, `encode_component`, `downloads`, `catalog`.
- Uses: `CatalogModel { name, repo, blurb, params, file, size, fit, alternatives }`.

- [ ] **Step 1:** Add failing test `hf_repo_input_accepts_keywords_urls_and_ids`. Assert keyword stays `None`, `owner/model` returns `Some`, full HF URL returns `Some`, extra path trimmed, invalid empty returns `None`. Run `cargo test hf_repo_input_accepts_keywords_urls_and_ids -- --nocapture`. Expected FAIL (missing helper).
- [ ] **Step 2:** Implement `normalize_hf_repo_input` minimal; `hf_model_url`. Use it in `download_search` and render a visible `Open repository` form. Run test. Expected PASS.
- [ ] **Step 3:** Add failing test `downloader_surfaces_visible_hf_search_and_quantization_choices`. Assert no need to open `<details>`; `action="/ui/download/search"`, `name="repo"`, `Q4_K_M` or `Other sizes`, `4-bit`, size. Run. Expected FAIL.
- [ ] **Step 4:** Adjust `download_html` markup + `src/api/ui.css`. Keep no-JS. Run test + `cargo test`. Expected PASS.
- [ ] **Step 5:** Commit `feat: make downloader LM Studio-style no-JS`.

### Task 2: Built-in server docs + models directory

**Files:**
- Modify: `src/api/ui.rs`, `src/api/ui.css`, `src/settings.rs`, `src/api/server.rs` if needed
- Test: `src/api/ui.rs`, `tests/frontend_real.sh`

**Interfaces:**
- Produces `fn server_docs_html(settings: &AppSettings) -> String`, route `GET /ui/docs`.
- `model_dirs` already `Vec<String>` in `AppSettings`.
- `set_settings` already persists arbitrary `model_dirs`; UI must send comma-separated values.

- [ ] **Step 1:** Add failing test `server_docs_lists_only_real_local_api_and_no_js`. Assert `/ui/docs`, `/v1/chat/completions`, `/v1/models`, `GET /api/status`, `GET /api/logs`, `POST /api/models/load`, `POST /api/models/unload`, no `<script`, no `api/v1`, no Anthropic, no auth token claim. Run. Expected FAIL.
- [ ] **Step 2:** Implement `GET /ui/docs`, `server_docs_html`, link `Server docs`. Run + full `cargo test`. Expected PASS.
- [ ] **Step 3:** Add failing test `models_directory_setting_is_trimmed_comma_separated_and_omission_safe`. Use `parse_model_dirs` helper. Run. Expected FAIL.
- [ ] **Step 4:** Implement `parse_model_dirs`, add `<textarea name="model_dirs">`; ensure `save_settings` sets `model_dirs`; no change if absent in API. Run + full `cargo test`. Expected PASS.
- [ ] **Step 5:** Commit `feat: add built-in server docs and models directory`.

### Task 3: Verification + artifacts + docs

**Files:** `README.md`, `docs/screenshot.png`, `dist/*`, maybe `docs/handoff.md`
- [ ] **Step 1:** Run `cargo fmt`, `cargo fmt --check`, `cargo clippy --lib --bins -- -D warnings`, `cargo test -- --test-threads=1`, `sh tests/frontend_real.sh`, `git diff --check`. Read outputs.
- [ ] **Step 2:** Run `sh tests/frontend_real.sh`. Expected no `<script>`, no `.app-body` scroll regression.
- [ ] **Step 3:** Update README screenshot section: `docs/screenshot.png` placeholder; step2 no-notarization; DMG/PKG; right-click Open; `xattr -dr com.apple.quarantine /Applications/SimpleStudio.app`. Do not invent screenshot.
- [ ] **Step 4:** Build `LLAMA_DIR=/Users/giathinh/code/SimpleStudio/assets/llama ./scripts/build_macos_release.sh`. Expected `dist/SimpleStudio.app`, DMG, PKG, `SHA256SUMS.txt`, ad-hoc app signature, unsigned PKG, no notarization.
- [ ] **Step 5:** Verify sizes <500MB, `codesign --verify --deep --strict`, `hdiutil verify`, record `pkgutil --check-signature` PKG `no signature`, `cd dist && shasum -a 256 -c SHA256SUMS.txt`.
- [ ] **Step 6:** Real-app smoke on fresh HOME if possible; no GUI visual claim. State what wasn't checked.
- [ ] **Step 7:** Commit docs. Rebuilt artifacts stay local `dist/`; no upload. Final review + finishing branch. Report exact paths/sizes, tests, no notarization, unverified GUI.
