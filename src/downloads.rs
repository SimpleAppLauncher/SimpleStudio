//! Hugging Face GGUF downloader.
//!
//! Downloads land in `~/Library/Application Support/SimpleStudio/models/` and
//! are recorded in a small JSON index so the model picker can see them without
//! rescanning the whole filesystem on every request.

use anyhow::{anyhow, Context, Result};
use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::io::AsyncWriteExt;

use crate::settings::AppSettings;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedModel {
    pub name: String,
    pub repo: String,
    pub file: String,
    pub path: String,
    pub size: u64,
}

fn index_path() -> Result<PathBuf> {
    Ok(AppSettings::data_dir()?.join("downloaded-models.json"))
}

pub fn models_dir() -> Result<PathBuf> {
    Ok(AppSettings::data_dir()?.join("models"))
}

pub fn list() -> Vec<DownloadedModel> {
    let Ok(path) = index_path() else {
        return Vec::new();
    };
    let Ok(contents) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&contents).unwrap_or_default()
}

fn save(models: &[DownloadedModel]) -> Result<()> {
    let path = index_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let contents = serde_json::to_string_pretty(models)?;
    fs::write(path, contents)?;
    Ok(())
}

fn record(model: DownloadedModel) -> Result<()> {
    let mut models = list();
    models.retain(|existing| existing.path != model.path);
    models.push(model);
    save(&models)
}

/// Turn a repository id into a safe local folder name.
fn safe_folder(value: &str) -> String {
    value
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => ch,
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn push_path_segments(url: &mut Url, value: &str) -> Result<()> {
    let mut segments = url
        .path_segments_mut()
        .map_err(|_| anyhow!("Hugging Face URL cannot hold path segments"))?;
    for part in value.split('/').filter(|part| !part.is_empty()) {
        if part == "." || part == ".." {
            return Err(anyhow!("invalid Hugging Face path segment"));
        }
        segments.push(part);
    }
    Ok(())
}

fn hugging_face_api_url(repo: &str) -> Result<Url> {
    let mut url = Url::parse("https://huggingface.co/api/models")
        .context("invalid Hugging Face API base URL")?;
    push_path_segments(&mut url, repo)?;
    url.query_pairs_mut().append_pair("blobs", "true");
    Ok(url)
}

fn hugging_face_download_url(repo: &str, file: &str) -> Result<Url> {
    let mut url =
        Url::parse("https://huggingface.co/").context("invalid Hugging Face download base URL")?;
    push_path_segments(&mut url, repo)?;
    push_path_segments(&mut url, "resolve/main")?;
    push_path_segments(&mut url, file)?;
    Ok(url)
}

/// Fetch the GGUF files in a Hugging Face repository.
pub async fn repo_files(repo: &str) -> Result<Vec<String>> {
    Ok(repo_files_with_sizes(repo)
        .await?
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

/// Fetch the GGUF files in a repository together with their sizes in bytes.
pub async fn repo_files_with_sizes(repo: &str) -> Result<Vec<(String, u64)>> {
    let repo = repo.trim().trim_matches('/');
    if repo.is_empty() || !repo.contains('/') {
        return Err(anyhow!("Use a repository id like owner/model-GGUF"));
    }
    let url = hugging_face_api_url(repo)?;
    let response = reqwest::Client::new()
        .get(url)
        .send()
        .await
        .context("could not reach Hugging Face")?;
    if !response.status().is_success() {
        return Err(anyhow!(
            "Hugging Face returned {} for {repo}",
            response.status()
        ));
    }
    let value: serde_json::Value = response
        .json()
        .await
        .context("invalid Hugging Face response")?;
    let mut files: Vec<(String, u64)> = value["siblings"]
        .as_array()
        .map(|siblings| {
            siblings
                .iter()
                .filter_map(|entry| {
                    let name = entry["rfilename"].as_str()?;
                    if !name.ends_with(".gguf") {
                        return None;
                    }
                    Some((name.to_string(), entry["size"].as_u64().unwrap_or(0)))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return Err(anyhow!("That repository has no GGUF files"));
    }
    Ok(files)
}

/// Search Hugging Face for GGUF repositories.
pub async fn search(query: &str) -> Result<Vec<String>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let response = reqwest::Client::new()
        .get("https://huggingface.co/api/models")
        .query(&[
            ("search", query),
            ("filter", "gguf"),
            ("limit", "12"),
            ("sort", "downloads"),
            ("direction", "-1"),
        ])
        .send()
        .await
        .context("could not reach Hugging Face")?;
    if !response.status().is_success() {
        return Err(anyhow!("Hugging Face search failed: {}", response.status()));
    }
    let value: serde_json::Value = response.json().await.context("invalid search response")?;
    Ok(value
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|model| model["id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

/// Download one GGUF file and add it to the local model index.
pub async fn download(repo: &str, file: &str) -> Result<DownloadedModel> {
    let repo = repo.trim().trim_matches('/');
    let file = file.trim().trim_start_matches('/');
    if repo.is_empty() || !repo.contains('/') || !file.ends_with(".gguf") {
        return Err(anyhow!("invalid repository or GGUF file"));
    }

    let folder = models_dir()?.join(safe_folder(repo));
    fs::create_dir_all(&folder)?;
    let file_name = Path::new(file)
        .file_name()
        .ok_or_else(|| anyhow!("invalid file name"))?
        .to_string_lossy()
        .to_string();
    let destination = folder.join(&file_name);
    let temp = destination.with_extension("gguf.part");

    let url = hugging_face_download_url(repo, file)?;
    let response = reqwest::Client::new()
        .get(url)
        .send()
        .await
        .context("could not start the download")?;
    if !response.status().is_success() {
        return Err(anyhow!(
            "Hugging Face returned {} for {file}",
            response.status()
        ));
    }

    let mut stream = response.bytes_stream();
    let mut handle = tokio::fs::File::create(&temp).await?;
    let mut size = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("download interrupted")?;
        handle.write_all(&chunk).await?;
        size += chunk.len() as u64;
    }
    handle.flush().await?;
    drop(handle);
    tokio::fs::rename(&temp, &destination).await?;

    let model = DownloadedModel {
        name: format!("{repo} / {file_name}"),
        repo: repo.to_string(),
        file: file.to_string(),
        path: destination.display().to_string(),
        size,
    };
    record(model.clone())?;
    Ok(model)
}

pub fn human_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1024.0 || unit == "TB" {
            return if unit == "B" {
                format!("{} B", value as u64)
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    format!("{value:.1} TB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_names_become_safe_folders() {
        assert_eq!(
            safe_folder("bartowski/Llama-3.2-3B-GGUF"),
            "bartowski-Llama-3.2-3B-GGUF"
        );
        assert_eq!(safe_folder("a:b/c?"), "a-b-c");
    }

    #[test]
    fn sizes_are_human_readable() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn repository_api_urls_encode_special_characters() {
        let url = hugging_face_api_url("owner/model & <unsafe>").expect("api url");
        assert_eq!(
            url.as_str(),
            "https://huggingface.co/api/models/owner/model%20&%20%3Cunsafe%3E?blobs=true"
        );
    }

    #[test]
    fn download_urls_encode_every_path_segment() {
        let url = hugging_face_download_url("owner/model", "dir/model & <unsafe>.gguf")
            .expect("download url");
        assert_eq!(
            url.as_str(),
            "https://huggingface.co/owner/model/resolve/main/dir/model%20&%20%3Cunsafe%3E.gguf"
        );
    }
}
