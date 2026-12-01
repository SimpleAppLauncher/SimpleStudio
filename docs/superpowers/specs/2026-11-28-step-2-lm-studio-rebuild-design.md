# Step 2 no-notarization + LM Studio-style rebuild design

## Intent
Ship the current SimpleStudio as an unsigned/ad-hoc-signed macOS app, without an Apple Developer subscription, with a much better no-JavaScript model downloader and built-in server documentation. The user explicitly asked to finish step 2, rebuild everything, and show the result.

## Goals
- Keep DMG + PKG formats; rebuild `SimpleStudio.app`, `SimpleStudio-0.0.1.dmg`, `SimpleStudio-0.0.1.pkg`, checksums, under 500 MB.
- Ad-hoc sign; no notarization; clear Gatekeeper instructions.
- LM Studio-style downloader, still no JavaScript: visible Hugging Face search; keyword, `owner/model`, full `https://huggingface.co/...` URL; GGUF files; quantization choices; size; machine fit; recommended Q4_K_M/4-bit+; models directory setting; downloaded models.
- Server docs built in at `/ui/docs`, linked from the server `Developer` panel. Document actual SimpleStudio API only; do not claim unimplemented endpoints.
- Keep no-JS, no page scroll, existing routes and model picker behavior.

## Non-goals / anti-goals
- No Apple Developer, no notarization, no new signing requirement.
- No JavaScript/Java, no new third-party dependency.
- No full LM Studio clone: no Anthropic-compatible endpoint, no remote/network serving, no auth token, no SDK, no idle TTL/auto-evict, no download progress API, no MLX downloads. These are separate steps.
- No push/merge/PR/release upload without explicit authorization.
- No claim “all models work.” Only tested models are reported.

## Constraints
- Tauri 2 + Rust/axum server-rendered HTML/CSS; no `<script>`.
- Fixed viewport; internal scrolling only.
- Hermetic tests; no network in CI.
- `schema` and persistence formats unchanged.
- Real app verification honest: no GUI pixel proof unless actually inspected; no clean-Mac timing claim.

## Approaches considered
1. **Keep current two-pane downloader + add built-in docs + ship artifacts (chosen):** smallest change, honors no-JS, builds on curated HF catalog, no new deps.
2. **Recreate full LM Studio clone:** more visual, but large and risks unproven API claims; not honest for this step.
3. **Only rebuild step 2, skip B4 downloader changes:** contradicts explicit user request.

## Builder calls
- No-JS clone = improved current two-pane downloader, not pixel-perfect LM Studio.
- Built-in docs = a server-rendered `/ui/docs` page listing actual `/v1` endpoints and curl examples; not vendored LM Studio docs.
- Keep server semantics unchanged; “Start server”/“Stop server” controls loaded model engine, not a separate API server. API listener is always-on local.
- Models directory uses existing `AppSettings.model_dirs` (comma-separated), added to Settings; downloaded app models remain in `~/Library/Application Support/SimpleStudio/models`.
- No need for subagent; native execution.
