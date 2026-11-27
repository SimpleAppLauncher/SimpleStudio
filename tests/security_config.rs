//! Security configuration must stay safe by default.

use std::fs;
use std::path::PathBuf;

fn config() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
    serde_json::from_str(&fs::read_to_string(path).expect("read tauri.conf.json"))
        .expect("parse tauri.conf.json")
}

#[test]
fn packaged_webview_has_a_strict_content_security_policy() {
    let config = config();
    let csp = config["app"]["security"]["csp"]
        .as_str()
        .expect("csp must be a string, not null");
    assert!(
        csp.contains("default-src 'self'"),
        "CSP must default-deny: {csp}"
    );
    assert!(
        csp.contains("script-src 'self'"),
        "scripts must be same-origin: {csp}"
    );
    assert!(
        !csp.contains("'unsafe-eval'"),
        "eval must stay blocked: {csp}"
    );
    assert!(
        !csp.contains("script-src 'unsafe-inline'"),
        "inline scripts stay blocked: {csp}"
    );
    assert!(
        csp.contains("object-src 'none'"),
        "plugins must stay blocked: {csp}"
    );
    assert!(
        csp.contains("connect-src") && csp.contains("ipc:"),
        "Tauri IPC must remain reachable: {csp}"
    );
    assert!(
        csp.contains("http://127.0.0.1:*"),
        "the loopback API must remain reachable: {csp}"
    );
}
