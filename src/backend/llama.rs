//! llama.cpp adapter: owns a `llama-server` child process and forwards
//! OpenAI-compatible requests to it. The server exposes `/health` for
//! readiness and `/v1/chat/completions` for chat.

use anyhow::{anyhow, bail, Context, Result};
use axum::{body::Body, http::header::CONTENT_TYPE, response::Response};
use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::settings::AppSettings;

use super::set_llama;

/// How long `wait_until_ready` waits for `/health` to answer 200.
/// Carry the last lines of llama-server output into a load failure so the UI
/// can show a searchable message instead of a generic timeout.
fn recent_llama_output(since: &str) -> String {
    let lines = crate::logs::tail_source_since("llama", since, 8)
        .into_iter()
        .map(|line| line.line)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        String::new()
    } else {
        format!("\nRecent llama-server output:\n{}", lines.join("\n"))
    }
}

pub const READY_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// Arguments required by `llama-server` to serve a single model locally.
pub fn build_args(model_path: &str, port: u16, threads: u32) -> Vec<String> {
    vec![
        "--model".to_string(),
        model_path.to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--threads".to_string(),
        threads.to_string(),
    ]
}

pub struct LlamaCppAdapter {
    pub name: String,
    pub path: String,
    pub port: u16,
    pub model_path: Option<String>,
    child: Mutex<Option<Child>>,
    readers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    started_at: String,
    client: Client,
}

impl LlamaCppAdapter {
    /// Spawn `llama-server` with the configured model and wait until healthy.
    pub async fn spawn(path: String, port: u16, threads: u32, model_path: String) -> Result<Self> {
        if !Path::new(&path).exists() {
            bail!("llama-server binary not found: {path}");
        }
        if !Path::new(&model_path).exists() {
            bail!("model file not found: {model_path}");
        }
        // Fail fast and clearly when another process owns the port. Otherwise
        // a foreign /health could make a child that failed to bind look ready.
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => drop(listener),
            Err(err) => bail!("llama-server port {port} is already in use: {err}"),
        }

        let args = build_args(&model_path, port, threads);
        let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut child = Command::new(&path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn {path}"))?;

        let pid = child.id();
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(crate::logs::spawn_reader("llama", stdout));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(crate::logs::spawn_reader("llama", stderr));
        }
        crate::logs::push(
            "app",
            format!("engine started pid={pid} port={port} model={model_path}"),
        );
        if let Err(err) = super::pidfile::write(&super::pidfile::PidRecord {
            pid,
            port,
            binary: path.clone(),
            model_path: model_path.clone(),
            app_pid: std::process::id(),
        }) {
            crate::logs::push("app", format!("pid file not written: {err}"));
        }

