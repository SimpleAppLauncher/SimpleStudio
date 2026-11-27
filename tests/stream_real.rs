//! End-to-end streaming check, the path the real UI uses:
//! llama-server -> axum proxy -> SSE chunks.
//!
//! Proves `/v1/chat/completions` with `stream: true` actually returns
//! `text/event-stream` and incremental `data:` events through the same
//! router the Tauri app serves, instead of a buffered JSON blob.

use std::{
    fs,
    net::TcpListener,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use simple_studio::{api, backend, settings::AppSettings};

/// Keep tests from touching the user's real settings file.
fn isolate_home() {
    let dir = std::env::temp_dir().join("litestudio-test-home-stream-real");
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("HOME", dir);
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn inventory() -> Result<Value> {
    let path = manifest_dir()
        .join("artifacts")
        .join("models-inventory.json");
    let text = fs::read_to_string(&path).context("read models-inventory.json")?;
    serde_json::from_str(&text).context("parse models-inventory.json")
}

fn llama_server_binary() -> Result<PathBuf> {
    if let Some(home) = std::env::var_os("HOME") {
        let root = PathBuf::from(&home).join(".lmstudio").join("llama");
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("llama-server");
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    bail!("llama-server not found; run scripts/fetch_llama.sh")
}

/// Small GGUF weight file for fast load. Inventory entries point at model
/// directories, so resolve the smallest `.gguf` file inside. Skips Inkling
/// models: their `inkling2_loop` arch is unsupported by llama-server b12359
/// and they are too heavy for this machine anyway.
fn small_gguf() -> Result<PathBuf> {
    let inventory = inventory()?;
    let models = inventory["models"].as_array().context("models array")?;
    let mut best: Option<(u64, PathBuf)> = None;
    let mut stack: Vec<PathBuf> = Vec::new();
    for model in models {
        if model["format"] != "gguf" {
            continue;
        }
        let name = model["name"].as_str().unwrap_or_default().to_lowercase();
        if name.contains("inkling") {
            continue;
        }
        let path = PathBuf::from(model["path"].as_str().context("model path")?);
        stack.push(path);
    }
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("gguf") {
            continue;
        }
        // mmproj files are vision projectors, not standalone weights.
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase().contains("mmproj"))
            .unwrap_or(false)
        {
            continue;
        }
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(u64::MAX);
        if best.as_ref().map(|(s, _)| size < *s).unwrap_or(true) {
            best = Some((size, path));
        }
    }
    best.map(|(_, path)| path).context("no gguf model on disk")
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

#[tokio::test]
async fn proxy_streams_sse_end_to_end() -> Result<()> {
    // Resolve the binary under the real HOME before isolating it.
    let binary = llama_server_binary()?;
    isolate_home();

    let original = AppSettings::load();
    let mut settings = original.clone();
    settings.llama_server_path = Some(binary.display().to_string());
    settings.llama_port = free_port();
    settings.llama_threads = 4;
    settings.save().context("save test settings")?;

    let result = run_stream_check(settings.clone()).await;

    // Always restore the user's real settings and stop the backend.
    let _ = backend::manager::stop("llama");
    let _ = original.save();
    result
}

async fn run_stream_check(settings: AppSettings) -> Result<()> {
    let model = small_gguf()?;
    backend::manager::start(model.to_str().context("model path utf8")?).await?;

    let port = api::server::start_background_server(&settings)?;
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");

    let client = reqwest::Client::new();
    let response = client
        .post(&url)
        .json(&json!({
            "model": "local-model",
            "messages": [{ "role": "user", "content": "Say the word hello." }],
            "stream": true,
        }))
        .send()
        .await
        .context("POST /v1/chat/completions")?;

    assert_eq!(response.status(), 200, "chat completions should return 200");

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        content_type.contains("text/event-stream"),
        "expected SSE content-type, got {content_type:?}"
    );

    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    let mut events = 0usize;
    let mut saw_done = false;
    let deadline = Instant::now() + Duration::from_secs(60);

    while Instant::now() < deadline && !saw_done {
        let chunk = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
        let Some(chunk) = chunk.context("stream stalled")? else {
            break;
        };
        let bytes = chunk.context("stream error")?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        for line in buffer.lines() {
            if !line.starts_with("data:") {
                continue;
            }
            let data = line[5..].trim();
            if data == "[DONE]" {
                saw_done = true;
            } else if let Ok(event) = serde_json::from_str::<Value>(data) {
                if event["choices"][0]["delta"]["content"].as_str().is_some() {
                    events += 1;
                }
            }
        }
        // Keep only the last partial line for the next chunk.
        if let Some(idx) = buffer.rfind('\n') {
            buffer = buffer[idx + 1..].to_string();
        }
    }

    assert!(events > 0, "expected at least one delta content event");
    assert!(saw_done, "expected a [DONE] sentinel on the SSE stream");
    Ok(())
}
