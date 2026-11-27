# Resource budget (one-pager)

SimpleStudio is meant to stay resident and quiet. Models and inference engines are
**external** to the app process and are not counted in the idle budget.

| State | RAM | Storage |
| --- | --- | --- |
| Idle (app open, no chat) | ≤ 200 MB | ≤ 300 MB |
| Loaded (idle + model + engine) | idle + model/engine | app + model files (external) |

## How we keep it small

- **Tauri 2 + system WKWebView** — no bundled Chromium runtime.
- **Vanilla JS/CSS** — no React, no Node, no bundler, no framework runtime.
- **Native host in Rust** — axum is compiled in, not a separate service.
- **JSON settings**, no embedded database.
- **Backends as separate processes** — engines (llama.cpp / MLX / etc.) start
  only on demand and exit with the session, so their memory is not part of idle.
- **No bundled model weights** — `model_dirs` point at existing local folders.

## Measuring

```sh
scripts/measure.sh              # auto-detect PID, print RSS + storage
scripts/measure.sh 12345        # measure a specific PID
```

The script only reads process info and directory sizes; it never modifies state.
Compare the printed RSS against the 200 MB target and the project `du` against
the 300 MB storage target.
