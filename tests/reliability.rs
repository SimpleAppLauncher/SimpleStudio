//! Adversarial checks for the S3 reliability guarantees: concurrent loads,
//! engine log capture, and process bookkeeping under stress.
//!
//! These use a fake `llama-server` that answers `/health` so the manager
//! lifecycle is exercised without loading a real model. The model path must
//! still exist and be a runnable GGUF because `/api/models/load` validates it.

use std::{fs, net::TcpListener, os::unix::fs::PermissionsExt, path::Path, time::Duration};

use serde_json::json;
use simple_studio::{api, backend, logs, settings::AppSettings};

const MODEL_NAME: &str = "LFM3-1.7B-GGUF";
const MODEL_PATH: &str =
    "/Users/giathinh/.lmstudio/models/LiquidAI/LFM3-1.7B-GGUF/LFM3-1.7B-Q8_0.gguf";

const FAKE_SERVER: &str = r#"#!/bin/sh
echo "fake-engine-up"
exec python3 -c '
import http.server
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200); self.end_headers(); self.wfile.write(b"ok")
    def log_message(self, *a):
        pass
port = 8000
argv = __import__("sys").argv[1:]
for i, a in enumerate(argv):
    if a == "--port" and i + 1 < len(argv):
        port = int(argv[i + 1])
http.server.HTTPServer(("127.0.0.1", port), H).serve_forever()
' "$@"
"#;

static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn isolate_home() {
    let dir = std::env::temp_dir().join(format!("simplestudio-reliability-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    std::env::set_var("HOME", dir);
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral")
        .local_addr()
        .unwrap()
        .port()
}

fn install_fake_engine() -> String {
    let dir = std::env::temp_dir().join(format!(
        "simplestudio-reliability-bin-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-llama.sh");
    fs::write(&script, FAKE_SERVER).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script.display().to_string()
}

fn configure(script: &str) {
    let mut settings = AppSettings::load();
    settings.llama_server_path = Some(script.to_string());
    settings.llama_port = free_port();
    settings.auto_start_llama = false;
    settings.save().expect("save settings");
}

async fn serve_router() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, api::server::router()).await;
    });
    format!("http://{addr}")
}

fn require_model() -> bool {
    if Path::new(MODEL_PATH).exists() {
        return true;
    }
    eprintln!("SKIP: {MODEL_PATH} is not on this machine");
    false
}

/// Fire several loads at once. Exactly one may win; everyone else must get a
/// conflict (409), not a 500 from a failed second spawn.
#[tokio::test]
async fn concurrent_loads_have_one_winner_and_conflicts() {
    let _guard = test_lock();
    isolate_home();
    if !require_model() {
        return;
    }
    let script = install_fake_engine();
    configure(&script);
    let base = serve_router().await;

    let client = reqwest::Client::new();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let client = client.clone();
        let base = base.clone();
        handles.push(tokio::spawn(async move {
            let response = client
                .post(format!("{base}/api/models/load"))
                .json(&json!({ "name": MODEL_NAME }))
                .timeout(Duration::from_secs(45))
                .send()
                .await
                .expect("load request");
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            (status, body)
        }));
    }
    let mut statuses = Vec::new();
    for handle in handles {
        statuses.push(handle.await.expect("join load"));
    }

    let winners = statuses.iter().filter(|(status, _)| *status == 200).count();
    let conflicts = statuses.iter().filter(|(status, _)| *status == 409).count();
    assert_eq!(winners, 1, "exactly one load wins: {statuses:?}");
    assert_eq!(conflicts, 3, "losers must see 409, not 500: {statuses:?}");

    let tracked = backend::manager::list();
    assert_eq!(tracked.len(), 1, "one tracked backend: {tracked:?}");

    // Cleanup through the public route.
    let response = client
        .post(format!("{base}/api/models/unload"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(backend::manager::list().is_empty());
}

/// A foreign server answering `/health` on our port must not make a failed
/// spawn look successful.
#[tokio::test]
async fn load_fails_when_port_is_owned_by_another_server() {
    let _guard = test_lock();
    isolate_home();
    if !require_model() {
        return;
    }
    let script = install_fake_engine();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let foreign = axum::Router::new().route("/health", axum::routing::get(|| async { "ok" }));
    tokio::spawn(async move {
        let _ = axum::serve(listener, foreign).await;
    });

    let mut settings = AppSettings::load();
    settings.llama_server_path = Some(script);
    settings.llama_port = port;
    settings.auto_start_llama = false;
    settings.save().unwrap();

    let base = serve_router().await;
    let response = reqwest::Client::new()
        .post(format!("{base}/api/models/load"))
        .json(&json!({ "name": MODEL_NAME }))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .expect("load request");
    assert_eq!(
        response.status(),
        500,
        "a dead child behind a foreign /health must not report success"
    );
    assert!(backend::manager::list().is_empty());
}

/// the server is ready, and survive the process being stopped.
#[tokio::test]
async fn engine_output_is_captured_across_restart() {
    let _guard = test_lock();
    isolate_home();
    if !require_model() {
        return;
    }
    let script = install_fake_engine();
    configure(&script);

    backend::manager::start(MODEL_PATH)
        .await
        .expect("start engine");
    let first = logs::tail(800)
        .iter()
        .filter(|line| line.line.contains("fake-engine-up"))
        .count();
    assert!(first >= 1, "child stdout captured: {:?}", logs::tail(5));

    backend::manager::stop("llama").expect("stop engine");
    backend::manager::start(MODEL_PATH)
        .await
        .expect("restart engine");
    let second = logs::tail(800)
        .iter()
        .filter(|line| line.line.contains("fake-engine-up"))
        .count();
    assert!(
        second > first,
        "second engine start is appended to the same buffer"
    );
    backend::manager::stop("llama").expect("final stop");
}
