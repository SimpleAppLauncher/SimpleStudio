//! Model inventory view: turns the discovery artifact into the shape the UI
//! needs, and decides which models the pinned llama.cpp build can load.
//!
//! The discovery script (`scripts/discover_models.py`) owns filesystem
//! scanning and GGUF header parsing. This module only refuses to duplicate
//! that work at runtime: it reads the artifact and applies engine-specific
//! rules.

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::backend::{self, manager};
use crate::downloads;
use crate::settings::AppSettings;

/// llama.cpp release the app fetches and tests against.
pub const LLAMA_BUILD: &str = "b12359";

/// Architectures registered by llama.cpp b12359 (`LLM_ARCH_NAMES` in
/// `src/llama-arch.cpp`). Verified against the pinned tag; see
/// `docs/llama-arch-support.md`. Non-chat entries (`clip`, `t5encoder`, ...)
/// are harmless here: only GGUF files that report them could match.
pub const SUPPORTED_ARCHS: &[&str] = &[
    "clip",
    "llama",
    "llama4",
    "deci",
    "falcon",
    "grok",
    "gpt2",
    "gptj",
    "gptneox",
    "mpt",
    "baichuan",
    "starcoder",
    "refact",
    "bert",
    "modern-bert",
    "nomic-bert",
    "nomic-bert-moe",
    "neo-bert",
    "jina-bert-v2",
    "jina-bert-v3",
    "eurobert",
    "bloom",
    "stablelm",
    "qwen",
    "qwen2",
    "qwen2moe",
    "qwen2vl",
    "sensenova_u1",
    "qwen3",
    "flint",
    "qwen3moe",
    "clover_moe",
    "qwen3next",
    "qwen3vl",
    "qwen3vlmoe",
    "qwen35",
    "qwen35moe",
    "clef",
    "vllm-decision2",
    "qwen4exp",
    "phi2",
    "phi3",
    "phimoe",
    "plamo",
    "plamo2",
    "plamo3",
    "codeshell",
    "orion",
    "internlm2",
    "minicpm",
    "minicpm3",
    "gemma",
    "gemma2",
    "gemma3",
    "gemma3n",
    "gemma4",
    "gemma4-assistant",
    "gemma-embedding",
    "gemma-embedding2",
    "starcoder2",
    "mamba",
    "mamba2",
    "maple",
    "jamba",
    "falcon-h1",
    "xverse",
    "command-r",
    "cohere2",
    "cohere2moe",
    "dbrx",
    "olmo",
    "olmo2",
    "olmoe",
    "muse-glimmer",
    "muse-spark",
    "openelm",
    "arctic",
    "deepseek",
    "deepseek2",
    "deepseek2-ocr",
    "deepseek32",
    "deepseek4",
    "deepseek41",
    "xing4_0",
    "chatglm",
    "glm4",
    "glm4moe",
    "glm-dsa",
    "bitnet",
    "t5",
    "t5encoder",
    "jais",
    "jais2",
    "nemotron",
    "nemotron_h",
    "nemotron_h_moe",
    "metis16",
    "exaone",
    "exaone4",
    "exaone-moe",
    "rwkv6",
    "rwkv6qwen2",
    "rwkv7",
    "arwkv7",
    "granite",
    "granitemoe",
    "granitehybrid",
    "graniteswitch",
    "granite_swa",
    "chameleon",
    "wavtokenizer-dec",
    "plm",
    "bailingmoe",
    "bailingmoe2",
    "bailingmoe3",
    "dots1",
    "dots3note",
    "arcee",
    "afmoe",
    "laguna",
    "ernie4_5",
    "ernie4_5-moe",
    "hunyuan-moe",
    "hunyuan-dense",
    "hunyuan_vl",
    "hy_v3",
    "hy_v4",
    "smollm3",
    "gpt-oss",
    "lfm2",
    "lfm2moe",
    "lfm3",
    "dream",
    "smallthinker",
    "llada",
    "llada-moe",
    "seed_oss",
    "grovemoe",
    "apertus",
    "minimax-01",
    "hrm_text",
    "limite",
    "minimax-m2",
    "minimax-m3",
    "cogvlm",
    "rnd1",
    "pangu-embedded",
    "mistral3",
    "eagle3",
    "dflash",
    "mistral4",
    "mistral-large4",
    "paddleocr",
    "mimo2",
    "step35",
    "spark2_5",
    "llama-embed",
    "maincoder",
    "maion-coder",
    "kimi-linear",
    "kimi-k3",
    "kimi-k31",
    "glm5-next",
    "talkie",
    "mellum",
    "nanbeige",
    "qwen3tts",
    "pockettts",
    "k2-horizon",
    "beam",
    "kolibri1",
    "ricursive",
];

