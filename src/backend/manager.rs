//! Process manager: tracks the backends the app has started and provides
//! start/stop/restart/list/shutdown over them.
//!
//! The real process lives in the global llama handle (`backend::llama`); this
//! manager keeps the bookkeeping (`ManagedBackend`: name, model_path, port,
//! started_at) and health re-checks through `LlamaCppAdapter::is_alive`.

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::SystemTime;

use anyhow::{anyhow, bail, Result};
use serde::Serialize;

use crate::settings::AppSettings;

use super::{
    current_engine, llama, mlx, shutdown as shutdown_engine, take_engine, BackendInfo, BackendState,
};

/// A backend the manager has started and still tracks.
#[derive(Debug, Clone, Serialize)]
pub struct ManagedBackend {
    pub name: String,
    pub model_path: String,
    pub port: u16,
    pub started_at: SystemTime,
}

#[derive(Debug, Default)]
pub struct ProcessManager {
    backends: Vec<ManagedBackend>,
}

impl ProcessManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when a globally tracked engine is alive.
    fn has_live_backend(&self) -> bool {
        current_engine().is_some_and(|adapter| adapter.is_alive())
    }

    /// Record the start of an engine.
    fn record_start(&mut self, name: &str, model_path: &str, port: u16) {
        self.backends.push(ManagedBackend {
            name: name.to_string(),
            model_path: model_path.to_string(),
            port,
            started_at: SystemTime::now(),
        });
    }

    fn backend_info(settings: &AppSettings, name: &str) -> BackendInfo {
        let (port, path) = match name {
            "mlx" => (
                settings.effective_mlx_port(),
                settings
                    .mlx_python()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
            ),
            _ => (
                settings.effective_llama_port(),
                settings.llama_server_path.clone().unwrap_or_default(),
            ),
        };
        BackendInfo {
            name: name.to_string(),
            state: BackendState::Running,
            port,
            path,
        }
    }

    /// Start the llama backend for `model_path`. Errors when a backend is
    /// already running (health re-checked via `is_alive`).
    pub async fn start(&mut self, model_path: &str) -> Result<BackendInfo> {
        self.start_llama(model_path).await
    }

    /// Start the llama.cpp backend.
    pub async fn start_llama(&mut self, model_path: &str) -> Result<BackendInfo> {
        if self.has_live_backend() {
            bail!("backend already running");
        }
        let settings = AppSettings::load();
        llama::start(&settings, model_path.to_string()).await?;
        let info = Self::backend_info(&settings, "llama");
        self.record_start("llama", model_path, info.port);
        Ok(info)
    }

    /// Start the MLX backend for a model directory.
    pub async fn start_mlx(&mut self, model_path: &str) -> Result<BackendInfo> {
        if self.has_live_backend() {
            bail!("backend already running");
        }
        let settings = AppSettings::load();
        mlx::start(&settings, model_path.to_string()).await?;
        let info = Self::backend_info(&settings, "mlx");
        self.record_start("mlx", model_path, info.port);
        Ok(info)
    }

    /// Start the backend that owns `format` (`gguf` or `mlx`).
    pub async fn start_model(&mut self, format: &str, model_path: &str) -> Result<BackendInfo> {
        if format.eq_ignore_ascii_case("mlx") {
            self.start_mlx(model_path).await
        } else {
            self.start_llama(model_path).await
        }
    }

    /// Stop the named backend and stop the global engine process.
    pub fn stop(&mut self, name: &str) -> Result<()> {
        if !self.backends.iter().any(|backend| backend.name == name) {
            bail!("unknown backend: {name}");
        }
        self.backends.retain(|backend| backend.name != name);
        // Take the handle first: the next start must not replace a dead
        // adapter whose Drop would delete the new engine's PID file.
        if let Some(adapter) = take_engine() {
            adapter.kill()?;
        }
        Ok(())
    }

    /// Restart the named backend with the model path it was started with.
    pub async fn restart(&mut self, name: &str) -> Result<BackendInfo> {
        let (format, model_path) = self
            .backends
            .iter()
            .find(|backend| backend.name == name)
            .map(|backend| {
                let format = if backend.name == "mlx" { "mlx" } else { "gguf" };
                (format, backend.model_path.clone())
            })
            .ok_or_else(|| anyhow!("unknown backend: {name}"))?;
        self.stop(name)?;
        self.start_model(format, &model_path).await
    }

    /// Drop records whose engine process is gone (crash, external kill).
    /// Returns true when stale state was cleared.
    pub fn reconcile(&mut self) -> bool {
        if self.backends.is_empty() {
            return false;
        }
        let alive = current_engine().is_some_and(|adapter| adapter.is_alive());
        if alive {
            return false;
        }
        self.backends.clear();
        crate::logs::push("app", "engine exited unexpectedly; cleared tracked backend");
        true
    }

    /// Tracked backends in start order.
    pub fn list(&self) -> Vec<ManagedBackend> {
        self.backends.clone()
    }

    /// Stop every tracked backend and clear the registry.
    pub fn shutdown(&mut self) {
        self.backends.clear();
        shutdown_engine();
    }
}

