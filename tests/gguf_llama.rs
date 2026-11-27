//! End-to-end check that the llama.cpp backend serves each real GGUF in the
//! local inventory.
//!
//! For every `format: "gguf"` entry in `artifacts/models-inventory.json` the
//! test:
//!   1. starts the backend with the model path (`backend::llama::start`, the
//!      same entrypoint the app's `start_llama` command uses),
//!   2. waits for `/health` (done inside spawn),
//!   3. POSTs `/v1/chat/completions` through the real API server router
//!      (`api::server::router()`), and
//!   4. prints PASS/FAIL with any error, then stops the backend.
//!
//! If `llama-server` is not on disk, `scripts/fetch_llama.sh` is attempted
//! first; the models are then exercised for real.

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use simple_studio::{api, backend, settings::AppSettings};

/// Keep tests from touching the user's real settings file.
fn isolate_home() {
    let dir = std::env::temp_dir().join("litestudio-test-home-gguf");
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

/// Candidate `llama-server` binaries: the standard fetch destination
/// (`scripts/fetch_llama.sh` -> `~/.lmstudio/llama/...`) and any path
/// configured in the app settings.
fn llama_server_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let fetch_root = PathBuf::from(&home).join(".lmstudio").join("llama");
        // Direct path (some unpacks put it at the root of the fetch dir).
        candidates.push(fetch_root.join("llama-server"));
        // Any extracted release dir below the fetch root (e.g. llama-<release>/).
        if let Ok(entries) = fs::read_dir(&fetch_root) {
            for entry in entries.flatten() {
                candidates.push(entry.path().join("llama-server"));
            }
        }
    }
    if let Some(path) = AppSettings::load().llama_server_path {
        candidates.push(PathBuf::from(path));
    }
    candidates
}

fn find_llama_server() -> Option<PathBuf> {
    llama_server_candidates()
        .into_iter()
        .find(|path| path.exists())
}

/// Snapshot of `settings.json` before the E2E runs (restored afterwards, so
/// the E2E leaves the user's settings as it found them).
fn snapshot_settings() -> Option<String> {
    AppSettings::path()
        .ok()
        .and_then(|path| fs::read_to_string(&path).ok())
}

fn restore_settings(snapshot: Option<String>) -> Result<()> {
    let path = AppSettings::path().context("settings path")?;
    match snapshot {
        Some(contents) => fs::write(&path, contents).context("restore settings file"),
        None => {
            let _ = fs::remove_file(&path);
            Ok(())
        }
    }
}

/// Main `.gguf` weights for an inventory entry: the largest `*.gguf` file in
/// the entry directory (the main model, not the smaller mmproj sidecars).
fn main_gguf(entry: &Value) -> Result<PathBuf> {
    let root: PathBuf = entry["path"]
        .as_str()
        .context("inventory entry has no path")?
        .into();

    let mut best: Option<(u64, PathBuf)> = None;
    let mut consider = |path: PathBuf| {
        if path.extension().and_then(|ext| ext.to_str()) != Some("gguf") {
            return;
        }
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if best
            .as_ref()
            .map_or(true, |(best_size, _)| size > *best_size)
        {
            best = Some((size, path));
        }
    };

    if root.is_file() {
        consider(root.clone());
    } else {
        let dir_entries =
            fs::read_dir(&root).with_context(|| format!("read model dir {}", root.display()))?;
        for dir_entry in dir_entries.flatten() {
            let path = dir_entry.path();
            if path.is_file() {
                consider(path);
            }
        }
    }

    best.map(|(_, path)| path)
        .ok_or_else(|| anyhow!("no .gguf file under {}", root.display()))
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("ephemeral port")
        .port()
}

