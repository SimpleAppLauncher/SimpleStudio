# SimpleStudio

**A lightweight, local-first LLM studio for macOS.**

SimpleStudio runs language models on your Mac and keeps every prompt on your
machine. It uses [llama.cpp](https://github.com/ggml-org/llama.cpp) for GGUF
models and [MLX](https://github.com/ml-explore/mlx) for MLX models, then gives
you a small chat window and a local OpenAI-compatible API.

Built with Tauri 2 and the system WKWebView. No bundled Chromium, no Electron,
no Node runtime, no account, no telemetry.

**Status: v0.1.0 — Beta.** Everything before v0.1 was alpha. v0.1.0 is the
first beta, which means it works, but rough edges are expected.

![SimpleStudio screenshot](docs/screenshot.png)

> The image above is a placeholder. To use a real screenshot, replace
> `docs/screenshot.png` with your image (1600×1000 works well) and commit it.

---

## This project needs users and help

SimpleStudio is an ambitious project, and it is being built in the open by a
very small team. It needs users who will try it and say what breaks, and it
needs people who can help fix those things.

If you can write Rust, JavaScript, CSS, documentation, tests, or packaging
scripts — or if you just have a Mac and some free time — you are welcome here.
No contribution is too small. A bug report with a screenshot is genuinely
useful.

If the project is useful to you, please star the repository. That is the
cheapest way to help other people find it.

---

## Install

Download the latest build from the
[**Releases**](https://github.com/SimpleAppLauncher/SimpleStudio/releases) page:

- **DMG** — open it, drag `SimpleStudio.app` into `Applications`.
- **PKG** — double-click it and follow the installer.

Both artifacts are under 500 MB.

### First launch (important)

The current build is **ad-hoc signed, not notarized by Apple**. macOS will
probably block it the first time. This is expected for an early open-source
build.

To open it anyway:

1. Right-click (or Control-click) `SimpleStudio.app` in `Applications`.
2. Choose **Open**.
3. Click **Open** again in the dialog.

Or remove the quarantine flag from Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/SimpleStudio.app
```

A signed and notarized build is on the roadmap. Until then, only download
SimpleStudio from this repository's Releases page.

### Requirements

- macOS 11 or later
- Apple Silicon (arm64)
- A local model file (GGUF or MLX)
- For GGUF: a `llama-server` binary from llama.cpp
- For MLX: a Python environment with `mlx-lm` installed

SimpleStudio does **not** bundle models or model weights. You point it at files
you already have.

---

## First run

1. Open **Settings** (the gear icon).
2. Set the path to your `llama-server` binary.
   - If you use LM Studio, it is usually under
     `~/.lmstudio/llama/llama-*/llama-server`.
   - Otherwise, build or download llama.cpp and point at its `llama-server`.
3. Set your model directory. The default is `~/.lmstudio/models`.
4. Pick a model from the dropdown, click **Load**, and start chatting.
5. Optional: for MLX models, set the path to a Python executable that has
   `mlx-lm` installed, then choose an MLX model.

Settings and chats stay on your Mac:

- Settings: `~/Library/Application Support/SimpleStudio/settings.json`
- Logs: `~/Library/Application Support/SimpleStudio/logs/`

---

## Local API

SimpleStudio starts a small server on loopback only:

```text
http://127.0.0.1:1234
```

Endpoints:

- `GET /api/status` — health and port
- `GET /api/models` — model inventory
- `POST /v1/chat/completions` — OpenAI-compatible chat completions
- `GET /v1/models` — OpenAI-compatible model list

The port can be changed in Settings. The server binds to `127.0.0.1` and is not
exposed to your network. There is no API key because there is no remote access;
do not expose the port through a tunnel or proxy.

Example:

```sh
curl http://127.0.0.1:1234/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"local","messages":[{"role":"user","content":"Hello"}]}'
```

---

## Build from source

You need macOS, the Xcode Command Line Tools, and Rust.

```sh
git clone https://github.com/SimpleAppLauncher/SimpleStudio.git
cd SimpleStudio
cargo build --release
./scripts/build_macos_release.sh
```

The script builds the `.app`, ad-hoc signs it, and writes the `.dmg` and `.pkg`
into `dist/`. It does not require the `tauri` CLI.

For development:

```sh
cargo run
```

The frontend lives in `frontend/`; `frontend/dist/` is what the binary embeds.
After editing frontend source, copy the changed files into `frontend/dist/`
before rebuilding, or use the existing sync step in your workflow.

Run the tests:

```sh
cargo test
node --test frontend/app_test.mjs frontend/markdown_test.mjs
sh tests/frontend_real.sh
```

---

## What works today

- Local GGUF chat through llama.cpp
- Local MLX chat through `mlx-lm`
- Streaming responses
- Multiple chats, stored locally
- Theme switching (dark / light / auto)
- Engine logs in the app
- Local OpenAI-compatible API
- Settings for engine paths, ports, and threads

## Known limitations

- The build is not notarized, so Gatekeeper needs a manual override.
- No auto-update yet.
- No built-in model downloader. Bring your own model files.
- GGUF architecture support is pinned to the llama.cpp build the app targets.
  A model with a very new architecture may not load until the pin is updated.
- MLX requires a Python environment you set up yourself.
- Text only. Image input is not enabled.
- macOS arm64 only.
- The local API has no authentication. It is loopback-only by design.

## Roadmap

- Signed and notarized releases
- A first-run setup wizard
- Model download and rescan
- A proper backend abstraction so new engines are not copy-paste
- Better chat management (rename, delete, export)
- UI polish and accessibility work
- More automated tests, including a real browser test

---

## Privacy

SimpleStudio is local-first. Your chats, settings, logs, and model files stay on
your computer. There is no account, no cloud upload, no tracking, and no ads.
See [PRIVACY.md](PRIVACY.md) for the full notice.

## License

MIT. See [LICENSE](LICENSE).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) for the development setup, test
commands, and pull-request guidelines. Small, focused pull requests are easiest
to review.

If you are not sure where to start, look for issues labeled `good first issue`
or `help wanted`. If there are none, ask. The project is desperate for help and
will happily point you at something useful.
