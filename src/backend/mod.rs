//! External engine adapters (llama.cpp and MLX).
//!
//! The process manager in [`manager`] is the source of truth for
//! `GET /api/backends`; `list_backends` still reports live state for callers
//! that only want the current status. At most one engine process is tracked
//! at a time, whichever format the user loaded.

pub mod llama;
pub mod manager;
pub mod mlx;
pub mod pidfile;

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};

use crate::settings::AppSettings;

use self::llama::LlamaCppAdapter;
use self::mlx::MlxAdapter;

/// A running engine, whichever backend owns it.
pub enum EngineAdapter {
    Llama(Arc<LlamaCppAdapter>),
    Mlx(Arc<MlxAdapter>),
}

impl EngineAdapter {
    pub fn name(&self) -> &str {
        match self {
            Self::Llama(adapter) => &adapter.name,
            Self::Mlx(adapter) => &adapter.name,
        }
    }

    pub fn port(&self) -> u16 {
        match self {
            Self::Llama(adapter) => adapter.port,
            Self::Mlx(adapter) => adapter.port,
        }
    }

    pub fn path(&self) -> &str {
        match self {
            Self::Llama(adapter) => &adapter.path,
            Self::Mlx(adapter) => &adapter.path,
        }
    }

    pub fn model_path(&self) -> Option<&str> {
        match self {
            Self::Llama(adapter) => adapter.model_path.as_deref(),
            Self::Mlx(adapter) => adapter.model_path.as_deref(),
        }
    }

    pub fn is_alive(&self) -> bool {
        match self {
            Self::Llama(adapter) => adapter.is_alive(),
            Self::Mlx(adapter) => adapter.is_alive(),
        }
    }

    pub fn kill(&self) -> anyhow::Result<()> {
        match self {
            Self::Llama(adapter) => adapter.kill(),
            Self::Mlx(adapter) => adapter.kill(),
        }
    }

    pub async fn proxy(&self, body: &Value) -> anyhow::Result<Response> {
        match self {
            Self::Llama(adapter) => adapter.proxy(body).await,
            Self::Mlx(adapter) => adapter.proxy(body).await,
        }
    }
}

/// Handle to the running engine, if one has been started.
static ENGINE: OnceLock<Mutex<Option<Arc<EngineAdapter>>>> = OnceLock::new();

fn engine_registry() -> &'static Mutex<Option<Arc<EngineAdapter>>> {
    ENGINE.get_or_init(|| Mutex::new(None))
}

fn lock_registry() -> std::sync::MutexGuard<'static, Option<Arc<EngineAdapter>>> {
    engine_registry()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
}

/// Replace the tracked adapter. Dropping the previous handle kills its child.
pub(crate) fn set_llama(adapter: LlamaCppAdapter) {
    *lock_registry() = Some(Arc::new(EngineAdapter::Llama(Arc::new(adapter))));
}

/// Replace the tracked adapter with an MLX engine.
pub(crate) fn set_mlx(adapter: MlxAdapter) {
    *lock_registry() = Some(Arc::new(EngineAdapter::Mlx(Arc::new(adapter))));
}

/// Clone the current handle so callers can await without holding the lock.
pub fn current_engine() -> Option<Arc<EngineAdapter>> {
    lock_registry().clone()
}

/// Clone the current handle when it is a llama.cpp adapter.
pub fn current_llama() -> Option<Arc<LlamaCppAdapter>> {
    match current_engine().as_deref() {
        Some(EngineAdapter::Llama(adapter)) => Some(adapter.clone()),
        _ => None,
    }
}

/// Clone the current handle when it is an MLX adapter.
pub fn current_mlx() -> Option<Arc<MlxAdapter>> {
    match current_engine().as_deref() {
        Some(EngineAdapter::Mlx(adapter)) => Some(adapter.clone()),
        _ => None,
    }
}

/// Remove the engine handle from the registry without killing it, so the
/// caller can stop it after the slot is free for a replacement.
pub fn take_engine() -> Option<Arc<EngineAdapter>> {
    lock_registry().take()
}

/// Stop any running engine. Safe to call at shutdown or from a Tauri command.
pub fn shutdown() {
    let _ = lock_registry().take();
}

/// Kill an engine left behind by a previous run (force-quit / crash).
pub fn reap_orphans() -> anyhow::Result<Option<u32>> {
    pidfile::reap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendState {
    Running,
    Stopped,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendInfo {
    pub name: String,
    pub state: BackendState,
    pub port: u16,
    pub path: String,
}

/// Backend overview derived from settings, binary presence and process state.
pub fn list_backends(settings: &AppSettings) -> Vec<BackendInfo> {
    let live = current_engine().filter(|adapter| adapter.is_alive());
    if let Some(adapter) = live {
        return vec![BackendInfo {
            name: adapter.name().to_string(),
            state: BackendState::Running,
            port: adapter.port(),
            path: adapter.path().to_string(),
        }];
    }

    let path = settings.llama_server_path.clone().unwrap_or_default();
    let binary_exists = settings
        .llama_server_path
        .as_deref()
        .map(|candidate| Path::new(candidate).exists())
        .unwrap_or(false);
    let state = if binary_exists {
        BackendState::Stopped
    } else {
        BackendState::Error
    };

    vec![BackendInfo {
        name: "llama".to_string(),
        state,
        port: settings.effective_llama_port(),
        path,
    }]
}

/// Proxy a chat request to the live engine when available.
///
/// Returns `None` when no backend is running so the caller can report that
/// clearly. Transport failures surface as a 502 rather than being silently
/// swallowed.
pub async fn try_proxy(body: &Value) -> Option<Response> {
    let adapter = current_engine()?;
    if !adapter.is_alive() {
        return None;
    }
    match adapter.proxy(body).await {
        Ok(response) => Some(response),
        Err(err) => Some(
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": { "message": err.to_string() } })),
            )
                .into_response(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_reports_error_when_binary_is_unconfigured() {
        shutdown();
        let settings = AppSettings::default();
        let backends = list_backends(&settings);

        assert_eq!(backends.len(), 1);
        assert_eq!(backends[0].name, "llama");
        assert_eq!(backends[0].state, BackendState::Error);
        assert_eq!(backends[0].port, settings.effective_llama_port());
        assert!(backends[0].path.is_empty());
    }

    #[test]
    fn registry_reports_stopped_when_binary_exists() {
        shutdown();
        let mut settings = AppSettings::default();
        // Any existing file is enough: registry only checks existence.
        settings.llama_server_path = Some(std::env::current_exe().unwrap().display().to_string());

        let backends = list_backends(&settings);
        assert_eq!(backends[0].state, BackendState::Stopped);
        assert_eq!(
            backends[0].path,
            settings.llama_server_path.clone().unwrap()
        );
    }

    #[test]
    fn backend_info_serializes_state_as_lowercase() {
        let info = BackendInfo {
            name: "llama".to_string(),
            state: BackendState::Running,
            port: 1245,
            path: "/opt/llama-server".to_string(),
        };
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(value["state"], "running");
        assert_eq!(value["port"], 1245);
    }
}
