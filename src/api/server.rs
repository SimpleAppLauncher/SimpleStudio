//! HTTP API surface: settings, health, model discovery, backend registry and
//! OpenAI-compatible `/v1/*` endpoints. Chat completions proxies to a running
//! llama.cpp backend, falling back to a structured stub.

use axum::{
    extract::Query,
    http::{header, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    net::{SocketAddr, TcpListener},
    sync::atomic::{AtomicU16, Ordering},
};
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::{
    backend::{self, manager::ManagedBackend},
    models::{self, ModelView},
    settings::AppSettings,
};

static BOUND_PORT: AtomicU16 = AtomicU16::new(0);

/// Port the background server actually bound to (0 when it never started).
pub fn bound_port() -> u16 {
    BOUND_PORT.load(Ordering::Relaxed)
}

/// Bind `127.0.0.1:<effective port>` and serve the API on a background thread.
pub fn start_background_server(settings: &AppSettings) -> std::io::Result<u16> {
    let port = settings.effective_port();
    // Another local app may already own the configured port (LM Studio uses
    // 1234 by default). Fall back to an ephemeral port instead of failing:
    // the UI asks the backend for the real port via `server_status`.
    let listener = match TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))) {
        Ok(listener) => listener,
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            eprintln!("[api] port {port} in use, falling back to an ephemeral port");
            TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?
        }
        Err(err) => return Err(err),
    };
    listener.set_nonblocking(true)?;
    let actual_port = listener.local_addr()?.port();

    std::thread::Builder::new()
        .name("litestudio-api".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    eprintln!("[api] runtime error: {err}");
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(err) => {
                        eprintln!("[api] listener error: {err}");
                        return;
                    }
                };
                if let Err(err) = axum::serve(listener, router()).await {
                    eprintln!("[api] server error: {err}");
                }
            });
        })?;

    BOUND_PORT.store(actual_port, Ordering::Relaxed);
    Ok(actual_port)
}

pub fn router() -> Router {
    Router::new()
        .merge(super::ui::router())
        .route("/api/models", get(api_models))
        .route("/api/models/load", post(load_model))
        .route("/api/models/unload", post(unload_model))
        .route("/api/settings", get(get_settings).post(post_settings))
        .route("/api/status", get(status))
        .route("/api/logs", get(api_logs))
        .route("/api/backends", get(api_backends))
        .route("/v1/models", get(v1_models))
        .route("/v1/chat/completions", post(chat_completions))
        .fallback(not_found)
        // The Tauri webview loads the UI from `tauri://localhost`, so every
        // API call is cross-origin. Only the app's own webview origins are
        // allowed: a random website must not be able to drive the local API.
        .layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list([
                    HeaderValue::from_static("tauri://localhost"),
                    HeaderValue::from_static("http://tauri.localhost"),
                    HeaderValue::from_static("https://tauri.localhost"),
                ]))
                .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
                .allow_headers([header::CONTENT_TYPE]),
        )
}

async fn get_settings() -> Json<AppSettings> {
    Json(AppSettings::load())
}

async fn post_settings(Json(patch): Json<Value>) -> (StatusCode, Json<Value>) {
    let mut settings = AppSettings::load();
    if let Err(err) = settings.merge(&patch) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": err.to_string() })),
        );
    }
    match settings.save() {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": err.to_string() })),
        ),
    }
}

async fn status() -> Json<Value> {
    let bound = bound_port();
    let port = if bound != 0 {
        bound
    } else {
        AppSettings::load().effective_port()
    };
    Json(json!({
        "ok": true,
        "port": port,
    }))
}

#[derive(Debug, Deserialize)]
struct LogQuery {
    limit: Option<usize>,
}

/// Recent app/engine log lines (newest last). The UI polls this while the
/// logs drawer is open.
async fn api_logs(Query(query): Query<LogQuery>) -> Json<Value> {
    let limit = query.limit.unwrap_or(200).clamp(1, 800);
    Json(json!({ "lines": crate::logs::tail(limit) }))
}

/// Backends the process manager has started, in start order.
async fn api_backends() -> Json<Vec<ManagedBackend>> {
    Json(backend::manager::list())
}

/// Model inventory plus live backend state, in the shape the UI consumes.
async fn api_models() -> Json<Value> {
    Json(json!({
        "llama_build": models::LLAMA_BUILD,
        "models": models::model_views(),
        "loaded": models::loaded_model(),
    }))
}

#[derive(Debug, Deserialize)]
struct LoadRequest {
    /// Inventory name (`/api/models` -> `models[].name`).
    name: Option<String>,
    /// Either the model directory or the GGUF weights path.
    path: Option<String>,
}

fn find_requested(req: &LoadRequest) -> Option<ModelView> {
    if let Some(name) = req.name.as_deref() {
        if let Some(view) = models::find_model(name) {
            return Some(view);
        }
    }
    let path = req.path.as_deref()?;
    models::find_by_weights_path(path).or_else(|| {
        models::model_views()
            .into_iter()
            .find(|view| view.path == path)
    })
}