#[derive(Debug, Clone, Serialize)]
pub struct ModelView {
    pub name: String,
    pub path: String,
    pub format: String,
    pub architecture: Option<String>,
    pub size: u64,
    pub size_human: String,
    /// The GGUF weights file `llama-server` should load (mmproj/clip excluded).
    pub weights_path: Option<String>,
    pub runnable: bool,
    /// Empty when runnable; explains the missing capability otherwise.
    pub reason: String,
    pub loaded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadedModel {
    pub name: String,
    /// Engine that owns the process: `llama` or `mlx`.
    pub engine: String,
    pub model_path: String,
    pub port: u16,
    pub started_at: String,
}

pub fn inventory_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("artifacts")
        .join("models-inventory.json")
}

pub fn read_inventory() -> Value {
    fs::read_to_string(inventory_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| serde_json::json!({ "models": [] }))
}

/// Pick the main weights file out of a GGUF directory: the first file that is
/// neither a vision projector (`mmproj-*`) nor a `clip` architecture.
fn weights_file(model: &Value) -> Option<String> {
    let files = model.get("metadata")?.get("files")?.as_array()?;
    let dir = model.get("path")?.as_str()?;
    let chosen = files.iter().find(|file| {
        let name = file.get("file").and_then(Value::as_str).unwrap_or("");
        let arch = file
            .get("general.architecture")
            .and_then(Value::as_str)
            .unwrap_or("");
        !name.to_ascii_lowercase().starts_with("mmproj") && arch != "clip"
    })?;
    let file = chosen.get("file")?.as_str()?;
    Some(PathBuf::from(dir).join(file).display().to_string())
}

/// MLX architectures the pinned `mlx-lm` release cannot load. Keep this list
/// small and evidence-based: unknown architectures are attempted by the
/// server, whose error is surfaced to the user.
pub const MLX_UNSUPPORTED_ARCHS: &[&str] = &["inkling2_loop"];

fn runnability(
    format: &str,
    arch: Option<&str>,
    weights: Option<&str>,
    llama_available: bool,
    mlx_available: bool,
) -> (bool, String) {
    if format == "mlx" {
        if weights.is_none() {
            return (false, "No model directory found".to_string());
        }
        if let Some(arch) = arch {
            if MLX_UNSUPPORTED_ARCHS.contains(&arch) {
                return (
                    false,
                    format!("mlx-lm does not support the '{arch}' architecture"),
                );
            }
        }
        if !mlx_available {
            return (
                false,
                "MLX Python environment not found. Set mlx_python_path in Settings.".to_string(),
            );
        }
        return (true, String::new());
    }
    if format != "gguf" {
        return (false, format!("Unsupported model format: {format}"));
    }
    if weights.is_none() {
        return (
            false,
            "No weights file found in the model directory".to_string(),
        );
    }
    match arch {
        Some(arch) if SUPPORTED_ARCHS.contains(&arch) => {
            if !llama_available {
                return (
                    false,
                    "llama-server is not configured. Set llama_server_path in Settings."
                        .to_string(),
                );
            }
            (true, String::new())
        }
        Some(arch) => (
            false,
            format!("llama.cpp {LLAMA_BUILD} does not support the '{arch}' architecture"),
        ),
        None => (
            false,
            "GGUF header did not report an architecture".to_string(),
        ),
    }
}

