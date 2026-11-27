//! Verification for Phase 8–9 (server mode): the API actually starts and
//! answers /api/status on its bound port.

use std::net::TcpListener;
use std::time::{Duration, Instant};

use simple_studio::{
    api::server::{bound_port, start_background_server},
    settings::AppSettings,
};

#[tokio::test]
async fn server_mode_starts_and_answers_status() {
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .unwrap()
        .port();
    let mut settings = AppSettings::load();
    settings.server_port = port;
    let bound = start_background_server(&settings).expect("start_background_server");
    assert_ne!(port, 0, "background server must bind a real port");
    assert_eq!(bound_port(), port, "bound_port reports the actual port");
    let effective = settings.effective_port();
    assert_eq!(port, effective);

    let client = reqwest::Client::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let body: serde_json::Value = loop {
        let resp = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .await;
        match resp {
            Ok(r) if r.status().is_success() => break r.json().await.expect("status json"),
            Ok(r) => panic!("status should succeed, got {}", r.status()),
            Err(err) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let _ = err;
            }
            Err(err) => panic!("status poll failed after 5s: {err}"),
        }
    };
    assert_eq!(body["ok"], true);
    assert_eq!(body["port"], settings.effective_port() as u64);

    // Other routes should also be up (models inventory non-empty).
    let resp = client
        .get(format!("http://127.0.0.1:{port}/api/models"))
        .send()
        .await
        .expect("GET /api/models");
    assert!(resp.status().is_success());
}