/// Start `llama-server` for a discovered model. Refuses models the pinned
/// build cannot load, and reports why instead of spawning a doomed process.
async fn load_model(Json(req): Json<LoadRequest>) -> Response {
    if req.name.is_none() && req.path.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "name or path is required" })),
        )
            .into_response();
    }
    let view = match find_requested(&req) {
        Some(view) => view,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "model not found in the inventory" })),
            )
                .into_response()
        }
    };
    if !view.runnable {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": view.reason, "model": view })),
        )
            .into_response();
    }
    if let Some(current) = models::loaded_model() {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "ok": false,
                "error": format!("{} is already loaded", current.name),
                "loaded": current,
            })),
        )
            .into_response();
    }
    let weights = match view.weights_path.clone() {
        Some(path) => path,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "model has no weights file" })),
            )
                .into_response()
        }
    };

    match backend::manager::start_model(&view.format, &weights).await {
        Ok(_) => {
            // Remember the choice so the matching auto-start setting can
            // restore it on launch.
            let mut settings = AppSettings::load();
            if view.format == "mlx" {
                settings.last_mlx_model_path = Some(weights);
            } else {
                settings.last_llama_model_path = Some(weights);
            }
            let _ = settings.save();
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "model": view,
                    "loaded": models::loaded_model(),
                })),
            )
                .into_response()
        }
        Err(err) if err.to_string() == "backend already running" => (
            StatusCode::CONFLICT,
            Json(json!({
                "ok": false,
                "error": "a model is already loaded",
                "code": "already_loaded",
            })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": err.to_string(), "code": "start_failed" })),
        )
            .into_response(),
    }
}

/// Stop the tracked backend. Idempotent: unloading nothing is still success.
async fn unload_model() -> Response {
    let loaded = models::loaded_model();
    let was_loaded = loaded.is_some();
    let stopped = match loaded {
        // The tracked backend name is the engine that actually owns the
        // process (`llama` or `mlx`).
        Some(loaded) => backend::manager::stop(&loaded.engine),
        None => Ok(()),
    };
    unload_response(was_loaded, stopped)
}

fn unload_response(was_loaded: bool, stopped: anyhow::Result<()>) -> Response {
    match stopped {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "stopped": was_loaded })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "ok": false,
                "error": err.to_string(),
                "code": "stop_failed",
            })),
        )
            .into_response(),
    }
}

/// OpenAI-compatible view over the same inventory. GGUF first: those are the
/// models the llama.cpp backend can actually run today.
fn openai_models(views: &[ModelView]) -> Value {
    let data: Vec<Value> = views
        .iter()
        .map(|view| {
            json!({
                "id": view.name,
                "object": "model",
                "owned_by": "local",
                "format": view.format,
                "architecture": view.architecture,
                "runnable": view.runnable,
                "loaded": view.loaded,
            })
        })
        .collect();
    json!({ "object": "list", "data": data })
}

async fn v1_models() -> Json<Value> {
    Json(openai_models(&models::model_views()))
}

/// Shape used to validate chat requests before handing them to a backend.
/// The untouched body is forwarded so backend-specific fields survive.
#[allow(dead_code)] // fields are read via deserialization, not directly
#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Value>,
    #[serde(default)]
    pub stream: bool,
}

async fn chat_completions(Json(body): Json<Value>) -> Response {
    // Validate first, then forward the untouched body so backend-specific
    // fields (temperature, stop, etc.) survive the proxy.
    if let Err(err) = serde_json::from_value::<ChatRequest>(body.clone()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": { "message": err.to_string() } })),
        )
            .into_response();
    }

    if let Some(response) = backend::try_proxy(&body).await {
        return response;
    }

    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": {
                "message": "No model is loaded. Load a GGUF or MLX model from the model menu.",
                "code": "no_model"
            }
        })),
    )
        .into_response()
}

async fn not_found() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": { "message": "Not Found" } })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_reads_and_maps_to_openai_models() {
        let views = models::model_views();
        assert!(!views.is_empty(), "shipped inventory should have models");
        let list = openai_models(&views);
        let data = list["data"].as_array().expect("data array");
        assert_eq!(data[0]["object"], "model");
        assert!(!data[0]["id"].as_str().unwrap_or_default().is_empty());
    }

    #[test]
    fn unload_failure_is_reported_instead_of_claiming_success() {
        let response = unload_response(true, Err(anyhow::anyhow!("kill failed")));
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let response = unload_response(false, Ok(()));
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn gguf_models_are_listed_before_mlx() {
        let views = models::model_views();
        let formats: Vec<&str> = views.iter().map(|view| view.format.as_str()).collect();
        assert_eq!(
            formats.first(),
            Some(&"gguf"),
            "first model must be runnable: {formats:?}"
        );
        if let Some(first_mlx) = formats.iter().position(|f| *f == "mlx") {
            assert!(
                formats[..first_mlx].iter().all(|f| *f == "gguf"),
                "gguf models must precede mlx models: {formats:?}"
            );
        }
    }
}