/// Models downloaded by the in-app Hugging Face downloader.
fn downloaded_views(llama_available: bool) -> Vec<ModelView> {
    downloaded_views_from(&downloads::list(), llama_available)
}

/// Build picker entries for downloaded models, reading each GGUF header so an
/// unsupported architecture is reported before llama.cpp is spawned.
pub fn downloaded_views_from(
    models: &[downloads::DownloadedModel],
    llama_available: bool,
) -> Vec<ModelView> {
    models
        .iter()
        .map(|model| {
            let path = std::path::Path::new(&model.path);
            let exists = path.is_file();
            let projector = model.file.to_ascii_lowercase().contains("mmproj");
            let (architecture, runnable, reason) = if !exists {
                (
                    None,
                    false,
                    "The downloaded model file is missing.".to_string(),
                )
            } else if projector {
                (
                    None,
                    false,
                    "This is a vision projector (mmproj), not a standalone chat model.".to_string(),
                )
            } else {
                match crate::gguf::read_architecture(path) {
                    Ok(arch) if matches!(arch.as_deref(), Some("clip") | Some("t5encoder")) => (
                        arch,
                        false,
                        "This is a vision or text projector (clip/t5encoder), not a standalone chat model."
                            .to_string(),
                    ),
                    Ok(arch) => {
                        let (runnable, reason) = runnability(
                            "gguf",
                            arch.as_deref(),
                            Some(&model.path),
                            llama_available,
                            false,
                        );
                        (arch, runnable, reason)
                    }
                    Err(err) => (
                        None,
                        false,
                        format!("Could not read the GGUF header: {err}"),
                    ),
                }
            };
            ModelView {
                name: model.name.clone(),
                path: model.path.clone(),
                format: "gguf".to_string(),
                architecture,
                size: model.size,
                size_human: downloads::human_size(model.size),
                weights_path: Some(model.path.clone()),
                runnable,
                reason,
                loaded: false,
            }
        })
        .collect()
}

/// Scan the user's configured model folders for GGUF files at runtime.
///
/// The inventory artifact is produced on a developer machine and points at
/// paths that do not exist on a fresh install. This is the discovery path that
/// makes "install it and it finds my model" work for real users.
pub fn local_model_views(llama_available: bool) -> Vec<ModelView> {
    let settings = AppSettings::load();
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for dir in &settings.model_dirs {
        let root = crate::settings::expand_user_path(dir);
        walk_gguf(&root, 0, &mut files, &mut seen);
        if files.len() >= MAX_SCAN_FILES {
            break;
        }
    }
    local_views_from(&files, llama_available)
}

const MAX_SCAN_DEPTH: usize = 6;
const MAX_SCAN_FILES: usize = 20_000;

fn walk_gguf(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            // Model folders are nested; skip hidden bookkeeping directories.
            if depth == 0 || !entry.file_name().to_string_lossy().starts_with('.') {
                walk_gguf(&path, depth + 1, out, seen);
            }
        } else if file_type.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".gguf") && !name.starts_with("mmproj") {
                let canonical = fs::canonicalize(&path).unwrap_or(path);
                if seen.insert(canonical.clone()) {
                    out.push(canonical);
                }
            }
        }
    }
}

/// Build picker entries for GGUF files found on disk. Kept separate from the
/// scan so tests can pass a deterministic list.
pub fn local_views_from(paths: &[PathBuf], llama_available: bool) -> Vec<ModelView> {
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for path in paths {
        if let Some(stem) = path.file_stem() {
            *stem_counts
                .entry(stem.to_string_lossy().to_string())
                .or_default() += 1;
        }
    }

    let mut views = Vec::new();
    for path in paths {
        let Some(stem) = path.file_stem() else {
            continue;
        };
        let stem = stem.to_string_lossy().to_string();
        let parent = path
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = if stem_counts.get(&stem).copied().unwrap_or(0) > 1 && !parent.is_empty() {
            format!("{parent}/{stem}")
        } else {
            stem
        };
        let path_text = path.display().to_string();
        let size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        let (architecture, runnable, reason) = match crate::gguf::read_architecture(path) {
            Ok(arch) if matches!(arch.as_deref(), Some("clip") | Some("t5encoder")) => continue,
            Ok(arch) => {
                let (runnable, reason) = runnability(
                    "gguf",
                    arch.as_deref(),
                    Some(&path_text),
                    llama_available,
                    false,
                );
                (arch, runnable, reason)
            }
            Err(err) => (
                None,
                false,
                format!("Could not read the GGUF header: {err}"),
            ),
        };
        views.push(ModelView {
            name,
            path: path_text.clone(),
            format: "gguf".to_string(),
            architecture,
            size,
            size_human: downloads::human_size(size),
            weights_path: Some(path_text),
            runnable,
            reason,
            loaded: false,
        });
    }
    views
}

