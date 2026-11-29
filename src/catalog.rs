//! Curated, machine-aware model catalog for the downloader.
//!
//! The catalog is a short list of known-good GGUF families rather than an open
//! search box: each entry is fetched from Hugging Face, the best quantisation
//! for a Mac is chosen, and the result is ranked by how comfortably it fits in
//! this machine's unified memory.

use crate::downloads;
use serde::Deserialize;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Great,
    Good,
    Tight,
    TooBig,
}

impl Fit {
    pub fn label(self) -> &'static str {
        match self {
            Fit::Great => "Great fit",
            Fit::Good => "Runs well",
            Fit::Tight => "Tight fit",
            Fit::TooBig => "Too big",
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Fit::Great => "great",
            Fit::Good => "good",
            Fit::Tight => "tight",
            Fit::TooBig => "too-big",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CatalogModel {
    pub name: String,
    pub repo: String,
    pub blurb: String,
    pub params: String,
    /// Recommended file and its size in bytes.
    pub file: String,
    pub size: u64,
    pub fit: Fit,
    /// Every GGUF file in the repo, smallest first.
    pub alternatives: Vec<(String, u64)>,
}

struct Entry {
    name: &'static str,
    repo: &'static str,
    params: &'static str,
    blurb: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        name: "Gemma 3 12B",
        repo: "bartowski/google_gemma-3-12b-it-GGUF",
        params: "12B",
        blurb:
            "Google's strongest small all-rounder. Best writing quality here if your Mac has room.",
    },
    Entry {
        name: "Llama 3.1 8B Instruct",
        repo: "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF",
        params: "8B",
        blurb: "Meta's dependable general model. Good balance of quality, speed, and memory.",
    },
    Entry {
        name: "Qwen2.5 7B Instruct",
        repo: "bartowski/Qwen2.5-7B-Instruct-GGUF",
        params: "7B",
        blurb: "Strong at chat, summaries, and everyday writing. A safe default for 16 GB Macs.",
    },
    Entry {
        name: "Qwen2.5 Coder 7B",
        repo: "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
        params: "7B",
        blurb: "The coding-focused Qwen. Best pick for explaining and writing code locally.",
    },
    Entry {
        name: "Mistral 7B Instruct v0.3",
        repo: "bartowski/Mistral-7B-Instruct-v0.3-GGUF",
        params: "7B",
        blurb: "Fast and direct. Good for drafting and short back-and-forth work.",
    },
    Entry {
        name: "Gemma 3 4B",
        repo: "bartowski/google_gemma-3-4b-it-GGUF",
        params: "4B",
        blurb: "Modern small model with strong writing. Snappy on 8 GB and 16 GB Macs.",
    },
    Entry {
        name: "Phi-4 mini",
        repo: "bartowski/microsoft_Phi-4-mini-instruct-GGUF",
        params: "3.8B",
        blurb: "Small but sharp at reasoning and short technical questions.",
    },
    Entry {
        name: "Qwen2.5 3B Instruct",
        repo: "bartowski/Qwen2.5-3B-Instruct-GGUF",
        params: "3B",
        blurb: "Quick everyday assistant that leaves most of your memory free.",
    },
    Entry {
        name: "Llama 3.2 3B Instruct",
        repo: "bartowski/Llama-3.2-3B-Instruct-GGUF",
        params: "3B",
        blurb: "Light and friendly. A good first model if you are just trying local AI.",
    },
    Entry {
        name: "Qwen2.5 1.5B Instruct",
        repo: "bartowski/Qwen2.5-1.5B-Instruct-GGUF",
        params: "1.5B",
        blurb: "The smallest genuinely useful chat model. Instant replies on any Mac.",
    },
    Entry {
        name: "Llama 3.2 1B Instruct",
        repo: "bartowski/Llama-3.2-1B-Instruct-GGUF",
        params: "1B",
        blurb: "Tiny and instant. Fine for quick edits, not for hard questions.",
    },
];

/// Total unified memory in bytes, as reported by macOS.
pub fn memory_bytes() -> Option<u64> {
    let output = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

pub fn memory_label(bytes: Option<u64>) -> String {
    match bytes {
        Some(bytes) if bytes > 0 => {
            let gib = (bytes as f64 / 1024.0 / 1024.0 / 1024.0).round() as u64;
            format!("{gib} GB unified memory")
        }
        _ => "Memory size unavailable".to_string(),
    }
}

/// Rough memory needed to run a model at a 2K context, including overhead.
fn memory_needed(size: u64) -> u64 {
    size.saturating_add(1536 * 1024 * 1024)
}

pub fn fit_for(size: u64, memory: Option<u64>) -> Fit {
    let Some(memory) = memory.filter(|value| *value > 0) else {
        return Fit::Good;
    };
    let needed = memory_needed(size) as f64;
    let total = memory as f64;
    if needed <= total * 0.55 {
        Fit::Great
    } else if needed <= total * 0.75 {
        Fit::Good
    } else if needed <= total * 0.90 {
        Fit::Tight
    } else {
        Fit::TooBig
    }
}

/// Prefer the usual quality/size sweet spot, then fall back sensibly.
fn pick_file(files: &[(String, u64)]) -> Option<(String, u64)> {
    const PREFERENCE: &[&str] = &[
        "Q4_K_M", "Q4_K_S", "IQ4_XS", "Q4_0", "Q5_K_M", "Q5_K_S", "Q3_K_M", "Q3_K_L", "Q2_K",
    ];
    let usable: Vec<&(String, u64)> = files
        .iter()
        .filter(|(name, size)| *size > 0 && !name.to_lowercase().contains("mmproj"))
        .collect();
    for wanted in PREFERENCE {
        if let Some(found) = usable
            .iter()
            .find(|(name, _)| name.to_uppercase().contains(wanted))
        {
            return Some((found.0.clone(), found.1));
        }
    }
    usable
        .iter()
        .find(|(name, _)| {
            name.to_uppercase().contains("F16") || name.to_uppercase().contains("BF16")
        })
        .or_else(|| usable.first())
        .map(|(name, size)| (name.clone(), *size))
}

#[derive(Deserialize)]
struct RepoResponse {
    #[serde(default)]
    siblings: Vec<Sibling>,
}

#[derive(Deserialize)]
struct Sibling {
    rfilename: String,
    #[serde(default)]
    size: u64,
}

async fn fetch_entry(entry: &Entry) -> Option<Vec<(String, u64)>> {
    let url = format!(
        "https://huggingface.co/api/models/{}?blobs=true",
        entry.repo
    );
    let response = reqwest::Client::new().get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let repo: RepoResponse = response.json().await.ok()?;
    let mut files: Vec<(String, u64)> = repo
        .siblings
        .into_iter()
        .filter(|file| {
            file.rfilename.ends_with(".gguf")
                && file.size > 0
                && !file.rfilename.to_lowercase().contains("mmproj")
        })
        .map(|file| (file.rfilename, file.size))
        .collect();
    files.sort_by_key(|(_, size)| *size);
    if files.is_empty() {
        None
    } else {
        Some(files)
    }
}

/// Fetch the curated list, ranked for this Mac. Unreachable repositories are
/// skipped rather than failing the whole page.
pub async fn models() -> (Option<u64>, Vec<CatalogModel>) {
    let memory = memory_bytes();
    let fetches = ENTRIES.iter().map(fetch_entry);
    let results = futures_util::future::join_all(fetches).await;

    let mut models: Vec<CatalogModel> = ENTRIES
        .iter()
        .zip(results)
        .filter_map(|(entry, files)| {
            let files = files?;
            let (file, size) = pick_file(&files)?;
            Some(CatalogModel {
                name: entry.name.to_string(),
                repo: entry.repo.to_string(),
                blurb: entry.blurb.to_string(),
                params: entry.params.to_string(),
                file,
                size,
                fit: fit_for(size, memory),
                alternatives: files,
            })
        })
        .collect();

    models.sort_by(|a, b| {
        a.fit
            .cmp(&b.fit)
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.name.cmp(&b.name))
    });
    (memory, models)
}

/// Human-readable size that matches the downloader's formatting.
pub fn size_label(bytes: u64) -> String {
    downloads::human_size(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gib(value: u64) -> u64 {
        value * 1024 * 1024 * 1024
    }

    #[test]
    fn a_four_gib_model_fits_comfortably_in_sixteen_gib() {
        assert_eq!(fit_for(gib(4), Some(gib(16))), Fit::Great);
    }

    #[test]
    fn an_eight_gib_model_is_good_but_not_great_in_sixteen_gib() {
        assert_eq!(fit_for(gib(8), Some(gib(16))), Fit::Good);
    }

    #[test]
    fn a_huge_model_is_marked_too_big() {
        assert_eq!(fit_for(gib(20), Some(gib(16))), Fit::TooBig);
    }

    #[test]
    fn unknown_memory_is_not_guessed_as_too_big() {
        assert_eq!(fit_for(gib(20), None), Fit::Good);
    }

    #[test]
    fn the_recommended_file_prefers_q4_k_m() {
        let files = vec![
            ("model-Q2_K.gguf".to_string(), 10),
            ("model-Q8_0.gguf".to_string(), 40),
            ("model-Q4_K_M.gguf".to_string(), 20),
        ];
        assert_eq!(pick_file(&files).unwrap().0, "model-Q4_K_M.gguf");
    }

    #[test]
    fn mmproj_files_are_never_recommended() {
        let files = vec![
            ("mmproj-model-Q4_K_M.gguf".to_string(), 1),
            ("model-Q4_0.gguf".to_string(), 20),
        ];
        assert_eq!(pick_file(&files).unwrap().0, "model-Q4_0.gguf");
    }

    #[test]
    fn memory_label_is_rounded_to_gib() {
        assert_eq!(memory_label(Some(gib(16))), "16 GB unified memory");
        assert_eq!(memory_label(None), "Memory size unavailable");
    }
}
