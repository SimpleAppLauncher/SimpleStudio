# SimpleStudio

A lightweight local LLM studio for macOS (Apple Silicon). Tauri 2 uses the
system WKWebView — no bundled Chromium, no Electron, no Node, no bundlers.
The host side is Rust (axum + Tauri commands); the UI is plain HTML/CSS/JS.

## Plan summary

- **V1 goal:** LookAtMyQuant end-to-end — point at a local model directory,
  pick a model, chat with it, keep everything on-device.
- **Step 0–1 (this scaffold):** project skeleton, Tauri shell, settings file,
  budget targets, and an axum API stub. No server is started yet.
- **Step 2:** start the axum server from Tauri and connect the UI to it.
- **Step 3:** model discovery from configured `model_dirs`.
- **Step 4:** backend adapters (external processes) and `/v1/chat/completions`.
- **Step 5:** LookAtMyQuant-specific flow and polish.

## Layout

```
Cargo.toml            Rust manifest (Tauri 2 + axum)
build.rs              tauri-build entry point
tauri.conf.json        Tauri 2 config (frontendDist = frontend/dist)
src/main.rs            Tauri entry + commands: get_settings / set_settings / server_status
src/settings.rs        JSON settings store in ~/Library/Application Support/SimpleStudio
src/api/server.rs      axum route stubs (also exposed as /v1/*)
frontend/              vanilla UI source (dist/ holds the served copies)
scripts/measure.sh     RAM + storage measurement helper
assets/budget.md       resource budget one-pager
```

## Build & run

```sh
cd ~/code/SimpleStudio
cargo build                # compile the Rust host
cargo install tauri-cli    # one-time, if `tauri` is not installed
tauri dev                  # run the Tauri app in development
```

> The project keeps `Cargo.toml` and `tauri.conf.json` at the repository root.
> Tauri CLI conventionally looks for `src-tauri/tauri.conf.json`; if your CLI
> version requires that layout, pass `--config tauri.conf.json` or move the
> Rust files into `src-tauri/`. The `generate_context!()` macro resolves the
> config relative to the Cargo manifest, so `cargo build` works as-is.

## Budget

Idle RAM ≤200 MB, idle storage ≤300 MB — see `assets/budget.md` below.
Engines and models live outside the app bundle and are excluded from the idle
budget.
