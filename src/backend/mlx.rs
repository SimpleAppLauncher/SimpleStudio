//! MLX adapter: owns an `mlx_lm.server` child process and forwards
//! OpenAI-compatible requests to it. The server exposes `/health` for
//! readiness and `/v1/chat/completions` for chat.
//!
//! MLX models are directories, not single files: the server receives the
//! directory that contains `config.json`, the tokenizer and safetensors.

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

use super::set_mlx;

/// MLX loads weights into unified memory; a 12B 4-bit model can take longer
/// than llama.cpp's mmap path.
pub const READY_TIMEOUT: Duration = Duration::from_secs(180);
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Arguments for `python -m mlx_lm server`.
pub fn build_args(model_path: &str, port: u16) -> Vec<String> {
    vec![
        "-m".to_string(),
        "mlx_lm".to_string(),
        "server".to_string(),
        "--model".to_string(),
        model_path.to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
    ]
}

#[derive(Debug)]
pub struct MlxAdapter {
    pub name: String,
    pub path: String,
    pub port: u16,
    pub model_path: Option<String>,
    child: Mutex<Option<Child>>,
    client: Client,
}

impl MlxAdapter {
    /// Spawn the MLX server with the configured model directory and wait
    /// until it is healthy.
    pub async fn spawn(python: String, port: u16, model_path: String) -> Result<Self> {
        if !Path::new(&python).is_file() {
            bail!("MLX Python not found: {python}");
        }
        if !Path::new(&model_path).is_dir() {
            bail!("MLX model directory not found: {model_path}");
        }
        // A foreign server on the port would make a failed child look ready.
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => drop(listener),
            Err(err) => bail!("MLX port {port} is already in use: {err}"),
        }

        let args = build_args(&model_path, port);
        let mut child = Command::new(&python)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn {python} -m mlx_lm server"))?;

        let pid = child.id();
        if let Some(stdout) = child.stdout.take() {
            crate::logs::spawn_reader("mlx", stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            crate::logs::spawn_reader("mlx", stderr);
        }
        crate::logs::push(
            "app",
            format!("MLX engine started pid={pid} port={port} model={model_path}"),
        );
        if let Err(err) = super::pidfile::write(&super::pidfile::PidRecord {
            pid,
            port,
            // A venv Python re-execs the framework interpreter, so `ps` shows
            // that path, not the venv path. The module name is stable.
            binary: "mlx_lm".to_string(),
            model_path: model_path.clone(),
            app_pid: std::process::id(),
        }) {
            crate::logs::push("app", format!("pid file not written: {err}"));
        }

        let adapter = Self {
            name: "mlx".to_string(),
            path: python,
            port,
            model_path: Some(model_path),
            child: Mutex::new(Some(child)),
            client: Client::new(),
        };
        adapter.wait_until_ready(READY_TIMEOUT).await?;
        Ok(adapter)
    }

    pub fn health_url(&self) -> String {
        format!("http://127.0.0.1:{}/health", self.port)
    }

    pub fn chat_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/chat/completions", self.port)
    }

    /// Poll `/health` until it returns 200 or `timeout` elapses.
    pub async fn wait_until_ready(&self, timeout: Duration) -> Result<()> {
        let url = self.health_url();
        let deadline = Instant::now() + timeout;
        let mut failures = Vec::new();

        loop {
            if !self.is_alive() {
                bail!(
                    "MLX server exited before becoming ready (is port {} already in use?)",
                    self.port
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
            "MLX server at {url} not ready within {}s ({last})",
            timeout.as_secs()
        ))
    }

    /// MLX resolves the `model` field as a local path (or a Hugging Face repo),
    /// so the UI's display name must be replaced before forwarding.
    fn upstream_body(&self, body: &Value) -> Value {
        let mut body = body.clone();
        if let Some(object) = body.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(self.model_path.clone().unwrap_or_else(|| "mlx".to_string())),
            );
        }
        body
    }

    /// Send an OpenAI-compatible chat request and return the response body.
    #[allow(dead_code)]
    pub async fn start_chat(&self, messages: &[Value], stream: bool) -> Result<String> {
        let body = json!({
            "model": self.model_path.as_deref().unwrap_or("mlx"),
            "messages": messages,
            "stream": stream,
        });
        let response = self
            .client
            .post(self.chat_url())
            .json(&body)
            .send()
            .await
            .context("request to MLX server failed")?;
        let status = response.status();
        let text = response.text().await.context("read MLX server response")?;
        if !status.is_success() {
            bail!("MLX server returned {status}: {text}");
        }
        Ok(text)
    }

    /// Full proxy: streams the upstream body through, preserving SSE chunks
    /// and the upstream status/content-type.
    pub async fn proxy(&self, body: &Value) -> Result<Response> {
        let response = self
            .client
            .post(self.chat_url())
            .json(&self.upstream_body(body))
            .send()
            .await
            .context("request to MLX server failed")?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("application/json")
            .to_string();

        let chunks = response.bytes_stream().map(|item| {
            item.map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { Box::new(err) })
        });
        let stream_body = Body::from_stream(chunks);

        Ok(Response::builder()
            .status(status)
            .header(CONTENT_TYPE, content_type)
            .body(stream_body)
            .context("build proxy response")?)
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
                .context("check MLX server status")?
                .is_none()
            {
                child.kill().context("kill MLX server")?;
                let _ = child.wait();
            }
            guard.take();
        }
        if let Some(pid) = pid {
            super::pidfile::remove_if(pid);
        }
        crate::logs::push("app", "MLX engine stopped");
        Ok(())
    }
}