fn drop_duplicate_weights(views: &mut Vec<ModelView>) {
    let mut seen = HashSet::new();
    views.retain(|view| match view.weights_path.as_ref() {
        Some(path) => seen.insert(path.clone()),
        None => true,
    });
}

/// Every discovered model, GGUF first (those are runnable today).
pub fn model_views() -> Vec<ModelView> {
    let inventory = read_inventory();
    let loaded = loaded_model();
    let (llama_available, mlx_available) = engine_availability();
    let mut views: Vec<ModelView> = inventory
        .get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .map(|model| view_from(model, llama_available, mlx_available))
                .collect()
        })
        .unwrap_or_default();
    views.extend(downloaded_views(llama_available));
    views.extend(local_model_views(llama_available));
    drop_duplicate_weights(&mut views);

    for view in &mut views {
        view.loaded = loaded.as_ref().is_some_and(|current| {
            current.model_path == view.weights_path.clone().unwrap_or_default()
        });
    }

    views.sort_by_key(|view| {
        let format_rank = if view.format == "gguf" { 0 } else { 1 };
        (format_rank, view.name.clone())
    });
    views
}

fn engine_availability() -> (bool, bool) {
    let settings = AppSettings::load();
    let llama_available = settings
        .llama_server_path
        .as_deref()
        .is_some_and(|path| std::path::Path::new(path).is_file());
    (llama_available, settings.mlx_python().is_some())
}

fn view_from(model: &Value, llama_available: bool, mlx_available: bool) -> ModelView {
    let format = model
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let metadata = model.get("metadata");
    let arch = metadata
        .and_then(|meta| meta.get("architecture"))
        .or_else(|| {
            metadata
                .and_then(|meta| meta.get("config"))
                .and_then(|config| config.get("model_type"))
        })
        .and_then(Value::as_str)
        .map(str::to_string);
    let path = model
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let weights = match format.as_str() {
        "gguf" => weights_file(model),
        // MLX servers receive the directory containing config/tokenizer/weights.
        "mlx" if !path.is_empty() => Some(path.clone()),
        _ => None,
    };
    let (mut runnable, mut reason) = runnability(
        &format,
        arch.as_deref(),
        weights.as_deref(),
        llama_available,
        mlx_available,
    );
    // Inventory can outlive a deleted or moved model. Do not offer a load that
    // is guaranteed to fail just because the architecture is supported.
    if runnable {
        let present = match format.as_str() {
            "gguf" => weights
                .as_deref()
                .is_some_and(|path| std::path::Path::new(path).is_file()),
            "mlx" => weights
                .as_deref()
                .is_some_and(|path| std::path::Path::new(path).is_dir()),
            _ => false,
        };
        if !present {
            runnable = false;
            reason = "The model file is missing from disk. Rescan your model folders.".to_string();
        }
    }

    ModelView {
        name: model
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unnamed")
            .to_string(),
        path,
        size: model.get("size").and_then(Value::as_u64).unwrap_or(0),
        size_human: model
            .get("size_human")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        format,
        architecture: arch,
        weights_path: weights,
        runnable,
        reason,
        loaded: false,
    }
}

