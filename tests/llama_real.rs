//! Verification for Phase 5–6 (llama.cpp adapter): real `llama-server` spawn.

use std::net::TcpListener;

use simple_studio::backend::llama::{build_args, LlamaCppAdapter};
use simple_studio::models;
use simple_studio::settings::AppSettings;

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

fn healthy_gguf() -> String {
    let mut settings = AppSettings::default();
    settings.llama_server_path =
        Some("/Users/giathinh/.lmstudio/llama/llama-b12359/llama-server".to_string());
    settings
        .llama_server_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|_| settings.llama_server_path.unwrap())
        .expect("llama-server binary exists")
}

#[tokio::test]
async fn adapter_spawns_and_serves_real_gguf() {
    // args contract is part of the adapter contract.
    assert_eq!(
        build_args("/m/x.gguf", 1234, 4),
        vec![
            "--model",
            "/m/x.gguf",
            "--host",
            "127.0.0.1",
            "--port",
            "1234",
            "--threads",
            "4"
        ]
    );

    let binary = healthy_gguf();
    let model = models::model_views()
        .into_iter()
        .filter(|view| view.format == "gguf" && view.runnable)
        .filter_map(|view| view.weights_path)
        .find(|path| path.ends_with(".gguf") && std::path::Path::new(path).is_file())
        .expect("a runnable real GGUF exists in the local inventory");

    let port = free_port();
    let adapter = LlamaCppAdapter::spawn(binary, port, 4, model)
        .await
        .expect("spawn real llama-server");

    assert!(adapter.is_alive(), "server process alive after ready");
    assert_eq!(adapter.port, port);

    // Health must be a real 200 through wait_until_ready.
    adapter
        .wait_until_ready(std::time::Duration::from_secs(30))
        .await
        .expect("health ready");

    adapter.kill().expect("kill");
    assert!(!adapter.is_alive(), "dead after kill");
}
