//! Shared helpers for tests that need a real llama-server and GGUF model.
//!
//! CI has neither, so these helpers return `None` and the caller skips with a
//! clear message. Contributors with LM Studio installed get the real path by
//! default; `SIMPLESTUDIO_LLAMA_SERVER` and `SIMPLESTUDIO_REAL_GGUF` override
//! both.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// Original home directory, even after a test rewrites `HOME` to isolate
/// settings. `isolate_home` helpers set `SIMPLESTUDIO_ORIGINAL_HOME` first.
fn home() -> Option<PathBuf> {
    std::env::var_os("SIMPLESTUDIO_ORIGINAL_HOME")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn real_llama_server() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SIMPLESTUDIO_LLAMA_SERVER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let root = home()?.join(".lmstudio").join("llama");
    let mut candidates = vec![root.join("llama-server")];
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            candidates.push(entry.path().join("llama-server"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn real_gguf_model() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SIMPLESTUDIO_REAL_GGUF") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }

    let inventory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("artifacts")
        .join("models-inventory.json");
    let text = std::fs::read_to_string(inventory).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let models = value.get("models")?.as_array()?;

    let mut best: Option<(u64, PathBuf)> = None;
    for model in models {
        if model.get("format").and_then(|v| v.as_str()) != Some("gguf") {
            continue;
        }
        let name = model
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_lowercase();
        if name.contains("inkling") {
            continue;
        }
        let Some(path) = model.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        for candidate in gguf_files(Path::new(path)) {
            let size = std::fs::metadata(&candidate).map(|m| m.len()).unwrap_or(0);
            if best.as_ref().is_none_or(|(best_size, _)| size < *best_size) {
                best = Some((size, candidate));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// A model directory usually holds one or more `.gguf` files. Keep the list
/// shallow: LM Studio keeps weights directly in the model folder.
fn gguf_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return if is_gguf(path) {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| is_gguf(candidate))
        .collect()
}

fn is_gguf(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_lowercase();
    name.ends_with(".gguf") && !name.contains("mmproj")
}

pub fn require_real_llama() -> bool {
    if real_llama_server().is_some() && real_gguf_model().is_some() {
        true
    } else {
        eprintln!(
            "SKIP: real llama-server/GGUF not available; set SIMPLESTUDIO_LLAMA_SERVER and SIMPLESTUDIO_REAL_GGUF"
        );
        false
    }
}
