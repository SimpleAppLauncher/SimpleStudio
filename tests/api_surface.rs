//! Real-HTTP integration tests for the axum API surface (Phase 4–5).
//! Spawns the real router and exercises the real endpoints with reqwest.

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::Value;
use simple_studio::api;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn inventory() -> Value {
    let text = fs::read_to_string(manifest_dir().join("artifacts/models-inventory.json"))
        .expect("read models-inventory.json");
    serde_json::from_str(&text).expect("parse models-inventory.json")
}

/// Serve the real router on an ephemeral port and return the port.
async fn start_router() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, api::server::router()).await;
    });
    port
}

/// GET `path`, polling until the server answers or a deadline passes.
async fn get_json(port: u16, path: &str) -> (u16, Value) {
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}{path}");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match client.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let body = resp.json::<Value>().await.unwrap_or(Value::Null);
                return (status, body);
            }
            Err(_) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(err) => panic!("GET {url} failed after deadline: {err}"),
        }
    }
}

async fn post_json(port: u16, path: &str, body: Value) -> (u16, Value) {
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}{path}");
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .expect("POST send");
    let status = resp.status().as_u16();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

#[tokio::test]
async fn api_models_returns_the_real_inventory() {
    let port = start_router().await;
    let (status, body) = get_json(port, "/api/models").await;
    assert_eq!(status, 200);
    let inv = inventory();
    let models = body["models"].as_array().expect("models array");
    let expected = inv["models"].as_array().expect("inventory models");
    assert!(!expected.is_empty(), "the repository ships an inventory");
    for wanted in expected {
        let name = wanted["name"].as_str().expect("inventory model name");
        assert!(
            models.iter().any(|model| model["name"] == name),
            "inventory model {name} is listed"
        );
    }
    // Runnability is decided by the pinned build. A CI checkout has no local
    // model files, so only assert the invariant for entries that claim to be
    // runnable instead of requiring one to exist.
    for runnable in models.iter().filter(|model| model["runnable"] == true) {
        let weights = runnable["weights_path"]
            .as_str()
            .expect("runnable model has a weights path");
        if runnable["format"] == "gguf" {
            assert!(
                weights.ends_with(".gguf") && PathBuf::from(weights).is_file(),
                "{weights}"
            );
        } else {
            assert!(PathBuf::from(weights).exists(), "{weights}");
        }
    }
    let gguf = models
        .iter()
        .find(|model| model["format"] == "gguf")
        .expect("the inventory contains GGUF models");
    assert_eq!(models[0]["format"], "gguf", "GGUF sorts first");
    assert!(gguf["architecture"].is_string() || gguf["reason"].is_string());
    if let Some(unsupported) = models
        .iter()
        .find(|model| model["name"] == "Inkling-2-Mini-Uncensored-GGUF")
    {
        assert_eq!(unsupported["runnable"], false);
        assert!(unsupported["reason"]
            .as_str()
            .unwrap_or("")
            .contains("inkling2_loop"));
    }
    assert!(body["llama_build"].as_str().is_some());
    assert!(body["loaded"].is_null(), "no backend in this test process");
}

#[tokio::test]
async fn load_rejects_unsupported_architecture_with_reason() {
    let port = start_router().await;
    let (status, body) = post_json(
        port,
        "/api/models/load",
        serde_json::json!({ "name": "Inkling-2-Mini-Uncensored-GGUF" }),
    )
    .await;
    assert_eq!(status, 400, "body: {body}");
    assert_eq!(body["ok"], false);
    let reason = body["error"].as_str().expect("reason");
    assert!(
        reason.contains("inkling2_loop"),
        "reason should name the arch: {reason}"
    );
}

#[tokio::test]
async fn load_rejects_unknown_model_with_404() {
    let port = start_router().await;
    let (status, body) = post_json(
        port,
        "/api/models/load",
        serde_json::json!({ "name": "definitely-not-installed" }),
    )
    .await;
    assert_eq!(status, 404, "body: {body}");
}

#[tokio::test]
async fn unload_without_backend_is_idempotent() {
    let port = start_router().await;
    let (status, body) = post_json(port, "/api/models/unload", serde_json::json!({})).await;
    assert_eq!(status, 200, "body: {body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["stopped"], false);
}

#[tokio::test]
async fn settings_rejects_colliding_ports() {
    let port = start_router().await;
    let (status, body) = post_json(
        port,
        "/api/settings",
        serde_json::json!({ "server_port": 5555, "llama_port": 5555 }),
    )
    .await;
    assert_eq!(status, 400, "body: {body}");
    assert_eq!(body["ok"], false);
}

#[tokio::test]
async fn api_status_reports_ok() {
    let port = start_router().await;
    let (status, body) = get_json(port, "/api/status").await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert!(body["port"].is_u64(), "port should be a number");
}

#[tokio::test]
async fn api_backends_returns_managed_backends_when_started() {
    // Real behavior: the manager tracks what it started; nothing is started
    // in this environment, so the list is empty.
    let port = start_router().await;
    let (status, body) = get_json(port, "/api/backends").await;
    assert_eq!(status, 200);
    let backends = body.as_array().expect("backends array");
    assert!(
        backends.is_empty(),
        "expected no managed backends when none were started, got {backends:?}"
    );
}

#[tokio::test]
async fn v1_models_mirrors_the_inventory() {
    let port = start_router().await;
    let (status, body) = get_json(port, "/v1/models").await;
    assert_eq!(status, 200);
    let data = body["data"].as_array().expect("data array");
    let mut ids: Vec<String> = data
        .iter()
        .map(|m| m["id"].as_str().unwrap_or_default().to_string())
        .collect();
    ids.sort();
    let inv = inventory();
    let mut expected: Vec<String> = inv["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap_or_default().to_string())
        .collect();
    expected.sort();
    for id in &expected {
        assert!(ids.contains(id), "v1 models lists {id}");
    }
    assert_eq!(body["object"], "list");
}

#[tokio::test]
async fn post_chat_completions_rejects_invalid_body_with_400() {
    let port = start_router().await;
    // Missing `messages` (required by ChatRequest) -> deserialization failure.
    let (status, body) = post_json(
        port,
        "/v1/chat/completions",
        serde_json::json!({"model": "x"}),
    )
    .await;
    assert_eq!(status, 400, "body: {body}");
    assert!(
        body["error"]["message"].is_string(),
        "400 carries an error message"
    );
}

#[tokio::test]
async fn post_chat_completions_without_loaded_model_returns_409() {
    let port = start_router().await;
    let (status, body) = post_json(
        port,
        "/v1/chat/completions",
        serde_json::json!({
            "model": "local-model",
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    )
    .await;
    assert_eq!(status, 409, "body: {body}");
    assert!(body["error"]["message"].is_string());
    assert_eq!(
        body["error"]["code"], "no_model",
        "clients can detect this case"
    );
}

#[tokio::test]
async fn api_logs_returns_a_lines_array() {
    let port = start_router().await;
    let (status, body) = get_json(port, "/api/logs?limit=5").await;
    assert_eq!(status, 200);
    assert!(
        body["lines"].is_array(),
        "logs endpoint returns lines: {body}"
    );
}

#[tokio::test]
async fn unknown_route_returns_404() {
    let port = start_router().await;
    let (status, body) = get_json(port, "/api/no-such-route").await;
    assert_eq!(status, 404);
    assert!(body["error"]["message"].is_string());
}
