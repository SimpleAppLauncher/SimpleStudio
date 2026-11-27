# Legal and licensing baseline (checklist for SimpleStudio)

Status key: **DONE** = true in this repo today. **NOT DONE** = still open. **PARTIAL** = some work exists, but it is incomplete.

This is an engineering checklist, not legal advice. We make no claim of legal compliance or certification.

Replace every placeholder before any release: `[HOLDER]`, `[YEAR]`, `[VERSION]`, `[EFFECTIVE DATE]`, `[CONTACT]`, `[JURISDICTION]`.

## Facts verified for this checklist (as of this draft)

- No `LICENSE`, `NOTICE`, `COPYING`, privacy, terms, or SBOM file exists in the repo.
- `Cargo.toml` has package name/version/description but **no** `license` field. `tauri.conf.json` has `productName`, `version`, and `identifier` (`ai.simple-studio.macos`) but no license field.
- No telemetry, analytics, ads, API key, auth token, or cloud upload code was found.
- The API server binds `127.0.0.1` only (`src/api/server.rs`); no LAN bind is shipped.
- Chats are saved in the webview's `localStorage` (`frontend/app.js`, keys `simplestudio.chats`, `simplestudio.activeChat`); images are not persisted there.
- Logs are an in-memory ring buffer (`src/logs.rs`, 800 lines) plus a local rotating file sink (`simplestudio.log`, 5 MiB cap, 3 files) once `init_file_logging` runs.
- Models are local files (`artifacts/models-inventory.json` records paths plus `source`/`org`, but no license or upstream URL).

## Checklist

### 1. App license decision — NOT DONE

Choose one and record it:

- **MIT** — short, permissive; no NOTICE file required.
- **Apache-2.0** — permissive with an explicit patent grant; requires a `NOTICE` file.
- **Proprietary / closed source** — use `LicenseRef-Proprietary`; no public license grant; private distribution terms needed.

Decision not made. No `license` field in `Cargo.toml`, no `LICENSE` file.

### 2. Copyright holder and year — NOT DONE

Use `Copyright (c) [YEAR] [HOLDER]` in `LICENSE`, `NOTICE`, and any headers. Replace both placeholders with real values before release.

### 3. SPDX identifier — NOT DONE

Pick one SPDX ID and use it the same way everywhere (`Cargo.toml`, `NOTICE`, SBOM, docs). `MIT`, `Apache-2.0`, or `LicenseRef-Proprietary` depending on item 1. No SPDX ID is present today.

### 4. LICENSE / NOTICE files — NOT DONE

No `LICENSE` or `NOTICE` file at the repo root. Add `LICENSE` for any choice. Add `NOTICE` if Apache-2.0 or if third-party notices require one.

### 5. Third-party notices — NOT DONE

Direct dependencies in `Cargo.toml`: `tauri` 2, `tauri-build` 2, `axum` 0.8, `tower-http` 0.6, `tokio` 1, `serde` 1, `serde_json` 1, `reqwest` 0.12, `futures-util` 0.3, `anyhow` 1, `chrono` 0.4, `uuid` 1. `Cargo.lock` pins versions but carries no license text.

Need a generated notice file listing each crate, version, license, and source. Do not assume all are MIT; verify each from its manifest.

### 6. Model licenses and provenance — NOT DONE

`artifacts/models-inventory.json` lists six local models with paths, `source`, and `org`, but no license field and no canonical upstream URL. Add per-model license, upstream link, and allowed-use notes. Confirm the redistribution story: models and engines are outside the app bundle and excluded from the idle budget, so verify that no model weights ship with the app. Model makers' own terms apply to their files.

### 7. Asset licenses — NOT DONE

`icons/icon.png`, `assets/budget.md`, `frontend/*`, and `docs/*` have no license manifest or headers. Inventory each asset, its origin, and its license. Replace or license any third-party icon or artwork.

### 8. Trademark and branding — NOT DONE

Name `SimpleStudio`, identifier `ai.simple-studio.macos`. No trademark search has been done. Do not claim rights in "LM Studio" or other third-party marks. The handoff mentions a `docs/rename-checklist.md`; confirm whether it exists before relying on it.

### 9. Clean-room note — POLICY TO DOCUMENT

Add an explicit note: write original code; do not copy proprietary LM Studio code, binaries, or assets. Current code is original Rust/HTML/CSS/JS, and the app only reads a local LM Studio model folder (`~/.lmstudio/models`) as data, with `source: "lmstudio"` recorded in the inventory. No source audit has been performed, so do not claim a completed clean-room review. Keep a record of sources consulted.

### 10. SBOM — NOT DONE

No SBOM file exists. `Cargo.lock` is a lockfile, not an SBOM. Generate a CycloneDX or SPDX SBOM that includes licenses for direct and transitive dependencies, and regenerate it on dependency changes.

### 11. Contributor rights — NOT DONE

No `CONTRIBUTING` file, DCO sign-off, or CLA. Decide how contributions are accepted and make sure contributors grant rights that match the license chosen in item 1. Keep a record of accepted contributions.

### 12. Privacy and terms decision — PARTIAL

`PRIVACY.md` is drafted in this task with `[CONTACT]`, `[JURISDICTION]`, `[EFFECTIVE DATE]`, and `[VERSION]` placeholders. It has not been reviewed, published, or approved. No Terms of Service file exists. Decide whether Terms are needed. Fill all placeholders before release.

### 13. Export and encryption note — NOT DONE

No data export feature exists yet. No encryption at rest is implemented; do not advertise encryption. If the app adds export, sync, or any transfer of model weights across borders, review export-control and data-transfer rules first. The app is local-first and uploads nothing today.

### 14. Get counsel — NOT DONE

Have a qualified lawyer review the license choice, model licensing, notices, branding, and the final privacy notice before any public or commercial release. This checklist is not a substitute for that review.