/// The live backend, if the manager tracks one and its process is alive.
pub fn loaded_model() -> Option<LoadedModel> {
    let backend = manager::list().into_iter().last()?;
    let alive = backend::current_engine().is_some_and(|adapter| adapter.is_alive());
    if !alive {
        return None;
    }
    let (llama_available, mlx_available) = engine_availability();
    let name = model_views_without_loaded(llama_available, mlx_available)
        .into_iter()
        .find(|view| view.weights_path.as_deref() == Some(backend.model_path.as_str()))
        .map(|view| view.name)
        .unwrap_or_else(|| {
            PathBuf::from(&backend.model_path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| backend.model_path.clone())
        });
    Some(LoadedModel {
        name,
        engine: backend.name,
        model_path: backend.model_path,
        port: backend.port,
        started_at: chrono::DateTime::<chrono::Utc>::from(backend.started_at).to_rfc3339(),
    })
}

/// Inventory views without consulting process state (avoids recursion from
/// `loaded_model`, which only needs the weights-path index).
fn model_views_without_loaded(llama_available: bool, mlx_available: bool) -> Vec<ModelView> {
    let inventory = read_inventory();
    let mut views: Vec<ModelView> = inventory
        .get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .map(|model| view_from(model, llama_available, mlx_available))
                .collect()
        })
        .unwrap_or_default();
    views.extend(downloaded_views(llama_available));
    views.extend(local_model_views(llama_available));
    drop_duplicate_weights(&mut views);
    views
}

pub fn find_model(name: &str) -> Option<ModelView> {
    model_views().into_iter().find(|view| view.name == name)
}

