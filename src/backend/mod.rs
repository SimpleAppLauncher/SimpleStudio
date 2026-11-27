//! External engine adapters (currently llama.cpp only).
//!
//! The process manager in [`manager`] is the source of truth for
//! `GET /api/backends`; `list_backends` still reports live state for callers
//! that only want the current status. At most one `llama-server` process is
//! tracked at a time.

pub mod llama;
pub mod manager;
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

/// Handle to the running llama.cpp adapter, if one has been started.
static LLAMA: OnceLock<Mutex<Option<Arc<LlamaCppAdapter>>>> = OnceLock::new();

fn llama_registry() -> &'static Mutex<Option<Arc<LlamaCppAdapter>>> {
    LLAMA.get_or_init(|| Mutex::new(None))
}

fn lock_registry() -> std::sync::MutexGuard<'static, Option<Arc<LlamaCppAdapter>>> {
    llama_registry()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
}

/// Replace the tracked adapter. Dropping the previous handle kills its child.
pub(crate) fn set_llama(adapter: LlamaCppAdapter) {
    *lock_registry() = Some(Arc::new(adapter));
}

/// Clone the current handle so callers can await without holding the lock.
pub fn current_llama() -> Option<Arc<LlamaCppAdapter>> {
    lock_registry().clone()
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
    let path = settings.llama_server_path.clone().unwrap_or_default();
    let binary_exists = settings
        .llama_server_path
        .as_deref()
        .map(|candidate| Path::new(candidate).exists())
        .unwrap_or(false);
    let live = current_llama().filter(|adapter| adapter.is_alive());

    let state = if live.is_some() {
        BackendState::Running
    } else if !binary_exists {
        BackendState::Error
    } else {
        BackendState::Stopped
    };

    // Prefer the process's own config when it is live; otherwise report what
    // settings would be used for the next start.
    let (name, port, path) = match live {
        Some(adapter) => (adapter.name.clone(), adapter.port, adapter.path.clone()),
        None => ("llama".to_string(), settings.effective_llama_port(), path),
    };

    vec![BackendInfo {
        name,
        state,
        port,
        path,
    }]
}

/// Proxy a chat request to llama.cpp when available.
///
/// Returns `None` when no backend is running so the caller can fall back to
/// its existing stub. Transport failures surface as a 502 rather than being
/// silently swallowed.
pub async fn try_llama_proxy(body: &Value) -> Option<Response> {
    let adapter = current_llama()?;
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
