//! End-to-end streaming check, the path the real UI uses:
//! llama-server -> axum proxy -> SSE chunks.
//!
//! Proves `/v1/chat/completions` with `stream: true` actually returns
//! `text/event-stream` and incremental `data:` events through the same
//! router the Tauri app serves, instead of a buffered JSON blob.

use std::{
    net::TcpListener,
    path::PathBuf,
    time::{Duration, Instant},
};

mod common;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use simple_studio::{api, backend, settings::AppSettings};

/// Keep tests from touching the user's real settings file.
fn isolate_home() {
    if std::env::var_os("SIMPLESTUDIO_ORIGINAL_HOME").is_none() {
        if let Some(home) = std::env::var_os("HOME") {
            std::env::set_var("SIMPLESTUDIO_ORIGINAL_HOME", home);
        }
    }
    let dir = std::env::temp_dir().join("litestudio-test-home-stream-real");
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("HOME", dir);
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
    // Resolve real paths under the user's HOME before isolating it.
    let Some(binary) = common::real_llama_server() else {
        eprintln!(
            "SKIP: real llama-server/GGUF not available; set SIMPLESTUDIO_LLAMA_SERVER and SIMPLESTUDIO_REAL_GGUF"
        );
        return Ok(());
    };
    let Some(model) = common::real_gguf_model() else {
        eprintln!(
            "SKIP: real llama-server/GGUF not available; set SIMPLESTUDIO_LLAMA_SERVER and SIMPLESTUDIO_REAL_GGUF"
        );
        return Ok(());
    };
    isolate_home();

    let original = AppSettings::load();
    let mut settings = original.clone();
    settings.llama_server_path = Some(binary.display().to_string());
    settings.llama_port = free_port();
    settings.llama_threads = 4;
    settings.save().context("save test settings")?;

    let result = run_stream_check(settings.clone(), model).await;

    // Always restore the user's real settings and stop the backend.
    let _ = backend::manager::stop("llama");
    let _ = original.save();
    result
}

async fn run_stream_check(settings: AppSettings, model: PathBuf) -> Result<()> {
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
