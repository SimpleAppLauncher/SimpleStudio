//! Verification for Phase 4–5 (axum API server): real HTTP round-trips.

use serde_json::Value;
use simple_studio::api::server::{router, start_background_server};
use simple_studio::settings::AppSettings;
use std::net::TcpListener;

/// Keep tests from touching the user's real settings file.
fn isolate_home() {
    let dir = std::env::temp_dir().join("litestudio-test-home-api-real");
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("HOME", dir);
}

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

/// Start the API server on a free ephemeral port (tests run in parallel).
fn start_on_free_port() -> (u16, AppSettings) {
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("bind free port")
        .local_addr()
        .unwrap()
        .port();
    let mut settings = AppSettings::load();
    settings.server_port = port;
    (start_background_server(&settings).expect("bind"), settings)
}

#[tokio::test]
async fn cors_allows_tauri_webview_origin() {
    isolate_home();
    let (port, _settings) = start_on_free_port();
    let base = format!("http://127.0.0.1:{port}");

    let resp = client()
        .get(format!("{base}/v1/models"))
        .header("Origin", "tauri://localhost")
        .send()
        .await
        .expect("GET /v1/models with webview origin");
    assert!(resp.status().is_success());
    let allow_origin = resp
        .headers()
        .get("access-control-allow-origin")
        .expect("webview fetch is cross-origin; CORS header required")
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(allow_origin, "tauri://localhost");
    assert_ne!(allow_origin, "*", "CORS must not be open to every origin");

    // A random website must not be able to drive the local API.
    let resp = client()
        .get(format!("{base}/v1/models"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .expect("GET /v1/models with hostile origin");
    assert!(
        resp.headers().get("access-control-allow-origin").is_none(),
        "untrusted origins must not receive an allow-origin header"
    );

    // Streaming chat POST is a preflighted request from the webview.
    let resp = client()
        .request(
            reqwest::Method::OPTIONS,
            format!("{base}/v1/chat/completions"),
        )
        .header("Origin", "tauri://localhost")
        .header("Access-Control-Request-Method", "POST")
        .header("Access-Control-Request-Headers", "content-type")
        .send()
        .await
        .expect("preflight");
    assert!(
        resp.status().is_success(),
        "preflight failed: {}",
        resp.status()
    );
    assert!(
        resp.headers().get("access-control-allow-methods").is_some(),
        "preflight must advertise allowed methods"
    );
}

#[tokio::test]
async fn falls_back_to_ephemeral_port_when_configured_port_is_busy() {
    isolate_home();
    // Simulate LM Studio (or any app) already owning the configured port.
    let blocker = TcpListener::bind("127.0.0.1:0").expect("bind blocker");
    let busy = blocker.local_addr().unwrap().port();

    let mut settings = AppSettings::load();
    settings.server_port = busy;
    settings.port = busy;

    let port = start_background_server(&settings).expect("server should fall back, not fail");
    assert_ne!(port, busy, "must not report the busy port");

    let resp = client()
        .get(format!("http://127.0.0.1:{port}/api/status"))
        .send()
        .await
        .expect("status on fallback port");
    assert!(
        resp.status().is_success(),
        "fallback server must serve requests"
    );
    drop(blocker);
}

#[tokio::test]
async fn settings_post_roundtrips_and_validates() {
    isolate_home();
    let (port, _settings) = start_on_free_port();
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    // POST /api/settings merges a patch and persists.
    let resp = client
        .post(format!("{base}/api/settings"))
        .json(&serde_json::json!({ "theme": "light-strict" }))
        .send()
        .await
        .expect("POST /api/settings");
    assert!(resp.status().is_success(), "settings POST should succeed");
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["ok"], true);

    let resp = client
        .get(format!("{base}/api/settings"))
        .send()
        .await
        .expect("GET /api/settings");
    assert!(resp.status().is_success());
    let body: Value = resp.json().await.expect("settings json");
    assert_eq!(
        body["theme"], "light-strict",
        "persisted settings readable via GET"
    );

    // Restore the file to avoid affecting other runs.
    let mut original = AppSettings::load();
    original.theme = "auto".to_string();
    original.save().expect("restore theme");
}

#[tokio::test]
async fn api_server_serves_real_http_routes() {
    isolate_home();
    let (port, settings) = start_on_free_port();
    let base = format!("http://127.0.0.1:{port}");
    let client = client();

    // GET /api/models — the shipped inventory.
    let resp = client
        .get(format!("{base}/api/models"))
        .send()
        .await
        .expect("GET /api/models");
    assert!(resp.status().is_success());
    let body: Value = resp.json().await.expect("models JSON");
    assert!(
        body["models"].as_array().map_or(false, |m| !m.is_empty()),
        "inventory should list models"
    );

    // GET /api/status — ok + effective port.
    let resp = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .expect("GET /api/status");
    assert!(resp.status().is_success());
    let body: Value = resp.json().await.expect("status JSON");
    assert_eq!(body["ok"], true);
    assert!(body["port"].as_u64().is_some(), "port present in status");

    // GET /api/backends — manager list (may be empty).
    let resp = client
        .get(format!("{base}/api/backends"))
        .send()
        .await
        .expect("GET /api/backends");
    assert!(resp.status().is_success());
    let body: Value = resp.json().await.expect("backends JSON");
    assert!(body.is_array(), "backends is an array");

    // GET /v1/models — OpenAI-shaped list with non-empty data ids.
    let resp = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .expect("GET /v1/models");
    assert!(resp.status().is_success());
    let body: Value = resp.json().await.expect("v1 models JSON");
    let data = body["data"].as_array().expect("data array");
    assert!(!data.is_empty(), "v1/models should list models");
    assert!(data[0]["id"].as_str().unwrap_or("").is_empty() == false);

    // POST /v1/chat/completions — invalid body must be rejected, not 4xx-ok.
    let resp = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&serde_json::json!({ "messages": [] })) // missing model
        .send()
        .await
        .expect("POST /v1/chat/completions");
    assert_eq!(resp.status(), 400, "missing model should be 400");

    // Unknown route still returns a JSON 404.
    let resp = client
        .get(format!("{base}/api/nope"))
        .send()
        .await
        .expect("GET unknown route");
    assert_eq!(resp.status(), 404);

    let _ = router(); // keep import referenced even if unused later
}