impl Drop for MlxAdapter {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

/// Start (or replace) the tracked MLX backend using persisted settings.
pub async fn start(settings: &AppSettings, model_path: String) -> Result<()> {
    let python = settings.mlx_python().ok_or_else(|| {
        anyhow!("MLX backend unavailable: set mlx_python_path to a Python with mlx-lm installed")
    })?;
    let adapter = MlxAdapter::spawn(
        python.display().to_string(),
        settings.effective_mlx_port(),
        model_path,
    )
    .await?;
    set_mlx(adapter);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[test]
    fn build_args_target_the_mlx_lm_server() {
        let expected: Vec<String> = [
            "-m",
            "mlx_lm",
            "server",
            "--model",
            "/tmp/model-dir",
            "--host",
            "127.0.0.1",
            "--port",
            "1246",
        ]
        .iter()
        .map(|part| (*part).to_string())
        .collect();
        assert_eq!(build_args("/tmp/model-dir", 1246), expected);
    }

    fn write_fake_server(path: &PathBuf) -> PathBuf {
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

    def do_POST(self):
        length = int(self.headers.get("content-length", 0))
        payload = self.rfile.read(length)
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, *args):
        pass

HTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;
        std::fs::write(path, script).expect("write fake MLX server");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms).unwrap();
        }
        path.clone()
    }

    fn model_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("simplestudio-mlx-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(dir.join("config.json"), b"{}").ok();
        dir
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind ephemeral port")
            .local_addr()
            .expect("ephemeral port")
            .port()
    }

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

    #[tokio::test]
    async fn spawn_fake_mlx_server_is_alive_and_kill_stops_it() {
        let port = free_port();
        let script =
            std::env::temp_dir().join(format!("simplestudio-mlx-fake-{}.py", std::process::id()));
        write_fake_server(&script);
        let adapter = MlxAdapter::spawn(
            script.display().to_string(),
            port,
            model_dir().display().to_string(),
        )
        .await
        .expect("spawn fake MLX server");

        assert_eq!(adapter.name, "mlx");
        assert!(adapter.is_alive());
        assert!(
            process_count(&script.display().to_string()) > 0,
            "ps should show the MLX child"
        );

        adapter.kill().expect("kill MLX child");
        assert!(!adapter.is_alive());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && process_count(&script.display().to_string()) > 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(process_count(&script.display().to_string()), 0);
    }

    #[tokio::test]
    async fn proxy_replaces_the_display_name_with_the_local_model_path() {
        let port = free_port();
        let script = std::env::temp_dir().join(format!(
            "simplestudio-mlx-fake-proxy-{}.py",
            std::process::id()
        ));
        write_fake_server(&script);
        let model = model_dir();
        let adapter = MlxAdapter::spawn(
            script.display().to_string(),
            port,
            model.display().to_string(),
        )
        .await
        .expect("spawn fake MLX server");

        let response = adapter
            .proxy(&json!({
                "model": "pretty-display-name",
                "messages": [{"role": "user", "content": "hi"}],
                "stream": false,
            }))
            .await
            .expect("proxy request");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read proxied body");
        let echoed: Value = serde_json::from_slice(&bytes).expect("echoed JSON");
        assert_eq!(
            echoed["model"],
            Value::String(model.display().to_string()),
            "MLX must receive the local directory, not the UI display name"
        );

        adapter.kill().expect("kill fake MLX server");
    }

    #[tokio::test]
    async fn spawn_rejects_missing_python_or_model() {
        let port = free_port();
        let err = MlxAdapter::spawn(
            "/definitely/missing/python".to_string(),
            port,
            model_dir().display().to_string(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("MLX Python not found"));

        let err = MlxAdapter::spawn(
            std::env::current_exe().unwrap().display().to_string(),
            port,
            "/definitely/missing/model".to_string(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("model directory not found"));
    }
}