impl Drop for ProcessManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

static MANAGER: OnceLock<Mutex<ProcessManager>> = OnceLock::new();

fn manager() -> &'static Mutex<ProcessManager> {
    MANAGER.get_or_init(|| Mutex::new(ProcessManager::new()))
}

fn lock_manager() -> MutexGuard<'static, ProcessManager> {
    manager().lock().unwrap_or_else(|err| err.into_inner())
}

/// Serializes start attempts so two loads cannot both pass the "nothing
/// running" check and spawn competing engines.
static START_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn start_lock() -> &'static tokio::sync::Mutex<()> {
    START_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Start the llama backend using the shared manager. Errors when a backend
/// is already running.
pub async fn start(model_path: &str) -> Result<BackendInfo> {
    start_model("gguf", model_path).await
}

/// Start an MLX model directory using the shared manager.
pub async fn start_mlx(model_path: &str) -> Result<BackendInfo> {
    start_model("mlx", model_path).await
}

/// Start the backend that owns `format` (`gguf` or `mlx`).
pub async fn start_model(format: &str, model_path: &str) -> Result<BackendInfo> {
    let _guard = start_lock().lock().await;
    let settings = AppSettings::load();
    lock_manager().reconcile();
    if lock_manager().has_live_backend() {
        bail!("backend already running");
    }
    let name = if format.eq_ignore_ascii_case("mlx") {
        mlx::start(&settings, model_path.to_string()).await?;
        "mlx"
    } else {
        llama::start(&settings, model_path.to_string()).await?;
        "llama"
    };
    let info = ProcessManager::backend_info(&settings, name);
    lock_manager().record_start(name, model_path, info.port);
    Ok(info)
}

/// Auto-start the llama backend from persisted settings (`auto_start_llama`
/// and `last_llama_model_path`) on app launch.
pub async fn start_from_settings(settings: &AppSettings) -> Result<BackendInfo> {
    let _guard = start_lock().lock().await;
    let model_path = settings
        .last_llama_model_path
        .clone()
        .ok_or_else(|| anyhow!("no saved model to auto-start"))?;
    if lock_manager().has_live_backend() {
        bail!("backend already running");
    }
    llama::start(settings, model_path.clone()).await?;
    let info = ProcessManager::backend_info(settings, "llama");
    lock_manager().record_start("llama", &model_path, info.port);
    Ok(info)
}

/// Auto-start the MLX backend from persisted settings (`auto_start_mlx` and
/// `last_mlx_model_path`) on app launch.
pub async fn start_mlx_from_settings(settings: &AppSettings) -> Result<BackendInfo> {
    let _guard = start_lock().lock().await;
    let model_path = settings
        .last_mlx_model_path
        .clone()
        .ok_or_else(|| anyhow!("no saved MLX model to auto-start"))?;
    if lock_manager().has_live_backend() {
        bail!("backend already running");
    }
    mlx::start(settings, model_path.clone()).await?;
    let info = ProcessManager::backend_info(settings, "mlx");
    lock_manager().record_start("mlx", &model_path, info.port);
    Ok(info)
}

/// Stop the named backend.
pub fn stop(name: &str) -> Result<()> {
    lock_manager().stop(name)
}

/// Restart the named backend.
pub async fn restart(name: &str) -> Result<BackendInfo> {
    let (format, model_path) = lock_manager()
        .list()
        .iter()
        .find(|backend| backend.name == name)
        .map(|backend| {
            let format = if backend.name == "mlx" { "mlx" } else { "gguf" };
            (format, backend.model_path.clone())
        })
        .ok_or_else(|| anyhow!("unknown backend: {name}"))?;
    lock_manager().stop(name)?;
    start_model(format, &model_path).await
}

/// Tracked backends in start order (stale records pruned first).
pub fn list() -> Vec<ManagedBackend> {
    let mut manager = lock_manager();
    manager.reconcile();
    manager.list()
}

