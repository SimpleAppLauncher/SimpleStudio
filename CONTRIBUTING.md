# Contributing to SimpleStudio

Thanks for being here. SimpleStudio is an early, ambitious project, and it
genuinely needs help. You do not need to be an expert to contribute.

## Ways to help

- **Try it and report what breaks.** Include your macOS version, your Mac model,
  the model you loaded, and the steps that led to the problem. A screenshot or
  a log excerpt is gold.
- **Test a model or backend.** GGUF, MLX, a new architecture, a small model, a
  huge model — all of it is useful. The model catalog in `src/catalog.rs` should
  stay short and trustworthy; suggest additions with a reason.
- **Improve the UI.** The app works, but it is still rough. Layout, spacing,
  typography, empty states, and accessibility all need attention.
- **Write docs.** Setup guides, troubleshooting, model notes, screenshots.
- **Add tests.** Rust tests, HTTP contract tests, and real end-to-end checks.
- **Help with packaging.** Signing, notarization, CI, and release automation.
- **Add a backend.** Ollama, vLLM, or a cleaner abstraction over llama.cpp and
  MLX. The current two backends are separate implementations; unifying them is
  a high-value project.

If you are not sure where to start, open an issue and ask. The maintainer will
happily point you at something useful.

## Development setup

Requirements:

- macOS 11 or later (Apple Silicon)
- Xcode Command Line Tools
- Rust (stable)

```sh
git clone https://github.com/SimpleAppLauncher/SimpleStudio.git
cd SimpleStudio
cargo build
cargo run
```

The UI is rendered by the Rust server in `src/api/ui.rs` with styles in
`src/api/ui.css`. `frontend/dist/` only holds the tiny no-JS loading page that
Tauri shows until the server is ready. There is no client-side JavaScript to
build or sync.

## Tests

```sh
cargo test
sh tests/frontend_real.sh
```

The real-model tests under `tests/*_real.rs` need local model files and are
ignored by default. They are useful when you are changing streaming, process
management, or a backend.

Before sending a pull request:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
sh tests/frontend_real.sh
```

## Building a release

```sh
./scripts/build_macos_release.sh
```

This writes `dist/SimpleStudio.app`, `dist/SimpleStudio-<version>.dmg`, and
`dist/SimpleStudio-<version>.pkg`. The script also fetches the pinned
`llama-server` into `assets/llama/` and bundles it inside the app. The default
signature is ad-hoc. Set `CODESIGN_IDENTITY` to a Developer ID to sign with a
real certificate.

## Pull requests

- Keep changes small and focused. One fix per pull request is easiest to review.
- Describe the problem, the change, and how you tested it.
- Include a screenshot for UI changes.
- Do not commit model files, generated `dist/` artifacts, secrets, or signing
  material.
- New code is accepted under the MIT license.

## Code style

- Rust: `cargo fmt`, and keep `cargo clippy` clean.
- Frontend: plain HTML/CSS rendered by Rust, no bundler, no framework, and no
  client-side JavaScript. Keep it that way unless there is a very good reason.
- Comments should explain why, not what.

## Code of conduct

Be decent. Assume good intent. Critique the code, not the person. Harassment and
personal attacks are not welcome.
