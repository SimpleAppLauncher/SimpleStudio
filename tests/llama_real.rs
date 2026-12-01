//! Verification for Phase 5–6 (llama.cpp adapter): real `llama-server` spawn.

use std::net::TcpListener;

mod common;

use simple_studio::backend::llama::{build_args, LlamaCppAdapter};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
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

    let Some(binary) = common::real_llama_server() else {
        eprintln!(
            "SKIP: real llama-server/GGUF not available; set SIMPLESTUDIO_LLAMA_SERVER and SIMPLESTUDIO_REAL_GGUF"
        );
        return;
    };
    let Some(model) = common::real_gguf_model() else {
        eprintln!(
            "SKIP: real llama-server/GGUF not available; set SIMPLESTUDIO_LLAMA_SERVER and SIMPLESTUDIO_REAL_GGUF"
        );
        return;
    };
    let model = model.display().to_string();

    let port = free_port();
    let adapter = LlamaCppAdapter::spawn(binary.display().to_string(), port, 4, model)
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
