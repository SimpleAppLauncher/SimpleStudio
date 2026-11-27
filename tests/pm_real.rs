//! Verification for Phase 6–7 (Process Manager): real process behavior.
//! `llama_server_path` points at an executable script that spawns a real
//! HTTP server answering `/health` with 200, so the manager bookkeeping and
//! process lifecycle run against a genuinely alive process.

use std::{
    fs,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};

use simple_studio::backend;
use simple_studio::settings::AppSettings;

/// Keep tests from touching the user's real settings file.
fn isolate_home() {
    let dir = std::env::temp_dir().join("litestudio-test-home-pm-real");
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("HOME", dir);
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

const FAKE_SERVER: &str = r#"#!/bin/sh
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

fn install_settings() -> String {
    let script = "/tmp/pm_fake_llama.sh";
    fs::write(script, FAKE_SERVER).expect("write fake server script");
    fs::set_permissions(script, fs::Permissions::from_mode(0o755)).expect("chmod script");

    let mut settings = AppSettings::load();
    settings.llama_server_path = Some(script.to_string());
    settings.llama_port = free_port();
    settings.save().expect("save settings");
    script.to_string()
}

#[tokio::test]
async fn pm_real_lifecycle_rounds() {
    isolate_home();
    let original_settings = AppSettings::load();
    let script = install_settings();
    backend::shutdown();
    let model_path = "/tmp/SimpleStudio-pm-real.gguf";
    fs::write(model_path, b"dummy").expect("write dummy model");

    // Round 1: start + stop against the real spawned process.
    let info = backend::manager::start(model_path).await.expect("start");
    assert_eq!(info.name, "llama");
    assert_eq!(info.path, script);
    assert_eq!(info.port, AppSettings::load().effective_llama_port());

    let adapter = backend::current_llama().expect("adapter");
    assert!(adapter.is_alive(), "spawned process should be alive");

    let deadline = Instant::now() + Duration::from_secs(5);
    while adapter
        .wait_until_ready(Duration::from_millis(200))
        .await
        .is_err()
    {
        assert!(Instant::now() < deadline, "health should become ready");
    }

    let backends = backend::manager::list();
    assert_eq!(backends.len(), 1);
    assert_eq!(backends[0].name, "llama");
    assert_eq!(backends[0].model_path, model_path);

    backend::manager::stop("llama").expect("stop");
    assert!(
        backend::manager::list().is_empty(),
        "list clears after stop"
    );
    assert!(!adapter.is_alive(), "process dead after stop");

    // Round 2: start again, reject a double start, then restart.
    backend::manager::start(model_path)
        .await
        .expect("start again");
    let err = backend::manager::start(model_path)
        .await
        .expect_err("double start should fail");
    assert!(
        err.to_string().contains("already running"),
        "unexpected error: {err}"
    );
    backend::manager::restart("llama").await.expect("restart");
    assert!(backend::current_llama().is_some_and(|a| a.is_alive()));

    backend::manager::shutdown();
    assert!(backend::manager::list().is_empty());
    assert!(!backend::current_llama().is_some_and(|a| a.is_alive()));

    original_settings.save().expect("restore settings");
}

/// Stricter rounds on the global manager API.
#[tokio::test]
async fn pm_global_api_strict_edges() {
    isolate_home();
    backend::shutdown();

    // stop() of an unknown name should error (strictness).
    let result = backend::manager::stop("no-such-backend");
    assert!(
        result.is_err(),
        "stopping an unknown backend should be an error"
    );

    // restart of an unknown name errors.
    assert!(backend::manager::restart("no-such-backend").await.is_err());

    // start() with a model that does not exist errors and records nothing.
    let result = backend::manager::start("/tmp/definitely-missing-model.gguf").await;
    assert!(result.is_err(), "start with missing model should fail");
    assert!(
        backend::manager::list().is_empty(),
        "no records on failed start"
    );

    backend::shutdown();
}