        let adapter = Self {
            name: "llama".to_string(),
            path,
            port,
            model_path: Some(model_path),
            child: Mutex::new(Some(child)),
            readers: Mutex::new(readers),
            started_at,
            client: Client::new(),
        };
        // On failure the adapter is dropped, which kills the child.
        adapter.wait_until_ready(READY_TIMEOUT).await?;
        Ok(adapter)
    }

    pub fn health_url(&self) -> String {
        format!("http://127.0.0.1:{}/health", self.port)
    }

    pub fn chat_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/chat/completions", self.port)
    }

    /// Join the stdout/stderr readers once the child has exited, so the last
    /// diagnostics are in the log buffer before an error is rendered.
    fn join_readers(&self) {
        let handles = {
            let mut guard = self.readers.lock().unwrap_or_else(|err| err.into_inner());
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }

    /// Poll `/health` until it returns 200 or `timeout` elapses.
    pub async fn wait_until_ready(&self, timeout: Duration) -> Result<()> {
        let url = self.health_url();
        let deadline = Instant::now() + timeout;
        let mut failures = Vec::new();

        loop {
            // A child that already exited cannot become ready; without this
            // check a foreign server on the same port could answer /health and
            // make a dead spawn look successful.
            if !self.is_alive() {
                self.join_readers();
                bail!(
                    "llama-server exited before becoming ready (is port {} already in use?){}",
                    self.port,
                    recent_llama_output(&self.started_at)
                );
            }
            match self.client.get(&url).send().await {
                Ok(response) if response.status() == StatusCode::OK => return Ok(()),
                Ok(response) => failures.push(format!("HTTP {}", response.status())),
                Err(err) => failures.push(err.to_string()),
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(POLL_INTERVAL.min(remaining)).await;
        }

        let last = failures.pop().unwrap_or_else(|| "no response".to_string());
        Err(anyhow!(
            "llama-server at {url} not ready within {}s ({last}){}",
            timeout.as_secs(),
            recent_llama_output(&self.started_at)
        ))
    }

    /// Send an OpenAI-compatible chat request and return the response body.
    /// The HTTP route uses [`Self::proxy`] to preserve all upstream fields;
    /// this is the direct, string-returning form exposed by the adapter.
    #[allow(dead_code)]
    pub async fn start_chat(&self, messages: &[Value], stream: bool) -> Result<String> {
        let body = json!({
            "model": self.model_name(),
            "messages": messages,
            "stream": stream,
        });
        let response = self
            .client
            .post(self.chat_url())
            .json(&body)
            .send()
            .await
            .context("request to llama-server failed")?;
        let status = response.status();
        let text = response
            .text()
            .await
            .context("read llama-server response")?;
        if !status.is_success() {
            bail!("llama-server returned {status}: {text}");
        }
        Ok(text)
    }

    /// Full proxy: streams the upstream body through, preserving SSE chunks
    /// and the upstream status/content-type.
    pub async fn proxy(&self, body: &Value) -> Result<Response> {
        let response = self
            .client
            .post(self.chat_url())
            .json(body)
            .send()
            .await
            .context("request to llama-server failed")?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("application/json")
            .to_string();

        // reqwest's byte stream yields Result<Bytes, reqwest::Error>; axum
        // accepts any error convertible into Box<dyn Error + Send + Sync>.
        let chunks = response.bytes_stream().map(|item| {
            item.map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { Box::new(err) })
        });
        let stream_body = Body::from_stream(chunks);

        Response::builder()
            .status(status)
            .header(CONTENT_TYPE, content_type)
            .body(stream_body)
            .context("build proxy response")
    }

    /// True when the tracked child has not exited yet.
    pub fn is_alive(&self) -> bool {
        let mut guard = self.child.lock().unwrap_or_else(|err| err.into_inner());
        match guard.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Terminate the child (idempotent) and reap it.
    pub fn kill(&self) -> Result<()> {
        let mut guard = self.child.lock().unwrap_or_else(|err| err.into_inner());
        let mut pid = None;
        if let Some(child) = guard.as_mut() {
            pid = Some(child.id());
            if child
                .try_wait()
                .context("check llama-server status")?
                .is_none()
            {
                child.kill().context("kill llama-server")?;
                let _ = child.wait();
            }
            guard.take();
        }
        if let Some(pid) = pid {
            super::pidfile::remove_if(pid);
        }
        crate::logs::push("app", "engine stopped");
        Ok(())
    }

    fn model_name(&self) -> &str {
        self.model_path
            .as_deref()
            .and_then(|path| Path::new(path).file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("llama")
    }
}

impl Drop for LlamaCppAdapter {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

#[cfg(test)]
impl LlamaCppAdapter {
    /// Test helper: an adapter whose child is already running, so
    /// `is_alive()` is true without spawning `llama-server`.
    pub(crate) fn test_live(port: u16) -> Self {
        Self {
            name: "llama".to_string(),
            path: "/bin/true".to_string(),
            port,
            model_path: Some("/tmp/models/model.gguf".to_string()),
            child: Mutex::new(Some(
                Command::new("sleep")
                    .arg("30")
                    .spawn()
                    .expect("spawn sleep for test"),
            )),
            readers: Mutex::new(Vec::new()),
            started_at: String::new(),
            client: Client::new(),
        }
    }
}

/// Start (or replace) the tracked llama backend using persisted settings.
pub async fn start(settings: &AppSettings, model_path: String) -> Result<()> {
    let binary = settings
        .llama_server_path
        .clone()
        .ok_or_else(|| anyhow!("llama backend unavailable: llama_server_path is not configured"))?;
    let adapter = LlamaCppAdapter::spawn(
        binary,
        settings.effective_llama_port(),
        settings.llama_threads,
        model_path,
    )
    .await?;
    set_llama(adapter);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_args_are_openai_server_compatible() {
        let expected: Vec<String> = [
            "--model",
            "/tmp/model.gguf",
            "--host",
            "127.0.0.1",
            "--port",
            "1245",
            "--threads",
            "4",
        ]
        .iter()
        .map(|part| (*part).to_string())
        .collect();

        assert_eq!(build_args("/tmp/model.gguf", 1245, 4), expected);
    }

    #[test]
    fn endpoint_urls_and_model_name_derive_from_config() {
        let adapter = LlamaCppAdapter {
            name: "llama".to_string(),
            path: "/bin/true".to_string(),
            port: 4321,
            model_path: Some("/tmp/models/model.gguf".to_string()),
            child: Mutex::new(None),
            readers: Mutex::new(Vec::new()),
            started_at: String::new(),
            client: Client::new(),
        };

        assert_eq!(adapter.health_url(), "http://127.0.0.1:4321/health");
        assert_eq!(
            adapter.chat_url(),
            "http://127.0.0.1:4321/v1/chat/completions"
        );
        assert_eq!(adapter.model_name(), "model.gguf");
        assert!(!adapter.is_alive());
    }

    #[tokio::test]
    async fn start_chat_posts_completion_and_returns_body() {
        use axum::{routing::post, Json, Router};

        async fn echo(Json(body): Json<Value>) -> Json<Value> {
            Json(json!({ "echo": body }))
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(echo)),
            )
            .await
            .unwrap();
        });

        let adapter = LlamaCppAdapter {
            name: "llama".to_string(),
            path: "/bin/true".to_string(),
            port,
            model_path: Some("/tmp/models/model.gguf".to_string()),
            child: Mutex::new(None),
            readers: Mutex::new(Vec::new()),
            started_at: String::new(),
            client: Client::new(),
        };
        let messages = vec![json!({ "role": "user", "content": "hi" })];

        let body = adapter.start_chat(&messages, false).await.unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["echo"]["model"], "model.gguf");
        assert_eq!(value["echo"]["messages"], json!(messages));
        assert_eq!(value["echo"]["stream"], false);
    }

    // ------------------------------------------------------------------
    // Real-behavior tests: spawn a real fake backend process, verify the
    // health callback fires, the process really runs (ps), kill works and
    // the process really exits.
    // ------------------------------------------------------------------

    use std::path::PathBuf;
    use std::time::{Duration, Instant};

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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms).unwrap();
        }
        path.clone()
    }

    fn model_path_for_test() -> PathBuf {
        let path = std::env::temp_dir().join("litesudio-llama-test-model.gguf");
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

    /// Poll a sync predicate until it holds or the timeout elapses.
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
        let client = Client::new();
        let url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + timeout;
        loop {
            match client.get(&url).send().await {
                Ok(resp) if resp.status() == StatusCode::OK => return true,
                _ => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }

    #[tokio::test]
    async fn spawn_fake_backend_is_alive_and_kill_stops_the_real_process() {
        let port = free_port();
        let script = std::env::temp_dir().join("litesudio-llama-fake-backend.py");
        write_fake_backend(&script);

        let adapter = LlamaCppAdapter::spawn(
            script.display().to_string(),
            port,
            4,
            model_path_for_test().display().to_string(),
        )
        .await
        .expect("spawn fake backend");

        // The readiness condition actually became true (real polling loop).
        assert!(
            wait_health(port, Duration::from_secs(10)).await,
            "/health should answer 200"
        );
        assert!(adapter.is_alive(), "adapter alive after spawn");

        // A real process runs: `ps` shows the fake backend command line.
        assert!(
            poll_until(Duration::from_secs(5), || process_count(
                &script.display().to_string()
            ) > 0),
            "ps should show the fake backend process"
        );

        // Kill: the adapter reports dead and `ps` shows no process afterwards.
        adapter.kill().expect("kill fake backend");
        assert!(
            poll_until(Duration::from_secs(5), || !adapter.is_alive()),
            "adapter should report dead after kill"
        );
        assert_eq!(
            process_count(&script.display().to_string()),
            0,
            "ps should show no fake backend process after kill"
        );
    }

    #[tokio::test]
    async fn spawn_errors_when_binary_is_missing() {
        let result = LlamaCppAdapter::spawn(
            "/nonexistent/llama-server".to_string(),
            free_port(),
            4,
            model_path_for_test().display().to_string(),
        )
        .await;
        let err = result.err().expect("spawn should fail");
        assert!(
            err.to_string().contains("not found"),
            "unexpected error: {err}"
        );
    }
}