/// Start the llama backend for one model, then POST a chat completion through
/// the real API server router.
async fn exercise_model(binary: &str, model_path: &Path) -> Result<()> {
    let name = model_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| model_path.display().to_string());

    // `backend::manager::start` reads `AppSettings::load()`, so persist the
    // binary path and port first (same pattern as tests/pm_real.rs).
    let mut settings = AppSettings::load();
    settings.llama_server_path = Some(binary.to_string());
    settings.llama_port = free_port();
    settings.save().context("save settings for E2E run")?;

    backend::manager::shutdown();
    println!("\n[start] {name} (llama-server: {binary})");
    let info = backend::manager::start(&model_path.display().to_string()).await?;

    let adapter = backend::current_llama().expect("adapter registered");
    if !adapter.is_alive() {
        bail!("adapter is not alive after start");
    }
    println!(
        "  health: ready at {} (manager: {} on port {})",
        adapter.health_url(),
        info.name,
        info.port
    );

    // Serve the real API router and POST /v1/chat/completions through it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let api_port = listener.local_addr()?.port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, api::server::router()).await;
    });

    let result = try_chat_completion(api_port).await;
    server.abort();
    backend::manager::shutdown();
    result
}

async fn try_chat_completion(api_port: u16) -> Result<()> {
    let url = format!("http://127.0.0.1:{api_port}/v1/chat/completions");
    let client = reqwest::Client::new();
    let body = json!({
        "model": "litestudio-e2e",
        "messages": [{ "role": "user", "content": "Reply with exactly: OK" }],
        "max_tokens": 16,
    });
    let response = client
        .post(&url)
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .context("POST /v1/chat/completions through the API server")?;
    let status = response.status();
    let text = response.text().await.context("read response body")?;
    if !status.is_success() {
        bail!("POST /v1/chat/completions -> HTTP {status}: {text}");
    }
    let value: Value = serde_json::from_str(&text).context("parse chat response")?;
    // A chat completion that reaches llama-server and comes back with a
    // message object is a proxy round-trip; some models spend the whole
    // budget on reasoning and leave `content` empty.
    if value["choices"][0]["message"].as_object().is_none() {
        bail!("chat response had no message object: {text}");
    }
    let content = value["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("");
    let reasoning = value["choices"][0]["message"]["reasoning_content"]
        .as_str()
        .unwrap_or("");
    println!(
        "  chat: POST /v1/chat/completions -> HTTP {status}, content={:?}, reasoning_content={:?}",
        content.trim(),
        reasoning.trim()
    );
    Ok(())
}

#[tokio::test]
async fn gguf_llama_e2e() {
    isolate_home();
    let settings_snapshot = snapshot_settings();
    let binary = match find_llama_server() {
        Some(path) => path,
        None => {
            eprintln!("llama-server not found; running scripts/fetch_llama.sh ...");
            let output = Command::new("sh")
                .arg("scripts/fetch_llama.sh")
                .current_dir(manifest_dir())
                .output();
            match output {
                Ok(out) if out.status.success() => {
                    eprint!("{}", String::from_utf8_lossy(&out.stdout));
                }
                Ok(out) => {
                    eprintln!(
                        "scripts/fetch_llama.sh failed:\n{}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
                Err(err) => eprintln!("failed to run scripts/fetch_llama.sh: {err}"),
            }
            find_llama_server().expect("llama-server binary not found")
        }
    };

    println!("llama-server binary: {}", binary.display());

    let inventory = inventory().expect("read inventory");
    let models: Vec<(String, PathBuf)> = inventory["models"]
        .as_array()
        .expect("inventory has a models array")
        .iter()
        .filter(|model| model["format"].as_str() == Some("gguf"))
        // Inkling GGUF needs a llama.cpp newer than b12359 (arch
        // `inkling2_loop` is unsupported) and is too heavy for this machine.
        .filter(|model| {
            !model["name"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .contains("inkling")
        })
        .filter_map(|model| {
            main_gguf(model)
                .ok()
                .map(|path| (model["name"].as_str().unwrap_or("?").to_string(), path))
        })
        .collect();

    println!("GGUF models in inventory: {}", models.len());
    for (name, path) in &models {
        println!("  - {name}: {}", path.display());
    }

    let mut passed = 0;
    let mut failures: Vec<String> = Vec::new();
    for (name, path) in &models {
        match exercise_model(&binary.display().to_string(), path).await {
            Ok(()) => {
                println!("[PASS] {name}");
                passed += 1;
            }
            Err(err) => {
                println!("[FAIL] {name}: {err:#}");
                failures.push(format!("{name}: {err:#}"));
            }
        }
    }

    println!("\nSummary: {passed}/{} models passed", models.len());
    let _ = restore_settings(settings_snapshot);
    assert!(failures.is_empty(), "gguf E2E failures: {failures:#?}");
}