/// Stop all backends and clear the manager registry.
pub fn shutdown() {
    lock_manager().shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{current_llama, set_llama};
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::SystemTime;

    fn reset() {
        super::shutdown();
    }

    static TEST_HOME_COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Redirect `HOME` for the duration of one test so `AppSettings::save`
    /// can never overwrite the developer's real settings file.
    struct TestHome {
        previous: Option<OsString>,
        dir: PathBuf,
    }

    impl TestHome {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "simplestudio-manager-home-{}-{}",
                std::process::id(),
                TEST_HOME_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create test HOME");
            let previous = std::env::var_os("HOME");
            std::env::set_var("HOME", &dir);
            Self { previous, dir }
        }
    }

    impl Drop for TestHome {
        fn drop(&mut self) {
            match &self.previous {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn list_is_empty_when_nothing_started() {
        reset();
        assert!(ProcessManager::new().list().is_empty());
    }

    #[test]
    fn test_home_guard_redirects_settings_writes() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let _home = TestHome::new();
        let path = AppSettings::path().expect("settings path");
        assert!(
            path.to_string_lossy()
                .contains("simplestudio-manager-home-"),
            "test settings must stay inside the temporary HOME: {}",
            path.display()
        );
    }

    #[test]
    fn record_start_tracks_backend_details() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let _home = TestHome::new();
        reset();
        let mut manager = ProcessManager::new();
        manager.record_start("llama", "/tmp/models/model.gguf", 1245);
        let backends = manager.list();
        assert_eq!(backends.len(), 1);
        assert_eq!(backends[0].name, "llama");
        assert_eq!(backends[0].model_path, "/tmp/models/model.gguf");
        assert_eq!(backends[0].port, AppSettings::load().effective_llama_port());
        assert!(backends[0].started_at <= SystemTime::now());
    }

    #[tokio::test]
    async fn start_errors_when_already_running() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let mut manager = ProcessManager::new();
        set_llama(llama::LlamaCppAdapter::test_live(4321));
        assert!(manager.has_live_backend());

        let err = manager.start("/tmp/models/model.gguf").await.unwrap_err();
        assert!(err.to_string().contains("already running"));
        reset();
    }

    #[tokio::test]
    async fn start_errors_when_no_binary_configured() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let _home = TestHome::new();
        let mut settings = AppSettings::default();
        settings.llama_server_path = None;
        settings.save().expect("save settings without binary");
        let mut manager = ProcessManager::new();
        let err = manager.start("/tmp/models/model.gguf").await.unwrap_err();
        assert!(err.to_string().contains("llama_server_path"));
    }

    #[test]
    fn stop_removes_record_and_stops_global() {
        reset();
        let mut manager = ProcessManager::new();
        manager.record_start("llama", "/tmp/models/model.gguf", 1245);
        assert_eq!(manager.list().len(), 1);

        manager.stop("llama").unwrap();
        assert!(manager.list().is_empty());
    }

    #[tokio::test]
    async fn restart_unknown_backend_errors() {
        reset();
        let mut manager = ProcessManager::new();
        assert!(manager.restart("missing").await.is_err());
    }

    #[test]
    fn shutdown_clears_tracked_backends() {
        reset();
        let mut manager = ProcessManager::new();
        manager.record_start("llama", "/tmp/models/model.gguf", 1245);
        manager.shutdown();
        assert!(manager.list().is_empty());
    }

    #[test]
    fn reconcile_clears_records_when_engine_is_gone() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let mut manager = ProcessManager::new();
        manager.record_start("llama", "/tmp/models/model.gguf", 1245);
        assert!(
            manager.reconcile(),
            "a record without a live engine is stale"
        );
        assert!(manager.list().is_empty());
        assert!(!manager.reconcile(), "second pass has nothing to clear");
    }

    // ------------------------------------------------------------------
    // Real-process verification (Phase 6–7): exercise the manager against
    // a real spawned backend process, not bookkeeping stubs.
    // ------------------------------------------------------------------

    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    /// Write a small Python HTTP server that answers 200 on `/health` and
    /// parses the `--port` passed by the adapter — a stand-in fake backend.
    fn write_fake_backend(path: &PathBuf) -> PathBuf {
        let script = r#"#!/usr/bin/env python3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

port = int(sys.argv[sys.argv.index("--port") + 1])

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        status = 200 if self.path == "/health" else 404
        self.send_response(status)
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args):
        pass

HTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;
        std::fs::write(path, script).expect("write fake backend script");
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).unwrap();
        path.clone()
    }

    /// A dummy model file that exists, as required by `LlamaCppAdapter::spawn`.
    fn model_path_for_test() -> PathBuf {
        let path = std::env::temp_dir().join("litesudio-pm-test-model.gguf");
        std::fs::write(&path, b"dummy weights").ok();
        path
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind ephemeral port")
            .local_addr()
            .expect("ephemeral port")
            .port()
    }

    /// Save test settings pointing at the fake backend. Callers must hold a
    /// `TestHome` guard so this never reaches the real settings file.
    fn save_test_settings(fake_backend: &str, port: u16) {
        let mut settings = AppSettings::default();
        settings.llama_server_path = Some(fake_backend.to_string());
        settings.llama_port = port;
        settings.save().expect("save manager test settings");
    }

    /// Real PID lookup via `ps`: count lines whose command contains `needle`.
    fn process_count(needle: &str) -> usize {
        let output = std::process::Command::new("ps")
            .args(["-eo", "pid,command"])
            .output()
            .expect("run ps");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| line.contains(needle))
            .count()
    }

    /// Poll a sync predicate until it holds or the timeout elapses (real
    /// polling loop — no sleeps as substitutes).
    fn poll_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if pred() {
                return true;
            }
            if Instant::now() >= deadline {
                return pred();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Poll `/health` until it answers 200 or the timeout elapses.
    async fn wait_health(port: u16, timeout: Duration) -> bool {
        let client = reqwest::Client::new();
        let url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + timeout;
        loop {
            match client.get(&url).send().await {
                Ok(resp) if resp.status().as_u16() == 200 => return true,
                _ => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }

    /// Serializes the real-process manager tests: they share the global
    /// settings file, so they must not run concurrently.
    static PM_REAL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[tokio::test]
    async fn manager_start_spawns_real_backend_and_health_is_ready() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let _home = TestHome::new();
        let script = std::env::temp_dir().join("litesudio-pm-fake-backend.py");
        write_fake_backend(&script);
        let port = free_port();
        save_test_settings(&script.display().to_string(), port);
        let model = model_path_for_test();

        let info = super::start(&model.display().to_string())
            .await
            .expect("manager start with fake backend");
        assert_eq!(info.name, "llama");
        assert_eq!(info.port, port);

        // The adapter is tracked and alive.
        let adapter = current_llama().expect("adapter registered");
        assert!(adapter.is_alive(), "tracked adapter must be alive");

        // A real process runs: `ps` shows the fake backend command line.
        assert!(
            poll_until(Duration::from_secs(5), || process_count(
                &script.display().to_string()
            ) > 0),
            "ps should show the fake backend process"
        );

        // Readiness: /health actually answers 200 within a timeout.
        assert!(
            wait_health(port, Duration::from_secs(10)).await,
            "/health should answer 200 within timeout"
        );

        // Bookkeeping lists the started backend.
        let list = super::list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "llama");
        assert_eq!(list[0].port, port);
        assert_eq!(list[0].model_path, model.display().to_string());

        // Stop: the real process exits and the adapter reports dead.
        super::stop("llama").expect("manager stop");
        assert!(
            current_engine().is_none(),
            "stop must release the engine slot for the next start"
        );
        assert!(
            poll_until(Duration::from_secs(5), || !adapter.is_alive()),
            "adapter should report dead after stop"
        );
        assert!(
            poll_until(Duration::from_secs(5), || process_count(
                &script.display().to_string()
            ) == 0),
            "ps should show no fake backend process after stop"
        );
    }

    #[tokio::test]
    async fn manager_restart_relaunches_the_backend() {
        let _guard = PM_REAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let _home = TestHome::new();
        let script = std::env::temp_dir().join("litesudio-pm-fake-backend.py");
        write_fake_backend(&script);
        let port = free_port();
        save_test_settings(&script.display().to_string(), port);

        let info = super::start(&model_path_for_test().display().to_string())
            .await
            .expect("initial start");
        assert_eq!(info.port, port);
        let adapter = current_llama().expect("adapter registered");
        assert!(adapter.is_alive());

        let info = super::restart("llama").await.expect("restart");
        assert_eq!(info.name, "llama");

        // Restart stopped then started the backend: it is alive again.
        assert!(
            poll_until(Duration::from_secs(5), || current_llama()
                .is_some_and(|a| a.is_alive())),
            "restarted backend should be alive"
        );
        assert_eq!(super::list().len(), 1);
        assert!(
            wait_health(port, Duration::from_secs(10)).await,
            "restarted backend /health answers 200"
        );

        super::stop("llama").ok();
    }
}
