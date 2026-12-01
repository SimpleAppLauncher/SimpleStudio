# SimpleStudio

**A lightweight, local-first LLM studio for macOS.**

SimpleStudio runs language models on your Mac and keeps every prompt on your
machine. It uses [llama.cpp](https://github.com/ggml-org/llama.cpp) for GGUF
models and [MLX](https://github.com/ml-explore/mlx) for MLX models, then gives
you a small chat window and a local OpenAI-compatible API.

Built with Tauri 2 and the system WKWebView. The interface is rendered by the
Rust server as plain HTML and CSS: **no client-side JavaScript**, no bundled
Chromium, no Electron, no Node runtime, no account, no telemetry. Tauri still
uses the system webview, but the chat screen is a fixed viewport: the window
itself does not page-scroll.

**Status: v0.0.1 — Alpha.** Everything before v0.1 is alpha. v0.1.0 will be
the first beta. It works, but rough edges are expected.

![SimpleStudio screenshot](docs/screenshot.png)

> The image above is a placeholder. To use a real screenshot, replace
> `docs/screenshot.png` with your image (1600×1000 works well) and commit it.

---

## This project needs users and help

SimpleStudio is an ambitious project, and it is being built in the open by a
very small team. It needs users who will try it and say what breaks, and it
needs people who can help fix those things.

If you can write Rust, CSS, documentation, tests, or packaging scripts — or if
you just have a Mac and some free time — you are welcome here.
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

The current build has an **ad-hoc-signed app, an unsigned PKG, and no Apple
notarization**. macOS will probably block it the first time. This is expected
for an early open-source build.

To open it anyway:

1. Right-click (or Control-click) `SimpleStudio.app` in `Applications`.
2. Choose **Open**.
3. Click **Open** again in the dialog.

Or remove the quarantine flag from Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/SimpleStudio.app
```

There is no Apple Developer notarization requirement for this build. Only
download SimpleStudio from this repository's Releases page.

### Requirements

- macOS 11 or later
- Apple Silicon (arm64)
- A local model file (GGUF or MLX), or download one in the app
- GGUF models run with the bundled `llama-server`; no separate llama.cpp install
  is needed
- MLX models need a Python environment with `mlx-lm` installed

SimpleStudio does **not** bundle model weights. Open **Model downloader** in the
sidebar to browse a short, curated list ranked by how well each model fits your
Mac's memory, then download one. You can also point the app at files you already
have.

The downloader is a no-JavaScript, LM Studio-style page: search Hugging Face by
keyword, paste `owner/model`, or paste a full Hugging Face URL; choose the
recommended GGUF or another quantization; see file size and machine fit. Choose
4-bit (`Q4_K_M`/`Q4_K_S`/`IQ4_XS`) or higher when your Mac can handle it.
Downloaded models go to SimpleStudio's models directory; **Settings** can add
comma-separated local model directories. Only models supported by the bundled
llama.cpp or your MLX setup are marked runnable.

**Server docs** in the topbar **Developer** panel opens `/ui/docs`, a built-in
local page documenting the actual local API (`/v1`, `/api`, no client-side
JavaScript) instead of sending you only to external docs.

---

## First run

1. The first launch asks whether you are a **non-technical Mac user** or a
   **developer**. This only changes labels and how much engine detail is shown;
   you can change it later in **Settings**.
2. SimpleStudio scans `~/.lmstudio/models` and `~/.cache/lm-studio/models` for
   GGUF files, plus any folders you add in **Settings**. If it finds a supported
   model, setup shows the count and offers **Continue and start chatting**.
   That one click loads the model and opens a new chat.
3. If no model was found, open **Model downloader** in the sidebar. The page
   lists models suited to your Mac's memory, with a recommended size for each.
   Click **Download**. Models are saved under
   `~/Library/Application Support/SimpleStudio/models/`. An advanced search for
   any Hugging Face GGUF repository is available at the bottom of the page.
4. Pick the model in the model panel and click **Load** (setup does this for
   you when it found one).
5. Start chatting. The app ships with `llama-server`, so no separate engine
   install is required.
6. Optional: for MLX models, set the path to a Python executable that has
   `mlx-lm` installed, then choose an MLX model. You can also point Settings at
   an existing `llama-server` instead of using the bundled one.

### First-run timing

`scripts/first_run_smoke.sh` starts a real app with a temporary home directory,
completes setup, loads a model that is already on disk, sends one message, and
fails if the whole path takes more than 60 seconds.

On the development Mac (Apple Silicon, 16 GB) with the 2.8 GB LFM3 Omni model
already downloaded, the measured path was **2.3 seconds** from launch to the
first saved reply. That is a warm, memory-mapped load, not a cold download.
Downloading a multi-gigabyte model is limited by your network and is not part
of the 60-second target; the target is "the model is here, let me chat".

The UI is plain server-rendered HTML and CSS. Each action submits a form and
the Rust server renders the next page. There is no client-side JavaScript and
no streaming in this build.

Conversations persist on disk. **New chat** starts a fresh one; the sidebar
lists every saved chat. Each chat has a rename, delete, and export action.
Exports are written server-side to `~/Downloads/SimpleStudio/` as JSON or
Markdown. Chat settings for max tokens, temperature, and stop sequences are
saved with the conversation.

Settings and chats stay on your Mac:

- Settings: `~/Library/Application Support/SimpleStudio/settings.json`
- Chats: `~/Library/Application Support/SimpleStudio/chats/`
- Exports: `~/Downloads/SimpleStudio/`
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

The script fetches the pinned llama.cpp `llama-server` (about 41 MB), builds
the `.app`, ad-hoc signs it, and writes the `.dmg` and `.pkg` into `dist/`. It
does not require the `tauri` CLI. The fetched engine is cached in
`assets/llama/` and is not committed.

For development:

```sh
cargo run
```

The UI lives in `src/api/ui.rs` and `src/api/ui.css` and is rendered by the
axum server. `frontend/dist/` only contains the tiny no-JS loading page that
Tauri shows until the local server is ready.

Run the tests:

```sh
cargo test
sh tests/frontend_real.sh
```

---

## What works today

- Local GGUF chat through the bundled llama.cpp `llama-server`
- Local MLX chat through `mlx-lm`
- First-run onboarding for non-technical users and developers
- Server-rendered HTML/CSS interface with no client-side JavaScript
- Curated, memory-aware model catalog with Hugging Face GGUF downloads
- Model load and stop controls
- Persistent conversation library with rename, delete, and JSON/Markdown export
- Per-chat max tokens, temperature, and stop sequences
- GGUF architecture checks before a model is started
- Model load errors include the architecture, pinned llama.cpp build, and recent
  engine output so the message can be searched online
- Theme setting (system / light / dark / high contrast)
- Engine logs in the app
- Local OpenAI-compatible API
- Settings for engine paths, ports, and threads

## Known limitations

- The build is not notarized, so Gatekeeper needs a manual override.
- No streaming responses in the no-JS UI yet.
- Errors are shown as a page notice, not as a fake assistant reply; a failed
  generation leaves the conversation unchanged.
- No auto-update yet.
- Downloads are not resumable, and very large models can take a while.
- Tauri still renders through the system WKWebView, so the interface is HTML
  and CSS under the hood. The chat screen is fixed to the window; it does not
  page-scroll like a website.
- GGUF architecture support is pinned to the llama.cpp build the app targets.
  A model with a very new architecture is blocked with an explicit message, and
  may not load until the pin is updated.
- MLX requires a Python environment you set up yourself.
- Text only. Image input is not enabled.
- macOS arm64 only.
- The local API has no authentication. It is loopback-only by design.

## Roadmap

- Signed and notarized releases
- Streaming without reintroducing client-side JavaScript
- Download progress, resume, and model removal
- A proper backend abstraction so new engines are not copy-paste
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