pub fn find_by_weights_path(path: &str) -> Option<ModelView> {
    model_views()
        .into_iter()
        .find(|view| view.weights_path.as_deref() == Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_gguf(name: &str, arch: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "simplestudio-models-{}-{name}.gguf",
            std::process::id()
        ));
        let mut bytes = Vec::new();
        bytes.extend(b"GGUF");
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        let key = b"general.architecture";
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key);
        bytes.extend(8u32.to_le_bytes());
        bytes.extend((arch.len() as u64).to_le_bytes());
        bytes.extend(arch.as_bytes());
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn downloaded(path: &std::path::Path, name: &str) -> downloads::DownloadedModel {
        downloads::DownloadedModel {
            name: name.to_string(),
            repo: "owner/model-GGUF".to_string(),
            file: "model.gguf".to_string(),
            path: path.display().to_string(),
            size: 1,
        }
    }

    #[test]
    fn downloaded_unsupported_architecture_is_not_runnable() {
        let path = test_gguf("bad", "inkling2_loop");
        let views = downloaded_views_from(&[downloaded(&path, "Bad")], true);
        let view = &views[0];
        assert!(!view.runnable);
        assert!(view.reason.contains("inkling2_loop"), "{}", view.reason);
        assert!(view.reason.contains(LLAMA_BUILD), "{}", view.reason);
        assert_eq!(view.architecture.as_deref(), Some("inkling2_loop"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn local_scan_finds_supported_gguf_and_names_it() {
        let path = test_gguf("local-good", "llama");
        let views = local_views_from(std::slice::from_ref(&path), true);
        assert_eq!(views.len(), 1);
        let view = &views[0];
        assert!(view.name.ends_with("local-good"), "{}", view.name);
        assert!(view.runnable, "{}", view.reason);
        assert_eq!(view.weights_path.as_deref(), Some(path.to_str().unwrap()));
        assert_eq!(view.architecture.as_deref(), Some("llama"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn local_scan_blocks_unsupported_architecture_with_searchable_reason() {
        let path = test_gguf("local-bad", "inkling2_loop");
        let views = local_views_from(&[path.clone()], true);
        let view = &views[0];
        assert!(!view.runnable);
        assert!(view.reason.contains("inkling2_loop"), "{}", view.reason);
        assert!(view.reason.contains(LLAMA_BUILD), "{}", view.reason);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn local_scan_skips_vision_projectors() {
        let path = test_gguf("local-clip", "clip");
        let views = local_views_from(&[path.clone()], true);
        assert!(views.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn downloaded_supported_architecture_is_runnable_when_llama_exists() {
        let path = test_gguf("good", "llama");
        let views = downloaded_views_from(&[downloaded(&path, "Good")], true);
        let view = &views[0];
        assert!(view.runnable, "{}", view.reason);
        assert_eq!(view.architecture.as_deref(), Some("llama"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn downloaded_missing_file_is_not_runnable() {
        let missing = std::env::temp_dir().join("simplestudio-models-missing.gguf");
        let _ = std::fs::remove_file(&missing);
        let views = downloaded_views_from(&[downloaded(&missing, "Missing")], true);
        assert!(!views[0].runnable);
        assert!(views[0].reason.contains("missing"), "{}", views[0].reason);
    }

    #[test]
    fn downloaded_mmproj_or_clip_files_are_not_runnable() {
        let path = test_gguf("clip", "clip");
        let mut projector = downloaded(&path, "Projector");
        projector.file = "mmproj-model.gguf".to_string();
        let views = downloaded_views_from(&[projector], true);
        assert!(!views[0].runnable);
        assert!(
            views[0].reason.to_lowercase().contains("projector"),
            "{}",
            views[0].reason
        );
        let _ = std::fs::remove_file(path);

        let path = test_gguf("mmproj-name", "llama");
        let mut named_mmproj = downloaded(&path, "Named mmproj");
        named_mmproj.file = "mmproj-llama.gguf".to_string();
        let views = downloaded_views_from(&[named_mmproj], true);
        assert!(!views[0].runnable);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn runnability_uses_the_pinned_architecture_list() {
        assert!(runnability("gguf", Some("lfm3"), Some("/models/x.gguf"), true, false).0);
        assert!(runnability("gguf", Some("qwen3"), Some("/models/x.gguf"), true, false).0);

        let (ok, reason) = runnability(
            "gguf",
            Some("inkling2_loop"),
            Some("/models/x.gguf"),
            true,
            false,
        );
        assert!(!ok);
        assert!(reason.contains("inkling2_loop"), "{reason}");

        assert!(
            !runnability("gguf", Some("lfm3"), None, true, false).0,
            "no weights means no load"
        );
        assert!(!runnability("gguf", None, Some("/models/x.gguf"), true, false).0);
        assert!(!runnability("safetensors", None, Some("/models/x"), true, true).0);
    }

    #[test]
    fn gguf_runnability_requires_a_configured_llama_server() {
        let (ok, reason) = runnability("gguf", Some("lfm3"), Some("/models/x.gguf"), false, true);
        assert!(!ok, "a GGUF cannot load without a llama-server binary");
        assert!(reason.contains("llama-server"), "{reason}");

        assert!(
            runnability("gguf", Some("lfm3"), Some("/models/x.gguf"), true, false).0,
            "GGUF only needs the llama engine, not the MLX environment"
        );
    }

    #[test]
    fn mlx_runnability_requires_a_python_environment_and_known_architecture() {
        assert!(
            runnability(
                "mlx",
                Some("gemma4_unified"),
                Some("/models/mlx-dir"),
                true,
                true
            )
            .0,
            "a discovered MLX model runs when the Python environment exists"
        );

        let (ok, reason) = runnability(
            "mlx",
            Some("gemma4_unified"),
            Some("/models/mlx-dir"),
            true,
            false,
        );
        assert!(!ok);
        assert!(reason.contains("mlx_python_path"), "{reason}");

        let (ok, reason) = runnability(
            "mlx",
            Some("inkling2_loop"),
            Some("/models/mlx-dir"),
            true,
            true,
        );
        assert!(!ok);
        assert!(reason.contains("inkling2_loop"), "{reason}");

        assert!(
            !runnability("mlx", None, None, true, true).0,
            "a model needs a directory"
        );
    }

    #[test]
    fn gguf_views_point_at_a_real_weights_file() {
        for view in model_views() {
            if view.format != "gguf" {
                continue;
            }
            let weights = view.weights_path.as_deref().expect("gguf needs weights");
            assert!(weights.ends_with(".gguf"), "{weights}");
            assert!(
                !weights.to_ascii_lowercase().contains("mmproj"),
                "vision projector must never be the chat weights: {weights}"
            );
        }
    }
}
