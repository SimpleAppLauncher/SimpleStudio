//! Server-rendered, no-JavaScript UI.
//!
//! Tauri hosts the window; every interaction is an HTML form submitted to this
//! axum server. The browser navigates and the next page is rendered in Rust.

use axum::{
    body::to_bytes,
    extract::{Form, Path, Query},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

use crate::{
    api::server::bound_port, backend, catalog, chats, downloads, models, settings::AppSettings,
};

const CSS: &str = include_str!("ui.css");

#[derive(Clone, Debug)]
pub struct PageNotice {
    pub kind: NoticeKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Error,
    Success,
}

fn notice_store() -> &'static Mutex<Option<PageNotice>> {
    static NOTICE: OnceLock<Mutex<Option<PageNotice>>> = OnceLock::new();
    NOTICE.get_or_init(|| Mutex::new(None))
}

pub fn set_notice(kind: NoticeKind, message: impl Into<String>) {
    let mut slot = notice_store().lock().unwrap_or_else(|err| err.into_inner());
    *slot = Some(PageNotice {
        kind,
        message: message.into(),
    });
}

pub fn take_notice() -> Option<PageNotice> {
    notice_store()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .take()
}

pub fn router() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/ui/app.css", get(css))
        .route("/ui/onboarding", post(onboarding))
        .route("/ui/new-chat", get(draft_page))
        .route("/ui/chat", post(create_chat))
        .route("/ui/chat/{id}", get(chat_route).post(send_chat))
        .route("/ui/chat/{id}/rename", post(rename_chat))
        .route(
            "/ui/chat/{id}/delete",
            get(delete_confirm).post(delete_chat),
        )
        .route("/ui/chat/{id}/export", post(export_chat))
        .route("/ui/model/load", post(load_model))
        .route("/ui/model/unload", post(unload_model))
        .route("/ui/download", get(download_page))
        .route("/ui/download/search", post(download_search))
        .route("/ui/download/start", post(download_start))
        .route("/ui/settings", get(settings_page).post(save_settings))
        .route("/ui/logs", get(logs_page))
        .route("/ui/docs", get(server_docs_page))
}

pub async fn index() -> Response {
    let settings = AppSettings::load();
    if !settings.onboarded {
        return Html(onboarding_page()).into_response();
    }
    match chats::list() {
        Ok(summaries) => match summaries.first() {
            Some(chat) => Redirect::to(&format!("/ui/chat/{}", chat.id)).into_response(),
            None => Redirect::to("/ui/new-chat").into_response(),
        },
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not load chats: {err}"));
            Redirect::to("/ui/new-chat").into_response()
        }
    }
}

async fn css() -> Response {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], CSS).into_response()
}

#[derive(Debug, Deserialize)]
struct OnboardingForm {
    kind: Option<String>,
    #[serde(default)]
    start_model: Option<String>,
}

async fn onboarding(Form(form): Form<OnboardingForm>) -> Response {
    let mut settings = AppSettings::load();
    settings.user_kind = match form.kind.as_deref() {
        Some("developer") => "developer",
        Some("nontechnical") => "nontechnical",
        _ => "unset",
    }
    .to_string();
    settings.onboarded = true;
    let _ = settings.save();

    if let Some(name) = form
        .start_model
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        match start_model_by_name(name).await {
            Ok(()) => set_notice(
                NoticeKind::Success,
                format!("Loaded {name}. Ask it anything."),
            ),
            Err(err) => set_notice(NoticeKind::Error, err),
        }
        return Redirect::to("/ui/new-chat").into_response();
    }
    Redirect::to("/").into_response()
}

pub async fn draft_page() -> Html<String> {
    let settings = AppSettings::load();
    Html(chat_page(&settings, None, take_notice()))
}

fn chat_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub async fn chat_route(Path(id): Path<String>) -> Response {
    let settings = AppSettings::load();
    match chats::load(&id) {
        Ok(chat) => Html(chat_page(&settings, Some(&chat), take_notice())).into_response(),
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not open chat: {err}"));
            Redirect::to("/ui/new-chat").into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct RenameForm {
    title: String,
}

#[derive(Debug, Deserialize)]
pub struct ExportForm {
    format: String,
}

fn target_redirect(return_to: Option<&str>) -> Redirect {
    let target = return_to.unwrap_or("").trim();
    if target == "new" || target.is_empty() {
        if target == "new" {
            return Redirect::to("/ui/new-chat");
        }
        return Redirect::to("/");
    }
    if uuid::Uuid::parse_str(target).is_ok() {
        return Redirect::to(&format!("/ui/chat/{target}"));
    }
    Redirect::to("/")
}

pub async fn rename_chat(Path(id): Path<String>, Form(form): Form<RenameForm>) -> Response {
    let _guard = chat_lock().lock().await;
    let _settings = AppSettings::load();
    match chats::rename(&id, &form.title) {
        Ok(_) => {
            set_notice(NoticeKind::Success, "Chat renamed.");
            Redirect::to(&format!("/ui/chat/{id}")).into_response()
        }
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not rename chat: {err}"));
            Redirect::to(&format!("/ui/chat/{id}")).into_response()
        }
    }
}

pub async fn delete_confirm(Path(id): Path<String>) -> Response {
    let settings = AppSettings::load();
    match chats::load(&id) {
        Ok(chat) => Html(delete_confirm_page(&settings, &chat)).into_response(),
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not open chat: {err}"));
            Redirect::to("/").into_response()
        }
    }
}

pub async fn delete_chat(Path(id): Path<String>) -> Response {
    let _guard = chat_lock().lock().await;
    match chats::delete(&id) {
        Ok(()) => {
            set_notice(NoticeKind::Success, "Chat deleted.");
            Redirect::to("/").into_response()
        }
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not delete chat: {err}"));
            Redirect::to(&format!("/ui/chat/{id}")).into_response()
        }
    }
}

pub async fn export_chat(Path(id): Path<String>, Form(form): Form<ExportForm>) -> Response {
    let format = match form.format.trim().to_ascii_lowercase().as_str() {
        "json" => chats::ExportFormat::Json,
        "md" | "markdown" => chats::ExportFormat::Markdown,
        _ => {
            set_notice(NoticeKind::Error, "Unknown export format.");
            return Redirect::to(&format!("/ui/chat/{id}")).into_response();
        }
    };
    let export_dir = match chats::export_dir() {
        Ok(dir) => dir,
        Err(err) => {
            set_notice(
                NoticeKind::Error,
                format!("Could not find Downloads: {err}"),
            );
            return Redirect::to(&format!("/ui/chat/{id}")).into_response();
        }
    };
    match chats::load(&id) {
        Ok(chat) => match chats::export_to(&export_dir, &chat, format) {
            Ok(path) => {
                set_notice(
                    NoticeKind::Success,
                    format!("Exported to {}.", path.display()),
                );
                Redirect::to(&format!("/ui/chat/{id}")).into_response()
            }
            Err(err) => {
                set_notice(NoticeKind::Error, format!("Could not export chat: {err}"));
                Redirect::to(&format!("/ui/chat/{id}")).into_response()
            }
        },
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not open chat: {err}"));
            Redirect::to("/").into_response()
        }
    }
}

fn delete_confirm_page(settings: &AppSettings, chat: &chats::Chat) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Delete chat</title><link rel="stylesheet" href="/ui/app.css"></head>
<body class="page-body{theme_class}">
<main class="page" aria-labelledby="delete-title">
  <a class="back-link" href="/ui/chat/{id}"><span aria-hidden="true">←</span> Back to chat</a>
  <h1 id="delete-title">Delete chat?</h1>
  <p class="lede">This permanently removes "{title}" from this Mac.</p>
  <form method="post" action="/ui/chat/{id}/delete" class="form-actions">
    <button class="button primary" type="submit">Delete chat</button>
    <a class="button ghost" href="/ui/chat/{id}">Cancel</a>
  </form>
</main>
</body>
</html>"#,
        theme_class = theme_class(settings),
        id = escape_html(&chat.id),
        title = escape_html(&chat.title),
    )
}

#[derive(Debug, Deserialize)]
struct DownloadQuery {
    repo: Option<String>,
    q: Option<String>,
    done: Option<String>,
    #[serde(default)]
    done_repo: Option<String>,
    #[serde(default)]
    done_file: Option<String>,
    error: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

async fn download_page(Query(query): Query<DownloadQuery>) -> Html<String> {
    let mut files = Vec::new();
    let mut results = Vec::new();
    let mut error = query.error;
    if let Some(repo) = query
        .repo
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        match downloads::repo_files_with_sizes(repo).await {
            Ok(found) => files = found,
            Err(err) => error = Some(err.to_string()),
        }
    }
    if let Some(q) = query.q.as_deref().filter(|value| !value.trim().is_empty()) {
        match downloads::search(q).await {
            Ok(found) => results = found,
            Err(err) => error = Some(err.to_string()),
        }
    }
    let (memory, catalog_models) = catalog::models().await;
    let downloaded_models = downloads::list();
    Html(download_html(
        &AppSettings::load(),
        memory,
        &catalog_models,
        query.repo.as_deref().unwrap_or(""),
        query.q.as_deref().unwrap_or(""),
        &files,
        &results,
        query.done.is_some(),
        query.done_repo.as_deref(),
        query.done_file.as_deref(),
        error.as_deref(),
        query.model.as_deref(),
        &downloaded_models,
    ))
}

#[derive(Debug, Deserialize)]
struct DownloadSearchForm {
    q: Option<String>,
    repo: Option<String>,
}

async fn download_search(Form(form): Form<DownloadSearchForm>) -> Redirect {
    if let Some(repo) = form
        .repo
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let repo = normalize_hf_repo_input(repo).unwrap_or_else(|| repo.to_string());
        return Redirect::to(&format!("/ui/download?repo={}", encode_component(&repo)));
    }
    let q = form.q.as_deref().unwrap_or("").trim();
    Redirect::to(&format!("/ui/download?q={}", encode_component(q)))
}

#[derive(Debug, Deserialize)]
struct DownloadStartForm {
    repo: String,
    file: String,
}

async fn download_start(Form(form): Form<DownloadStartForm>) -> Redirect {
    match downloads::download(&form.repo, &form.file).await {
        Ok(model) => Redirect::to(&format!(
            "/ui/download?done=1&done_repo={}&done_file={}",
            encode_component(&model.repo),
            encode_component(&model.file)
        )),
        Err(err) => Redirect::to(&format!(
            "/ui/download?error={}",
            encode_component(&err.to_string())
        )),
    }
}

fn normalize_hf_repo_input(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }

    let input = input
        .split(['?', '#'])
        .next()
        .unwrap_or(input)
        .trim_end_matches('/');
    let rest = input
        .strip_prefix("https://huggingface.co/")
        .or_else(|| input.strip_prefix("http://huggingface.co/"))
        .or_else(|| input.strip_prefix("huggingface.co/"))
        .unwrap_or(input);

    // Hugging Face repo ids are exactly owner/model. Anything after that
    // (tree/main, resolve/main, a file name, etc.) is not part of the repo id.
    let mut parts = rest.split('/').filter(|part| !part.is_empty());
    let owner = parts.next()?;
    let model = parts.next()?;

    if owner.is_empty()
        || model.is_empty()
        || owner.contains(char::is_whitespace)
        || model.contains(char::is_whitespace)
    {
        return None;
    }

    // A bare keyword (one segment) is not a repo id; download_search still
    // handles keyword search separately.
    Some(format!("{owner}/{model}"))
}

fn hf_model_url(repo: &str) -> String {
    format!("https://huggingface.co/{repo}")
}

fn encode_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn download_was_recorded(
    done: bool,
    done_repo: Option<&str>,
    done_file: Option<&str>,
    downloaded: &[downloads::DownloadedModel],
) -> bool {
    done && done_repo.zip(done_file).is_some_and(|(repo, file)| {
        downloaded
            .iter()
            .any(|model| model.repo == repo && model.file == file)
    })
}

#[derive(Debug, Deserialize, Default)]
pub struct ChatForm {
    message: String,
    max_tokens: Option<String>,
    temperature: Option<String>,
    stop: Option<String>,
}

pub async fn create_chat(Form(form): Form<ChatForm>) -> Response {
    let _guard = chat_lock().lock().await;
    if form.message.trim().is_empty() {
        set_notice(NoticeKind::Error, "Type a message before sending.");
        return Redirect::to("/ui/new-chat").into_response();
    }
    let mut chat = match chats::create(None) {
        Ok(chat) => chat,
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not create chat: {err}"));
            return Redirect::to("/ui/new-chat").into_response();
        }
    };
    process_message(&mut chat, form).await;
    Redirect::to(&format!("/ui/chat/{}", chat.id)).into_response()
}

pub async fn send_chat(Path(id): Path<String>, Form(form): Form<ChatForm>) -> Response {
    let _guard = chat_lock().lock().await;
    if form.message.trim().is_empty() {
        set_notice(NoticeKind::Error, "Type a message before sending.");
        return Redirect::to(&format!("/ui/chat/{id}")).into_response();
    }
    let mut chat = match chats::load(&id) {
        Ok(chat) => chat,
        Err(err) => {
            set_notice(NoticeKind::Error, format!("Could not open chat: {err}"));
            return Redirect::to("/ui/new-chat").into_response();
        }
    };
    process_message(&mut chat, form).await;
    Redirect::to(&format!("/ui/chat/{id}")).into_response()
}

fn parse_max_tokens(input: Option<&str>) -> Option<u32> {
    input
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|v| (1..=32768).contains(v))
}

fn parse_temperature(input: Option<&str>) -> Option<f32> {
    input
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| (0.0..=2.0).contains(v))
}

fn parse_stop(input: Option<&str>) -> Vec<String> {
    input
        .unwrap_or("")
        .split([',', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().count() <= 64)
        .take(8)
        .collect()
}

async fn process_message(chat: &mut chats::Chat, form: ChatForm) {
    let message = form.message.trim().to_string();
    if let Some(max_tokens) = parse_max_tokens(form.max_tokens.as_deref()) {
        chat.max_tokens = Some(max_tokens);
    }
    if let Some(temperature) = parse_temperature(form.temperature.as_deref()) {
        chat.temperature = Some(temperature);
    }
    let stop = parse_stop(form.stop.as_deref());
    if !stop.is_empty() || form.stop.is_some() {
        chat.stop = stop;
    }

    if message.is_empty() {
        let _ = chats::save(chat);
        return;
    }

    chat.messages.push(chats::ChatMessage {
        role: "user".to_string(),
        content: message.clone(),
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    if chat.title == "New chat" {
        chat.title = chats::derive_title(&message);
    }
    if let Err(err) = chats::save(chat) {
        set_notice(NoticeKind::Error, format!("Could not save chat: {err}"));
        return;
    }

    let Some(model) = models::loaded_model() else {
        set_notice(
            NoticeKind::Error,
            "No model is loaded yet. Choose a model above, press Load, then send your message.",
        );
        return;
    };

    let messages: Vec<Value> = chat
        .messages
        .iter()
        .map(|line| json!({ "role": line.role, "content": line.content }))
        .collect();
    let mut body = json!({
        "model": model.name,
        "messages": messages,
        "stream": false,
    });
    if let Some(max_tokens) = chat.max_tokens {
        body["max_tokens"] = json!(max_tokens);
    }
    if let Some(temperature) = chat.temperature {
        body["temperature"] = json!(temperature);
    }
    if !chat.stop.is_empty() {
        body["stop"] = json!(chat.stop);
    }

    match backend::try_proxy(&body).await {
        Some(response) => match read_chat_response(response).await {
            Ok(reply) => {
                chat.messages.push(chats::ChatMessage {
                    role: "assistant".to_string(),
                    content: reply,
                    created_at: chrono::Utc::now()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                });
                if let Err(err) = chats::save(chat) {
                    set_notice(
                        NoticeKind::Error,
                        format!("Model replied, but chat could not be saved: {err}"),
                    );
                }
            }
            Err(err) => set_notice(NoticeKind::Error, err),
        },
        None => set_notice(
            NoticeKind::Error,
            "The model stopped responding. Load it again and retry.",
        ),
    }
}

async fn read_chat_response(response: Response) -> Result<String, String> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|err| format!("Could not read the model response: {err}"))?;
    let text = String::from_utf8_lossy(&bytes).to_string();

    if !status.is_success() {
        let short: String = text.chars().take(800).collect();
        return Err(format!("The model returned an error ({status}): {short}"));
    }

    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => {
            let content = value["choices"][0]["message"]["content"]
                .as_str()
                .or_else(|| value["choices"][0]["text"].as_str())
                .map(str::trim)
                .filter(|text| !text.is_empty());
            match content {
                Some(text) => Ok(text.to_string()),
                None => {
                    let reasoning = value["choices"][0]["message"]["reasoning_content"]
                        .as_str()
                        .map(str::trim)
                        .filter(|text| !text.is_empty());
                    match reasoning {
                        Some(text) => Err(format!(
                            "The model returned reasoning but no answer. Try again or raise Max tokens. Reasoning: {}",
                            text.chars().take(500).collect::<String>()
                        )),
                        None => Err(
                            "The model returned an empty response. Try again or raise Max tokens."
                                .to_string(),
                        ),
                    }
                }
            }
        }
        Err(_) => {
            let short: String = text.chars().take(500).collect();
            Err(format!(
                "The model returned a response that was not JSON (HTTP {status}): {short}"
            ))
        }
    }
}

#[derive(Debug, Deserialize)]
struct ModelForm {
    name: String,
    #[serde(default)]
    return_to: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct UnloadForm {
    #[serde(default)]
    return_to: Option<String>,
}

fn model_error(name: &str, format: &str, err: impl std::fmt::Display) -> String {
    let engine = if format == "mlx" {
        "mlx-lm"
    } else {
        "llama.cpp"
    };
    let arch = models::find_model(name)
        .and_then(|m| m.architecture)
        .unwrap_or_else(|| "unknown".to_string());
    let engine = if format == "mlx" {
        engine.to_string()
    } else {
        format!("{engine} {}", models::LLAMA_BUILD)
    };
    format!("{engine} could not load '{name}' (architecture '{arch}'): {err}")
}

async fn start_model_by_name(name: &str) -> Result<(), String> {
    let Some(view) = models::find_model(name) else {
        return Err(format!("Model '{name}' was not found."));
    };
    if !view.runnable {
        return Err(format!("'{}' is not runnable: {}", view.name, view.reason));
    }
    let Some(weights) = view.weights_path.clone() else {
        return Err(format!("'{}' has no local weights path.", view.name));
    };
    backend::manager::start_model(&view.format, &weights)
        .await
        .map_err(|err| model_error(&view.name, &view.format, err))?;
    let mut settings = AppSettings::load();
    if view.format == "mlx" {
        settings.last_mlx_model_path = Some(weights);
    } else {
        settings.last_llama_model_path = Some(weights);
    }
    let _ = settings.save();
    Ok(())
}

async fn load_model(Form(form): Form<ModelForm>) -> Response {
    let redirect = target_redirect(form.return_to.as_deref());
    match start_model_by_name(&form.name).await {
        Ok(()) => set_notice(NoticeKind::Success, format!("Loaded {}.", form.name)),
        Err(err) => set_notice(NoticeKind::Error, err),
    }
    redirect.into_response()
}

async fn unload_model(Form(form): Form<UnloadForm>) -> Response {
    let redirect = target_redirect(form.return_to.as_deref());
    if let Some(loaded) = models::loaded_model() {
        match backend::manager::stop(&loaded.engine) {
            Ok(()) => set_notice(NoticeKind::Success, format!("Stopped {}.", loaded.name)),
            Err(err) => set_notice(
                NoticeKind::Error,
                format!("Could not stop {}: {err}", loaded.name),
            ),
        }
    } else {
        set_notice(NoticeKind::Success, "No model is running.");
    }
    redirect.into_response()
}

#[derive(Debug, Deserialize)]
struct SettingsForm {
    theme: Option<String>,
    server_port: Option<String>,
    llama_server_path: Option<String>,
    llama_port: Option<String>,
    llama_threads: Option<String>,
    auto_start_llama: Option<String>,
    mlx_python_path: Option<String>,
    mlx_port: Option<String>,
    auto_start_mlx: Option<String>,
    user_kind: Option<String>,
    model_dirs: Option<String>,
}

fn parse_model_dirs(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

async fn save_settings(Form(form): Form<SettingsForm>) -> Response {
    let mut settings = AppSettings::load();

    if let Some(theme) = form.theme {
        settings.theme = theme;
    }
    if let Some(value) = form.server_port {
        match value.trim().parse::<u16>() {
            Ok(port) => settings.server_port = port,
            Err(_) => return error_page("The API port must be a number between 1 and 65535."),
        }
    }
    if let Some(value) = form.llama_port {
        match value.trim().parse::<u16>() {
            Ok(port) => settings.llama_port = port,
            Err(_) => {
                return error_page("The llama.cpp port must be a number between 1 and 65535.")
            }
        }
    }
    if let Some(value) = form.mlx_port {
        match value.trim().parse::<u16>() {
            Ok(port) => settings.mlx_port = port,
            Err(_) => return error_page("The MLX port must be a number between 1 and 65535."),
        }
    }
    if let Some(value) = form.llama_threads {
        match value.trim().parse::<u32>() {
            Ok(threads) => settings.llama_threads = threads,
            Err(_) => return error_page("Threads must be a number between 1 and 256."),
        }
    }
    if let Some(path) = form.llama_server_path {
        settings.llama_server_path = non_empty(path);
    }
    if let Some(path) = form.mlx_python_path {
        settings.mlx_python_path = non_empty(path);
    }
    settings.auto_start_llama = form.auto_start_llama.is_some();
    settings.auto_start_mlx = form.auto_start_mlx.is_some();
    if let Some(raw_model_dirs) = form.model_dirs {
        settings.model_dirs = parse_model_dirs(&raw_model_dirs);
    }
    if let Some(kind) = form.user_kind {
        if matches!(kind.as_str(), "developer" | "nontechnical" | "unset") {
            settings.user_kind = kind;
        }
    }

    match settings.save() {
        Ok(()) => Redirect::to("/ui/settings").into_response(),
        Err(err) => error_page(&format!("Could not save settings: {err}")),
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

async fn settings_page() -> Html<String> {
    Html(settings_html(&AppSettings::load()))
}

async fn logs_page() -> Html<String> {
    Html(logs_html(&AppSettings::load()))
}

fn onboarding_page() -> String {
    let models = models::model_views();
    onboarding_page_with(&models)
}

fn onboarding_page_with(models: &[models::ModelView]) -> String {
    let ggufs: Vec<&models::ModelView> = models
        .iter()
        .filter(|model| model.format == "gguf")
        .collect();
    let primary = ggufs
        .iter()
        .copied()
        .find(|model| model.runnable)
        .or_else(|| ggufs.first().copied());
    let (detected, start_input, continue_label) = match primary {
        Some(model) if model.runnable => (
            format!(
                "Found {} local model{}. Start with <strong>{}</strong> ({}).",
                ggufs.len(),
                if ggufs.len() == 1 { "" } else { "s" },
                escape_html(&model.name),
                escape_html(&model.size_human)
            ),
            format!(
                r#"<input type="hidden" name="start_model" value="{}">"#,
                escape_html(&model.name)
            ),
            "Continue and start chatting",
        ),
        Some(model) => (
            format!(
                "Found {} local model{}. We'll help you check {} after setup.",
                ggufs.len(),
                if ggufs.len() == 1 { "" } else { "s" },
                escape_html(&model.name)
            ),
            String::new(),
            "Continue",
        ),
        None => (
            "No local models found yet. You can download one after setup.".to_string(),
            String::new(),
            "Continue",
        ),
    };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Welcome to SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="onboarding-body">
<main class="onboarding-card" aria-labelledby="onboarding-title" aria-describedby="onboarding-description">
  <header>
    <p class="eyebrow">SimpleStudio</p>
    <h1 id="onboarding-title">Private AI, without the cloud.</h1>
    <p class="lede" id="onboarding-description">Run a language model on your Mac. Your prompts and files stay on this machine.</p>
  </header>
  <form method="post" action="/ui/onboarding" class="onboarding-form" aria-labelledby="onboarding-choice-title">
    <p class="onboarding-detected">{detected}</p>
    {start_input}
    <fieldset>
      <legend id="onboarding-choice-title">How should we set things up?</legend>
      <label class="choice">
        <input type="radio" name="kind" value="nontechnical" checked aria-describedby="onboarding-new-ai-description">
        <span><strong>I'm new to local AI</strong><small id="onboarding-new-ai-description">Plain-language labels, safe defaults, fewer knobs.</small></span>
      </label>
      <label class="choice">
        <input type="radio" name="kind" value="developer" aria-describedby="onboarding-developer-description">
        <span><strong>I'm a developer</strong><small id="onboarding-developer-description">Show ports, paths, engine details, and logs sooner.</small></span>
      </label>
    </fieldset>
    <div class="form-actions">
      <button class="button primary wide" type="submit">{continue_label}</button>
      <button class="link-button" type="submit" name="kind" value="skip">Skip for now</button>
    </div>
  </form>
  <footer class="fineprint">You can change this later in Settings. No account, no telemetry.</footer>
</main>
</body>
</html>"#
    )
}

fn theme_class(settings: &AppSettings) -> &'static str {
    match settings.theme.as_str() {
        "dark" => " theme-dark",
        "light" => " theme-light",
        "high-contrast" => " theme-high-contrast",
        _ => "",
    }
}

fn server_control(
    settings: &AppSettings,
    loaded: Option<&models::LoadedModel>,
    return_to: &str,
) -> String {
    let api_port = match bound_port() {
        0 => settings.effective_port(),
        port => port,
    };
    let engine = loaded
        .map(|model| model.engine.as_str())
        .unwrap_or("stopped");
    let model_name = loaded
        .map(|model| model.name.as_str())
        .unwrap_or("No model loaded");
    let model_port = loaded
        .map(|model| model.port.to_string())
        .unwrap_or_else(|| settings.llama_port.to_string());

    let toggle = if loaded.is_some() {
        format!(
            r#"<form method="post" action="/ui/model/unload" class="server-stop-form"><input type="hidden" name="return_to" value="{}"><button class="button primary small server-toggle" type="submit" aria-label="Stop local server">Stop server</button></form>"#,
            escape_html(return_to)
        )
    } else {
        r#"<button class="button primary small server-toggle" type="submit" form="model-form" aria-label="Start local server">Start server</button>"#.to_string()
    };

    format!(
        r#"<section class="server-control" aria-label="Local server control">
  <span class="server-status{}" aria-hidden="true"></span>
  <span class="server-state"><strong>{}</strong><small>{} · port {}</small></span>
  {toggle}
  <details class="server-details">
    <summary>Developer</summary>
    <div class="server-details-panel">
      <p><span>Engine</span><code>{}</code></p>
      <p><span>Model</span><code>{}</code></p>
      <p><span>Model port</span><code>{}</code></p>
      <p><span>API port</span><code>{}</code></p>
      <p><span>Endpoint</span><code>http://127.0.0.1:{}/v1</code></p>
      <nav aria-label="Developer links">
        <a href="/ui/logs">Logs</a>
        <a href="/ui/settings">Engine &amp; ports</a>
        <a href="/ui/docs">Server docs</a>
      </nav>
    </div>
  </details>
</section>"#,
        if loaded.is_some() { "" } else { " idle" },
        escape_html(model_name),
        escape_html(engine),
        model_port,
        escape_html(engine),
        escape_html(model_name),
        escape_html(&model_port),
        api_port,
        api_port,
        toggle = toggle,
    )
}

fn chat_page(
    settings: &AppSettings,
    chat: Option<&chats::Chat>,
    notice: Option<PageNotice>,
) -> String {
    let summaries = chats::list().unwrap_or_default();
    chat_page_with(settings, chat, &summaries, notice)
}

fn notice_html(notice: Option<PageNotice>) -> String {
    match notice {
        Some(notice) => {
            let class = match notice.kind {
                NoticeKind::Error => "notice notice-error",
                NoticeKind::Success => "notice notice-success",
            };
            let role = match notice.kind {
                NoticeKind::Error => "alert",
                NoticeKind::Success => "status",
            };
            format!(
                r#"<p class="{class}" role="{role}">{}</p>"#,
                escape_html(&notice.message)
            )
        }
        None => String::new(),
    }
}

fn sidebar_chats(active: Option<&str>, summaries: &[chats::ChatSummary]) -> String {
    if summaries.is_empty() {
        return "<p class=\"chat-list-empty\">No chats yet.</p>".to_string();
    }
    let items = summaries
        .iter()
        .map(|summary| {
            let active_class = if Some(summary.id.as_str()) == active {
                " active"
            } else {
                ""
            };
            let current = if Some(summary.id.as_str()) == active {
                " aria-current=\"page\""
            } else {
                ""
            };
            format!(
                r#"<a class="chat-link{active_class}" href="/ui/chat/{id}"{current}><span>{title}</span><small>{count} message{s}</small></a>"#,
                id = escape_html(&summary.id),
                title = escape_html(&summary.title),
                count = summary.message_count,
                s = if summary.message_count == 1 { "" } else { "s" },
            )
        })
        .collect::<String>();
    format!(r#"<nav class="chat-list" aria-label="Chats">{items}</nav>"#)
}

fn model_cards(views: &[models::ModelView]) -> String {
    if views.is_empty() {
        return "<p class=\"model-empty\">No models found yet. Use Model downloader.</p>"
            .to_string();
    }
    views
        .iter()
        .map(|view| {
            let disabled = if view.runnable { "" } else { " disabled" };
            let checked = if view.loaded { " checked" } else { "" };
            let unavailable = if view.runnable { "" } else { " unavailable" };
            let reason = if view.runnable {
                String::new()
            } else {
                format!(
                    "<small class=\"model-reason\">{}</small>",
                    escape_html(&view.reason)
                )
            };
            format!(
                r#"<label class="model-choice{unavailable}">
      <input type="radio" name="name" value="{}"{}{}>
      <span class="model-choice-main"><strong>{}</strong><small>{} · {}</small>{}</span>
      <span class="model-choice-meta">{}</span>
    </label>"#,
                escape_html(&view.name),
                checked,
                disabled,
                escape_html(&view.name),
                escape_html(&view.format),
                escape_html(view.architecture.as_deref().unwrap_or("unknown")),
                reason,
                escape_html(&view.size_human),
            )
        })
        .collect::<String>()
}

fn chat_page_with(
    settings: &AppSettings,
    chat: Option<&chats::Chat>,
    summaries: &[chats::ChatSummary],
    notice: Option<PageNotice>,
) -> String {
    let views = models::model_views();
    let loaded = models::loaded_model();
    let model_cards = model_cards(&views);

    let active_id = chat.map(|c| c.id.as_str());
    let return_to = active_id.unwrap_or("new");
    let action = active_id
        .map(|id| format!("/ui/chat/{id}"))
        .unwrap_or_else(|| "/ui/chat".to_string());
    let action_attr = escape_html(&action);
    let title = chat.map(|c| c.title.as_str()).unwrap_or("New chat");

    let messages = chat
        .map(|c| {
            c.messages
                .iter()
                .map(|line| {
                    let role = if line.role == "user" {
                        "user"
                    } else {
                        "assistant"
                    };
                    let who = if role == "user" {
                        "You"
                    } else {
                        "SimpleStudio"
                    };
                    format!(
                        r#"<article class="message {role}" aria-label="{who}">
  <p class="message-who">{who}</p>
  <div class="message-body">{body}</div>
</article>"#,
                        body = render_text(&line.content)
                    )
                })
                .collect::<String>()
        })
        .unwrap_or_default();

    let empty_state = if messages.is_empty() {
        let action = &action_attr;
        format!(
            r#"<section class="empty-state" aria-labelledby="empty-state-title">
  <p class="eyebrow">Start a local conversation</p>
  <h1 id="empty-state-title">What do you want to work on?</h1>
  <nav class="suggestions" aria-label="Suggested prompts">
    <form method="post" action="{action}" class="suggestion-form"><input type="hidden" name="message" value="Summarize this document: "><button class="suggestion" type="submit">Summarize a document</button></form>
    <form method="post" action="{action}" class="suggestion-form"><input type="hidden" name="message" value="Explain this code: "><button class="suggestion" type="submit">Explain this code</button></form>
    <form method="post" action="{action}" class="suggestion-form"><input type="hidden" name="message" value="Draft an email about "><button class="suggestion" type="submit">Draft an email</button></form>
  </nav>
</section>"#
        )
    } else {
        String::new()
    };
    let empty_class = if messages.is_empty() { " empty" } else { "" };

    let chat_actions = match chat {
        Some(c) => format!(
            r#"<details class="chat-actions">
  <summary>Chat options</summary>
  <div class="chat-actions-panel">
    <form method="post" action="/ui/chat/{id}/rename" class="rename-form">
      <label class="field" for="chat-title"><span>Title</span><input id="chat-title" name="title" value="{title}" maxlength="80" required></label>
      <button class="button small" type="submit">Rename</button>
    </form>
    <div class="export-form">
      <form method="post" action="/ui/chat/{id}/export"><input type="hidden" name="format" value="json"><button class="button small ghost" type="submit">Export JSON</button></form>
      <form method="post" action="/ui/chat/{id}/export"><input type="hidden" name="format" value="md"><button class="button small ghost" type="submit">Export Markdown</button></form>
      <a class="button small ghost danger-link" href="/ui/chat/{id}/delete">Delete</a>
    </div>
  </div>
</details>"#,
            id = escape_html(&c.id),
            title = escape_html(&c.title),
        ),
        None => String::new(),
    };

    let max_tokens = chat.and_then(|c| c.max_tokens).unwrap_or(1024);
    let temperature = chat.and_then(|c| c.temperature).unwrap_or(0.7);
    let stop = chat.map(|c| c.stop.join(", ")).unwrap_or_default();
    let generation = format!(
        r#"<details class="generation-settings">
  <summary>Generation</summary>
  <div class="generation-grid">
    <label class="field" for="max-tokens"><span>Max tokens</span><input id="max-tokens" name="max_tokens" value="{max_tokens}" inputmode="numeric" autocomplete="off"></label>
    <label class="field" for="temperature"><span>Temperature</span><input id="temperature" name="temperature" value="{temperature}" inputmode="decimal" autocomplete="off"></label>
    <label class="field wide" for="stop"><span>Stop sequences (comma separated)</span><input id="stop" name="stop" value="{stop}" autocomplete="off"></label>
  </div>
</details>"#,
        stop = escape_html(&stop),
    );

    let developer_note = if settings.user_kind == "developer" {
        r#"<a class="side-link" href="/ui/settings">Engine &amp; ports</a>
<a class="side-link" href="/ui/logs">Logs</a>"#
    } else {
        r#"<a class="side-link" href="/ui/settings">Settings</a>"#
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="app-body{theme_class}">
<div class="app-shell">
  <aside class="sidebar" aria-label="Application sidebar">
    <div class="brand"><span>SimpleStudio</span></div>
    <a class="new-chat" href="/ui/new-chat"><span aria-hidden="true">＋</span> New chat</a>
    {chat_list}
    <div class="side-spacer" aria-hidden="true"></div>
    <nav class="side-nav" aria-label="Workspace">
      <a class="side-link" href="/ui/download">Model downloader</a>
    </nav>
    <nav class="side-links" aria-label="Application">{developer_note}</nav>
  </aside>

  <main class="workspace" id="main">
    <header class="topbar">
      <div class="topbar-heading">
        <h1 class="topbar-title">{title}</h1>
        {chat_actions}
      </div>
      <div class="topbar-actions">
        {server_control}
      </div>
    </header>

    <section class="content" aria-label="Conversation and model picker">
      <div class="chat-column{empty_class}">
        {empty_state}
        <div class="messages" aria-live="polite" aria-relevant="additions" aria-atomic="false" aria-label="Conversation">{messages}</div>
      </div>
      <aside class="inspector" aria-labelledby="model-picker-title">
        <header class="model-picker-head">
          <h2 class="eyebrow" id="model-picker-title">Model</h2>
          <a class="side-link download-link" href="/ui/download">Get more models <span aria-hidden="true">→</span></a>
        </header>
        <form id="model-form" method="post" action="/ui/model/load" class="model-form" aria-labelledby="model-picker-title" aria-describedby="model-picker-help">
          <input type="hidden" name="return_to" value="{return_to}">
          <fieldset class="model-list" id="model-name" aria-describedby="model-picker-help">
            <legend class="sr-only">Choose a model</legend>
            {model_cards}
          </fieldset>
          <button class="button primary wide" type="submit">Load model</button>
        </form>
        <p class="hint" id="model-picker-help">Only runnable local models can be loaded. Pick one, then Load.</p>
      </aside>
    </section>

    <section class="composer-wrap" aria-label="Message composer">
      {notice}
      <form method="post" action="{action}" class="composer" aria-label="Send a message">
        <label class="sr-only" for="message">Message</label>
        <textarea id="message" name="message" rows="2" placeholder="Ask anything…" required autocapitalize="sentences" autocomplete="off" spellcheck="true" enterkeyhint="send" aria-label="Message"></textarea>
        {generation}
        <div class="composer-row">
          <button class="button primary" type="submit" aria-label="Send message">Send</button>
        </div>
      </form>
    </section>
  </main>
</div>
</body>
</html>"#,
        title = escape_html(title),
        chat_list = sidebar_chats(active_id, summaries),
        developer_note = developer_note,
        server_control = server_control(settings, loaded.as_ref(), return_to),
        empty_state = empty_state,
        empty_class = empty_class,
        messages = messages,
        model_cards = model_cards,
        chat_actions = chat_actions,
        notice = notice_html(notice),
        generation = generation,
        action = action_attr,
        return_to = escape_html(return_to),
        theme_class = theme_class(settings),
    )
}

#[allow(clippy::too_many_arguments)]
fn download_html(
    settings: &AppSettings,
    memory: Option<u64>,
    catalog_models: &[catalog::CatalogModel],
    repo: &str,
    query: &str,
    files: &[(String, u64)],
    results: &[String],
    done: bool,
    done_repo: Option<&str>,
    done_file: Option<&str>,
    error: Option<&str>,
    query_model: Option<&str>,
    downloaded_models: &[downloads::DownloadedModel],
) -> String {
    let done = download_was_recorded(done, done_repo, done_file, downloaded_models);
    let result_rows = results
        .iter()
        .map(|name| {
            format!(
                r#"<form method="post" action="/ui/download/search" class="result-row">
  <input type="hidden" name="repo" value="{}">
  <button class="result" type="submit"><span>{}</span><small>View GGUF files <span aria-hidden="true">→</span></small></button>
</form>"#,
                escape_html(name),
                escape_html(name)
            )
        })
        .collect::<String>();

    let file_rows = files
        .iter()
        .map(|(name, size)| {
            let fit = catalog::fit_for(*size, memory);
            let size_label = if *size == 0 {
                "size unknown".to_string()
            } else {
                downloads::human_size(*size)
            };
            let recommended = if name.to_ascii_uppercase().contains("Q4_K_M") {
                r#" <span class="fit-badge fit-great">Recommended</span>"#
            } else {
                ""
            };
            format!(
                r#"<form method="post" action="/ui/download/start" class="result-row">
  <input type="hidden" name="repo" value="{}">
  <input type="hidden" name="file" value="{}">
  <button class="result download-result" type="submit"><span>{}</span><small>Download · {} · {}</small>{}</button>
</form>"#,
                escape_html(repo),
                escape_html(name),
                escape_html(name),
                escape_html(&size_label),
                escape_html(fit.label()),
                recommended
            )
        })
        .collect::<String>();

    let selected = catalog_models
        .iter()
        .find(|model| Some(model.name.as_str()) == query_model)
        .or_else(|| catalog_models.first());
    let model_cards = catalog_models
        .iter()
        .map(|model| {
            let selected_class = if selected.is_some_and(|chosen| chosen.name == model.name) {
                " selected"
            } else {
                ""
            };
            let mut href = format!("/ui/download?model={}", encode_component(&model.name));
            if !repo.is_empty() {
                href.push_str(&format!("&repo={}", encode_component(repo)));
            }
            if !query.is_empty() {
                href.push_str(&format!("&q={}", encode_component(query)));
            }
            format!(
                r#"<article class="model-card{selected_class}">
  <a class="model-choice-link" href="{}" aria-label="Select {}">
    <span class="model-card-head">
      <strong>{}</strong>
      <span class="fit-badge {}">{}</span>
    </span>
    <small>{} · {} · {}</small>
    <small>{}</small>
  </a>
</article>"#,
                escape_html(&href),
                escape_html(&model.name),
                escape_html(&model.name),
                model.fit.class(),
                model.fit.label(),
                escape_html(&model.params),
                escape_html(&model.file),
                catalog::size_label(model.size),
                escape_html(&model.blurb),
            )
        })
        .collect::<String>();

    let downloaded = downloaded_models
        .iter()
        .map(|model| {
            format!(
                "<li><span>{}</span><small>{}</small></li>",
                escape_html(&model.name),
                downloads::human_size(model.size)
            )
        })
        .collect::<String>();

    let notice = if let Some(error) = error {
        format!(
            "<p class=\"error-text\" role=\"alert\">{}</p>",
            escape_html(error)
        )
    } else if done {
        "<p class=\"success-text\" role=\"status\">Downloaded. The model is now in your model picker.</p>"
            .to_string()
    } else {
        String::new()
    };

    let result_block = if !result_rows.is_empty() {
        format!(
            "<section class=\"download-section\" aria-labelledby=\"search-results-title\"><h2 id=\"search-results-title\">Search results</h2>{result_rows}</section>"
        )
    } else {
        String::new()
    };
    let file_block = if !file_rows.is_empty() {
        format!(
            "<section class=\"download-section\" aria-labelledby=\"gguf-files-title\"><h2 id=\"gguf-files-title\">GGUF files in {}</h2>{file_rows}</section>",
            escape_html(repo)
        )
    } else {
        String::new()
    };
    let downloaded_block = if downloaded.is_empty() {
        "<p class=\"hint\" role=\"status\">Nothing downloaded yet. Pick a model above.</p>"
            .to_string()
    } else {
        format!(
            "<ul class=\"downloaded-list\" aria-label=\"Downloaded model files\">{downloaded}</ul>"
        )
    };
    let catalog_block = if model_cards.is_empty() {
        "<p class=\"hint\" role=\"status\">No models available. Check your connection and reload.</p>"
            .to_string()
    } else {
        model_cards
    };
    let selected_block = if let Some(model) = selected {
        let alternatives = model
            .alternatives
            .iter()
            .filter(|(name, size)| name != &model.file && *size > 0)
            .map(|(name, size)| {
                format!(
                    r#"<form method="POST" action="/ui/download/start" class="quant-row">
  <input type="hidden" name="repo" value="{}">
  <input type="hidden" name="file" value="{}">
  <button class="quant" type="submit"><span>{}</span><small>{}</small></button>
</form>"#,
                    escape_html(&model.repo),
                    escape_html(name),
                    escape_html(name),
                    catalog::size_label(*size)
                )
            })
            .collect::<String>();
        let alternatives_block = if alternatives.is_empty() {
            String::new()
        } else {
            format!(
                r#"<details class="quant-picker"><summary>Other sizes</summary><div class="quant-list">{alternatives}</div></details>"#
            )
        };
        let already_downloaded = downloaded_models
            .iter()
            .any(|downloaded| downloaded.repo == model.repo && downloaded.file == model.file);
        let downloaded_note = if already_downloaded {
            "<p class=\"success-text\" role=\"status\">Downloaded. Available in your model picker.</p>"
        } else {
            ""
        };
        format!(
            r#"<article class="model-details" aria-labelledby="selected-model-title">
  <header class="model-details-head">
    <div>
      <h2 id="selected-model-title">{name}</h2>
      <p class="model-meta">{params} parameters · {repo}</p>
    </div>
    <span class="fit-badge {fit_class}">{fit_label}</span>
  </header>
  <p class="model-blurb">{blurb}</p>
  <p class="model-meta">Recommended file: {file} · {size} · 4-bit Q4_K_M or higher when your Mac can run it</p>
  <p class="model-meta"><a href="{hf_url}">View on Hugging Face</a></p>
  {downloaded_note}
  <div class="model-actions">
    <form method="POST" action="/ui/download/start" aria-label="Download {name}">
      <input type="hidden" name="repo" value="{repo}">
      <input type="hidden" name="file" value="{file}">
      <button class="button primary download-primary" type="submit">Download · {size}</button>
    </form>
    {alternatives_block}
  </div>
</article>"#,
            name = escape_html(&model.name),
            params = escape_html(&model.params),
            repo = escape_html(&model.repo),
            fit_class = model.fit.class(),
            fit_label = model.fit.label(),
            blurb = escape_html(&model.blurb),
            file = escape_html(&model.file),
            size = catalog::size_label(model.size),
            hf_url = escape_html(&hf_model_url(&model.repo)),
            downloaded_note = downloaded_note,
            alternatives_block = alternatives_block,
        )
    } else {
        r#"<article class="model-details"><p class="hint" role="status">No models available. Check your connection and reload.</p></article>"#.to_string()
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Models · SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="download-body page-body{theme_class}">
<main class="page download-page" aria-labelledby="models-title">
  <a class="back-link" href="/"><span aria-hidden="true">←</span> Back to chat</a>
  <header class="download-header">
    <div>
      <p class="eyebrow">Model library</p>
      <h1 id="models-title">Models for this Mac</h1>
    </div>
    <p class="lede" id="models-description">{memory_label} · sorted by how well each one fits. Download one, then load it from the chat screen.</p>
  </header>
  {notice}
  <div class="download-workspace">
    <aside class="model-browser" aria-label="Local model catalog" aria-describedby="models-description">
      <section class="panel download-panel download-search-panel" aria-label="Search Hugging Face repositories">
        <h2>Find any GGUF model</h2>
        <p class="hint">Keyword, <code>owner/model</code>, or full Hugging Face URL. Choose 4-bit or higher if your Mac can handle it.</p>
        <form method="post" action="/ui/download/search" class="download-form" aria-label="Search Hugging Face">
          <label class="field wide" for="hugging-face-query"><span>Search Hugging Face</span><input id="hugging-face-query" name="q" value="{query}" placeholder="e.g. Qwen2.5 3B GGUF" autocomplete="off"></label>
          <button class="button" type="submit">Search</button>
        </form>
        <form method="post" action="/ui/download/search" class="download-form" aria-label="Open repository">
          <label class="field wide" for="repository-id"><span>Or paste a repository id / URL</span><input id="repository-id" name="repo" value="{repo}" placeholder="owner/model-GGUF or https://huggingface.co/owner/model-GGUF" autocomplete="off"></label>
          <button class="button" type="submit">Open repository</button>
        </form>
      </section>
      {result_block}
      {file_block}
      <div class="model-browser-list" tabindex="0" aria-label="Scrollable models">{catalog_block}</div>
      <section class="download-section downloaded-section" aria-labelledby="downloaded-models-title">
        <h2 id="downloaded-models-title">Downloaded models</h2>
        {downloaded_block}
      </section>
    </aside>
    <section class="model-detail-pane" aria-label="Selected model details">{selected_block}</section>
  </div>
</main>
</body>
</html>"#,
        theme_class = theme_class(settings),
        memory_label = catalog::memory_label(memory),
        notice = notice,
        catalog_block = catalog_block,
        selected_block = selected_block,
        query = escape_html(query),
        repo = escape_html(repo),
        result_block = result_block,
        file_block = file_block,
        downloaded_block = downloaded_block,
    )
}

fn settings_html(settings: &AppSettings) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Settings · SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="page-body{theme_class}">
<main class="page" aria-labelledby="settings-title">
  <a class="back-link" href="/"><span aria-hidden="true">←</span> Back to chat</a>
  <header>
    <p class="eyebrow">SimpleStudio</p>
    <h1 id="settings-title">Settings</h1>
    <p class="lede">Paths and ports. Most people can leave these alone.</p>
  </header>
  <form method="post" action="/ui/settings" class="panel settings-form" aria-labelledby="settings-title">
    <div class="form-grid">
      <label class="field" for="theme"><span>Theme</span>
        <select id="theme" name="theme">
          <option value="auto" {auto}>System</option>
          <option value="light" {light}>Light</option>
          <option value="dark" {dark}>Dark</option>
          <option value="high-contrast" {high_contrast}>High contrast</option>
        </select>
      </label>
      <label class="field" for="user-kind"><span>I am a</span>
        <select id="user-kind" name="user_kind">
          <option value="nontechnical" {nontechnical}>Non-technical Mac user</option>
          <option value="developer" {developer}>Developer</option>
          <option value="unset" {unset}>Prefer not to say</option>
        </select>
      </label>
      <label class="field" for="api-port"><span>API port</span><input id="api-port" type="text" name="server_port" value="{server_port}" inputmode="numeric" autocomplete="off"></label>
      <label class="field" for="llama-port"><span>llama.cpp port</span><input id="llama-port" type="text" name="llama_port" value="{llama_port}" inputmode="numeric" autocomplete="off"></label>
      <label class="field" for="mlx-port"><span>MLX port</span><input id="mlx-port" type="text" name="mlx_port" value="{mlx_port}" inputmode="numeric" autocomplete="off"></label>
      <label class="field" for="llama-threads"><span>llama.cpp threads</span><input id="llama-threads" type="text" name="llama_threads" value="{threads}" inputmode="numeric" autocomplete="off"></label>
      <label class="field wide" for="llama-server-path"><span>llama-server path</span><input id="llama-server-path" type="text" name="llama_server_path" value="{llama_path}" placeholder="/path/to/llama-server" autocomplete="off"></label>
      <label class="field wide" for="mlx-python-path"><span>MLX Python path</span><input id="mlx-python-path" type="text" name="mlx_python_path" value="{mlx_path}" placeholder="Optional" autocomplete="off"></label>
      <label class="field wide" for="model-dirs"><span>Models directory</span><textarea id="model-dirs" name="model_dirs" rows="2" placeholder="~/.lmstudio/models, /path/to/other-models">{model_dirs}</textarea></label>
    </div>
    <label class="check" for="auto-start-llama"><input id="auto-start-llama" type="checkbox" name="auto_start_llama" value="on" {auto_llama}> Start llama.cpp when SimpleStudio opens</label>
    <label class="check" for="auto-start-mlx"><input id="auto-start-mlx" type="checkbox" name="auto_start_mlx" value="on" {auto_mlx}> Start MLX when SimpleStudio opens</label>
    <div class="form-actions">
      <button class="button primary" type="submit">Save settings</button>
      <a class="button ghost" href="/">Cancel</a>
    </div>
  </form>
  <p class="fineprint">Settings are stored in ~/Library/Application Support/SimpleStudio/settings.json</p>
</main>
</body>
</html>"#,
        auto = selected(&settings.theme, "auto"),
        light = selected(&settings.theme, "light"),
        dark = selected(&settings.theme, "dark"),
        high_contrast = selected(&settings.theme, "high-contrast"),
        nontechnical = selected(&settings.user_kind, "nontechnical"),
        developer = selected(&settings.user_kind, "developer"),
        unset = selected(&settings.user_kind, "unset"),
        server_port = settings.server_port,
        llama_port = settings.llama_port,
        mlx_port = settings.mlx_port,
        threads = settings.llama_threads,
        llama_path = escape_html(settings.llama_server_path.as_deref().unwrap_or("")),
        mlx_path = escape_html(settings.mlx_python_path.as_deref().unwrap_or("")),
        model_dirs = escape_html(&settings.model_dirs.join(", ")),
        auto_llama = checked(settings.auto_start_llama),
        auto_mlx = checked(settings.auto_start_mlx),
        theme_class = theme_class(settings),
    )
}

async fn server_docs_page() -> Html<String> {
    Html(server_docs_html(&AppSettings::load()))
}

fn server_docs_html(settings: &AppSettings) -> String {
    let api_port = match bound_port() {
        0 => settings.effective_port(),
        port => port,
    };
    let endpoint = format!("http://127.0.0.1:{api_port}/v1");
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Server docs · SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="app-body">
<main class="page wide-page docs-scroll" aria-labelledby="server-docs-title">
  <a class="back-link" href="/"><span aria-hidden="true">←</span> Back to chat</a>
  <header>
    <p class="eyebrow">Developer</p>
    <h1 id="server-docs-title">Server docs</h1>
    <p class="lede">SimpleStudio serves a local OpenAI-compatible API on <code>{endpoint}</code>. This page is served by SimpleStudio itself; no JavaScript is used. Served at <code>/ui/docs</code>.</p>
  </header>

  <section class="panel docs-panel" aria-labelledby="local-server">
    <h2 id="local-server">Local server</h2>
    <p>The API listener starts automatically on <code>127.0.0.1:{api_port}</code>. It stays local by default. The topbar <strong>Start server</strong> / <strong>Stop server</strong> buttons control the loaded model engine used by chat, not the API listener itself.</p>
    <p>A chat request will fail clearly if no model is loaded. Load a model from the picker or call the model-management endpoints below.</p>
  </section>

  <section class="panel docs-panel" aria-labelledby="openai-compatible">
    <h2 id="openai-compatible">OpenAI-compatible endpoints</h2>
    <ul>
      <li><code>GET /v1/models</code> — list models known to SimpleStudio.</li>
      <li><code>POST /v1/chat/completions</code> — chat completions; OpenAI-style request JSON.</li>
      <li><code>POST /api/models/load</code> — load a model; JSON <code>name</code> (inventory name) or <code>path</code> (model directory / GGUF weights path); at least one is required. Example: <code>{{"name":"model"}}</code>.</li>
      <li><code>POST /api/models/unload</code> — unload the current model.</li>
    </ul>
    <pre><code>curl http://127.0.0.1:{api_port}/v1/chat/completions   -H "Content-Type: application/json"   -d '{{"model":"local-model","messages":[{{"role":"user","content":"Hello"}}],"max_tokens":256}}'</code></pre>
  </section>

  <section class="panel docs-panel" aria-labelledby="model-management">
    <h2 id="model-management">Model management</h2>
    <ul>
      <li><code>GET /api/models</code> — model inventory with runnable state and reasons.</li>
      <li><code>POST /api/models/load</code> — start a local GGUF/MLX model.</li>
      <li><code>POST /api/models/unload</code> — stop the current model.</li>
      <li><code>GET /api/backends</code> — backend/engine status.</li>
      <li><code>GET /api/settings</code> — read current settings.</li>
      <li><code>POST /api/settings</code> — save settings JSON. Local-only; no separate access control.</li>
    </ul>
  </section>

  <section class="panel docs-panel" aria-labelledby="diagnostics">
    <h2 id="diagnostics">Diagnostics</h2>
    <ul>
      <li><code>GET /api/status</code> — server/model status.</li>
      <li><code>GET /api/logs</code> — recent app and engine logs.</li>
      <li><a href="/ui/logs">Open logs page</a></li>
      <li><a href="/ui/download">Open model downloader</a></li>
      <li><a href="/ui/settings">Open settings</a></li>
    </ul>
  </section>

  <section class="panel docs-panel" aria-labelledby="notes">
    <h2 id="notes">What this is not</h2>
    <p>This is not a full LM Studio clone. There is no separate remote server mode, no idle eviction, no embeddings API, and no other compatibility family on this page. Keep the listener bound to localhost.</p>
  </section>
</main>
</body>
</html>"#,
        endpoint = escape_html(&endpoint),
        api_port = api_port,
    )
}

fn logs_html(settings: &AppSettings) -> String {
    let lines = crate::logs::tail(300)
        .iter()
        .map(|line| {
            format!(
                "<div class=\"log-line\"><span class=\"log-time\">{}</span><span class=\"log-source\">{}</span><span class=\"log-text\">{}</span></div>",
                escape_html(&line.ts),
                escape_html(&line.source),
                escape_html(&line.line)
            )
        })
        .collect::<String>();
    let body = if lines.is_empty() {
        "<p class=\"hint\" role=\"status\">No log lines yet.</p>".to_string()
    } else {
        format!("<div class=\"logs\" role=\"log\" aria-live=\"off\" aria-label=\"Application logs\">{lines}</div>")
    };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Logs · SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="page-body{theme_class}">
<main class="page wide-page" aria-labelledby="logs-title">
  <a class="back-link" href="/"><span aria-hidden="true">←</span> Back to chat</a>
  <header>
    <p class="eyebrow">Diagnostics</p>
    <h1 id="logs-title">Logs</h1>
    <p class="lede">Recent app and engine output. Newest last.</p>
  </header>
  {body}
</main>
</body>
</html>"#,
        body = body,
        theme_class = theme_class(settings),
    )
}

fn error_page(message: &str) -> Response {
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Settings error</title><link rel="stylesheet" href="/ui/app.css"></head>
<body class="page-body"><main class="page" aria-labelledby="settings-error-title"><a class="back-link" href="/ui/settings"><span aria-hidden="true">←</span> Back to settings</a><h1 id="settings-error-title">That did not save</h1><p class="error-text" role="alert">{}</p></main></body>
</html>"#,
        escape_html(message)
    );
    (StatusCode::BAD_REQUEST, Html(html)).into_response()
}

fn selected(current: &str, value: &str) -> &'static str {
    if current == value {
        "selected"
    } else {
        ""
    }
}

fn checked(value: bool) -> &'static str {
    if value {
        "checked"
    } else {
        ""
    }
}

fn render_text(value: &str) -> String {
    escape_html(value).replace('\n', "<br>")
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_chat(title: &str, messages: Vec<(&str, &str)>) -> chats::Chat {
        chats::Chat {
            schema_version: chats::SCHEMA_VERSION,
            id: "11111111-1111-4111-8111-111111111111".to_string(),
            title: title.to_string(),
            created_at: "2026-12-01T00:00:00.000Z".to_string(),
            updated_at: "2026-12-01T00:00:00.000Z".to_string(),
            max_tokens: Some(1024),
            temperature: Some(0.7),
            stop: Vec::new(),
            messages: messages
                .into_iter()
                .map(|(role, content)| chats::ChatMessage {
                    role: role.to_string(),
                    content: content.to_string(),
                    created_at: "2026-12-01T00:00:00.000Z".to_string(),
                })
                .collect(),
        }
    }

    fn synthetic_model(name: &str) -> catalog::CatalogModel {
        catalog::CatalogModel {
            name: name.to_string(),
            repo: "owner/model-GGUF".to_string(),
            blurb: "A small test model.".to_string(),
            params: "1B".to_string(),
            file: "model.Q4_K_M.gguf".to_string(),
            size: 1024,
            fit: catalog::Fit::Great,
            alternatives: vec![("model.Q8_0.gguf".to_string(), 2048)],
        }
    }

    #[test]
    fn hf_repo_input_accepts_keywords_urls_and_ids() {
        assert_eq!(normalize_hf_repo_input("llama"), None);
        assert_eq!(
            normalize_hf_repo_input("owner/model"),
            Some("owner/model".to_string())
        );
        assert_eq!(
            normalize_hf_repo_input("https://huggingface.co/owner/model-GGUF"),
            Some("owner/model-GGUF".to_string())
        );
        assert_eq!(
            normalize_hf_repo_input("https://huggingface.co/owner/model-GGUF/tree/main"),
            Some("owner/model-GGUF".to_string())
        );
        assert_eq!(
            normalize_hf_repo_input(
                "https://huggingface.co/owner/model-GGUF/resolve/main/model.Q4_K_M.gguf"
            ),
            Some("owner/model-GGUF".to_string())
        );
        assert_eq!(normalize_hf_repo_input(""), None);
        assert_eq!(normalize_hf_repo_input("   "), None);
        assert_eq!(
            hf_model_url("owner/model-GGUF"),
            "https://huggingface.co/owner/model-GGUF".to_string()
        );
    }

    #[test]
    fn html_escaping_blocks_markup_and_attribute_breakout() {
        let escaped = escape_html(r#"<script>alert("x")</script> & 'quoted'"#);
        assert_eq!(
            escaped,
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;quoted&#39;"
        );
    }

    fn synthetic_view(name: &str, runnable: bool) -> models::ModelView {
        models::ModelView {
            name: name.to_string(),
            path: "/tmp/model.gguf".to_string(),
            format: "gguf".to_string(),
            architecture: Some("llama".to_string()),
            size: 1024,
            size_human: "1 KB".to_string(),
            weights_path: Some("/tmp/model.gguf".to_string()),
            runnable,
            reason: if runnable {
                String::new()
            } else {
                "llama-server is not configured.".to_string()
            },
            loaded: false,
        }
    }

    #[test]
    fn a_fresh_install_sees_onboarding() {
        let page = onboarding_page_with(&[]);
        assert!(page.contains("How should we set things up?"));
        assert!(page.contains("action=\"/ui/onboarding\""));
        assert!(page.contains("No local models found yet"));
        assert!(!page.contains("name=\"start_model\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn onboarding_offers_to_start_a_detected_model() {
        let model = synthetic_view("Local <Gemma>", true);
        let page = onboarding_page_with(&[model]);
        assert!(page.contains("Found 1 local model."));
        assert!(page.contains("Continue and start chatting"));
        assert!(page.contains("name=\"start_model\" value=\"Local &lt;Gemma&gt;\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn onboarding_does_not_offer_to_start_an_unrunnable_model() {
        let model = synthetic_view("Broken", false);
        let page = onboarding_page_with(&[model]);
        assert!(page.contains("We&#39;ll help you check") || page.contains("We'll help you check"));
        assert!(!page.contains("name=\"start_model\""));
        assert!(!page.contains("Continue and start chatting"));
    }

    #[test]
    fn models_directory_setting_is_trimmed_comma_separated_and_omission_safe() {
        let parsed = parse_model_dirs(" ~/models/a , /models/b,, \n ~/models/c , /models/d ");
        assert_eq!(
            parsed,
            vec![
                "~/models/a".to_string(),
                "/models/b".to_string(),
                "~/models/c".to_string(),
                "/models/d".to_string(),
            ]
        );
        assert!(parse_model_dirs("").is_empty());
        let form: SettingsForm = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(form.model_dirs.is_none());
    }

    #[test]
    fn server_docs_lists_only_real_local_api_and_no_js() {
        let page = server_docs_html(&AppSettings::default());
        assert!(page.contains("/ui/docs"));
        assert!(page.contains("/v1/chat/completions"));
        assert!(page.contains("/v1/models"));
        assert!(page.contains("GET /api/status"));
        assert!(page.contains("GET /api/logs"));
        assert!(page.contains("POST /api/models/load"));
        assert!(page.contains("<code>name</code>"));
        assert!(page.contains("<code>path</code>"));
        assert!(!page.contains("<code>name</code> or <code>model</code>"));
        assert!(page.contains("POST /api/models/unload"));
        assert!(page.contains("http://127.0.0.1:1234/v1"));
        assert!(page.contains("app-body"));
        assert!(page.contains("docs-scroll"));
        assert!(!page.contains("page-body"));
        assert!(!page.contains("<script"));
        assert!(!page.contains("api/v1"));
        assert!(!page.to_ascii_lowercase().contains("anthropic"));
        assert!(!page.to_ascii_lowercase().contains("auth token"));
    }

    #[test]
    fn high_contrast_theme_class_is_supported() {
        let mut settings = AppSettings::default();
        settings.theme = "high-contrast".to_string();
        assert_eq!(theme_class(&settings), " theme-high-contrast");

        settings.theme = "unknown".to_string();
        assert_eq!(theme_class(&settings), "");
    }

    #[test]
    fn high_contrast_theme_is_selectable_and_persisted_by_settings_form() {
        let mut settings = AppSettings::default();
        settings.theme = "high-contrast".to_string();
        let page = settings_html(&settings);
        assert!(page.contains("value=\"high-contrast\" selected"));
        assert!(page.contains("High contrast"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn removed_copy_is_absent_globally() {
        let mut settings = AppSettings::default();
        settings.onboarded = true;
        let chat = chat_page_with(&settings, None, &[], None);
        let preferences = settings_html(&settings);
        for page in [chat.as_str(), preferences.as_str(), CSS] {
            assert!(!page.contains("Ask a question, draft something"));
            assert!(!page.contains("Everything stays on this Mac"));
            assert!(!page.contains("empty-state-description"));
            assert!(!page.contains("LOCAL WORKSPACE"));
            assert!(!page.contains("Local workspace"));
            assert!(!page.contains("<script"));
        }
    }

    #[test]
    fn human_high_contrast_palette() {
        assert!(CSS.contains(".theme-high-contrast"));
        assert!(CSS.contains("#005B5C"));
        assert!(CSS.contains("#F7C8D8"));
        assert!(!CSS.contains("#7A2E18"));
        assert!(CSS.contains(".theme-high-contrast .button.primary.download-primary"));
        assert!(CSS.contains("color: #000000"));
        assert!(CSS.contains("border-color: #000000"));
        assert!(CSS.contains("box-shadow: none"));
        assert!(CSS.contains("text-shadow: none"));
    }

    #[test]
    fn high_contrast_download_button_wins_shared_button_cascade() {
        let selector = ".theme-high-contrast .button.primary.download-primary";
        let shared_primary = CSS
            .find(".button.primary {")
            .expect("shared primary button rule");
        let shared_hover = CSS
            .find(".button.primary:hover {")
            .expect("shared primary hover rule");
        let override_pos = CSS.find(selector).expect("specific download override");
        assert!(override_pos > shared_primary);
        assert!(override_pos > shared_hover);

        let block = CSS[override_pos..]
            .split('}')
            .next()
            .expect("download override block");
        assert!(block.contains("background: var(--accent-pink)"));
        assert!(block.contains("color: #000000"));
        assert!(block.contains("border-color: #000000"));
        assert!(block.contains("box-shadow: none"));
        assert!(block.contains("text-shadow: none"));
        assert!(CSS.contains(".theme-high-contrast .button.primary.download-primary:hover"));
    }

    #[test]
    fn done_notice_requires_recorded_repo_and_file() {
        let recorded = downloads::DownloadedModel {
            name: "owner/model / model.Q4_K_M.gguf".to_string(),
            repo: "owner/model".to_string(),
            file: "model.Q4_K_M.gguf".to_string(),
            path: "/tmp/model.Q4_K_M.gguf".to_string(),
            size: 1024,
        };
        let indexed = [recorded];
        assert!(!download_was_recorded(true, None, None, &[]));
        assert!(!download_was_recorded(
            true,
            Some("owner/model"),
            Some("model.Q4_K_M.gguf"),
            &[]
        ));
        assert!(!download_was_recorded(
            true,
            Some("owner/other"),
            Some("model.Q4_K_M.gguf"),
            &indexed
        ));
        assert!(download_was_recorded(
            true,
            Some("owner/model"),
            Some("model.Q4_K_M.gguf"),
            &indexed
        ));
    }

    #[test]
    fn the_chat_page_has_no_scripts_and_uses_forms() {
        let mut settings = AppSettings::default();
        settings.onboarded = true;
        settings.user_kind = "developer".to_string();
        let page = chat_page_with(&settings, None, &[], None);
        assert!(page.contains("action=\"/ui/chat\""));
        assert!(page.contains("action=\"/ui/model/load\""));
        assert!(page.contains("Engine &amp; ports"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn downloader_is_two_pane_no_js_lm_studio_layout() {
        let models = [synthetic_model("First model")];
        let page = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            false,
            None,
            None,
            None,
            None,
            &[],
        );
        assert!(page.contains("class=\"download-body"));
        assert!(page.contains("class=\"download-workspace\""));
        assert!(page.contains("class=\"model-browser\""));
        assert!(page.contains("class=\"model-browser-list\""));
        assert!(page.contains("class=\"model-details\""));
        assert!(page.contains("class=\"button primary download-primary\""));
        assert!(page.contains("method=\"POST\""));
        assert!(page.contains("action=\"/ui/download/start\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn arbitrary_hf_repo_files_include_size_fit_and_recommendation() {
        let models = [synthetic_model("First model")];
        let files = vec![
            ("model-Q8_0.gguf".to_string(), 2_097_152u64),
            ("model-Q4_K_M.gguf".to_string(), 1_048_576u64),
        ];
        let page = download_html(
            &AppSettings::default(),
            Some(16 * 1024 * 1024 * 1024),
            &models,
            "owner/model-GGUF",
            "",
            &files,
            &[],
            false,
            None,
            None,
            None,
            None,
            &[],
        );
        assert!(page.contains("model-Q4_K_M.gguf"));
        assert!(page.contains("1.0 MB"));
        assert!(page.contains("2.0 MB"));
        assert!(page.contains("fit-badge"));
        assert!(page.contains("Recommended"));
        assert!(page.contains("name=\"file\" value=\"model-Q4_K_M.gguf\""));
    }

    #[test]
    fn downloader_surfaces_visible_hf_search_and_quantization_choices() {
        let models = [synthetic_model("First model")];
        let page = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            false,
            None,
            None,
            None,
            None,
            &[],
        );
        assert!(page.contains("action=\"/ui/download/search\""));
        assert!(page.contains("name=\"q\""));
        assert!(page.contains("name=\"repo\""));
        assert!(page.contains("Q4_K_M") || page.contains("Other sizes"));
        assert!(page.contains("4-bit"));
        assert!(page.contains("1.0 KB"));
        assert!(
            page.find("action=\"/ui/download/search\"")
                .unwrap_or(usize::MAX)
                < page.find("<details").unwrap_or(usize::MAX)
        );
        assert!(!page.contains("<script"));
    }

    #[test]
    fn downloader_selected_model_and_escaping() {
        let name = "Fast & <Raw> \"Model\"".to_string();
        let mut model = synthetic_model(&name);
        model.repo = "owner/repo & <unsafe>".to_string();
        let models = [model];
        let page = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            false,
            None,
            None,
            None,
            Some(&name),
            &[],
        );
        assert!(page.contains("Fast &amp; &lt;Raw&gt; &quot;Model&quot;"));
        assert!(page.contains("owner/repo &amp; &lt;unsafe&gt;"));
        assert!(!page.contains("<Raw>"));
        assert!(!page.contains("owner/repo & <unsafe>"));
        assert!(page.contains("model=Fast%20%26%20%3CRaw%3E%20%22Model%22"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn downloader_empty_catalog_has_no_broken_action() {
        let page = download_html(
            &AppSettings::default(),
            None,
            &[],
            "",
            "",
            &[],
            &[],
            false,
            None,
            None,
            None,
            None,
            &[],
        );
        assert!(page.contains("No models"));
        assert!(!page.contains("action=\"/ui/download/start\""));
        assert!(page.contains("class=\"model-details\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn downloader_unknown_selection_falls_back_to_first_model() {
        let models = [
            synthetic_model("First model"),
            synthetic_model("Second model"),
        ];
        let page = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            false,
            None,
            None,
            None,
            Some("no-such"),
            &[],
        );
        let details = page
            .split("class=\"model-details\"")
            .nth(1)
            .expect("model details pane");
        assert!(details.contains("First model"));
        assert!(!details.contains(">Second model<"));
    }

    #[test]
    fn downloader_done_notice_does_not_claim_missing_index() {
        let models = [synthetic_model("First model")];
        let unindexed = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            true,
            None,
            None,
            None,
            None,
            &[],
        );
        assert!(!unindexed.contains("Downloaded. The model is now in your model picker."));

        let indexed = [downloads::DownloadedModel {
            name: "owner/model-GGUF / model.Q4_K_M.gguf".to_string(),
            repo: "owner/model-GGUF".to_string(),
            file: "model.Q4_K_M.gguf".to_string(),
            path: "/tmp/model.Q4_K_M.gguf".to_string(),
            size: 1024,
        }];
        let recorded = download_html(
            &AppSettings::default(),
            None,
            &models,
            "",
            "",
            &[],
            &[],
            true,
            Some("owner/model-GGUF"),
            Some("model.Q4_K_M.gguf"),
            None,
            None,
            &indexed,
        );
        assert!(recorded.contains("Downloaded. The model is now in your model picker."));
    }

    fn synthetic_loaded_model() -> models::LoadedModel {
        models::LoadedModel {
            name: "Qwen2.5 7B".to_string(),
            engine: "llama".to_string(),
            model_path: "/tmp/model.gguf".to_string(),
            port: 1245,
            started_at: "2026-11-28T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn topbar_start_button_submits_existing_model_form() {
        let page = server_control(&AppSettings::default(), None, "new");
        assert!(page.contains("Start server"));
        assert!(page.contains("form=\"model-form\""));
        assert!(!page.contains("action=\"/ui/model/unload\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn topbar_stop_button_posts_unload_when_model_loaded() {
        let loaded = synthetic_loaded_model();
        let page = server_control(&AppSettings::default(), Some(&loaded), "new");
        assert!(page.contains("Stop server"));
        assert!(page.contains("action=\"/ui/model/unload\""));
        assert!(page.contains("llama"));
        assert!(page.contains("1245"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn developer_details_show_endpoint_and_logs() {
        let mut settings = AppSettings::default();
        settings.server_port = 1234;
        let loaded = synthetic_loaded_model();
        let page = server_control(&settings, Some(&loaded), "new");
        assert!(page.contains("<details"));
        assert!(page.contains("Developer"));
        assert!(page.contains("http://127.0.0.1:1234/v1"));
        assert!(page.contains("Logs"));
        assert!(page.contains("Engine &amp; ports"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn messages_are_escaped_before_rendering() {
        let mut settings = AppSettings::default();
        settings.onboarded = true;
        let chat = fixture_chat("Escapes", vec![("user", "<img src=x onerror=alert(1)>")]);
        let page = chat_page_with(&settings, Some(&chat), &[], None);
        assert!(page.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!page.contains("<img src=x onerror=alert(1)>"));
    }

    #[test]
    fn chat_page_renders_the_sidebar_list_and_active_chat() {
        let settings = AppSettings::default();
        let chat = fixture_chat("Active chat", vec![("user", "Hi")]);
        let summaries = vec![chats::ChatSummary {
            id: chat.id.clone(),
            title: chat.title.clone(),
            updated_at: chat.updated_at.clone(),
            message_count: 1,
        }];
        let page = chat_page_with(&settings, Some(&chat), &summaries, None);
        assert!(page.contains("class=\"chat-list\""));
        assert!(page.contains("Active chat"));
        assert!(page.contains("aria-current=\"page\""));
        assert!(page.contains("action=\"/ui/chat/11111111-1111-4111-8111-111111111111\""));
        assert!(page.contains("Export JSON"));
        assert!(page.contains("Export Markdown"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn draft_page_has_no_chat_actions_and_posts_to_create() {
        let page = chat_page_with(&AppSettings::default(), None, &[], None);
        assert!(page.contains("What do you want to work on?"));
        assert!(page.contains("action=\"/ui/chat\""));
        assert!(!page.contains("Export JSON"));
        assert!(!page.contains("chat-actions"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn notice_is_rendered_once_and_escaped() {
        set_notice(NoticeKind::Error, "<bad> llama.cpp failed");
        let first = take_notice();
        assert!(first.is_some());
        let page = chat_page_with(&AppSettings::default(), None, &[], first);
        assert!(page.contains("&lt;bad&gt;"));
        assert!(page.contains("notice-error"));
        assert!(take_notice().is_none());
    }

    #[test]
    fn chat_form_renders_generation_values() {
        let mut chat = fixture_chat("Params", vec![]);
        chat.max_tokens = Some(2048);
        chat.temperature = Some(0.3);
        chat.stop = vec!["END".into()];
        let page = chat_page_with(&AppSettings::default(), Some(&chat), &[], None);
        assert!(page.contains("name=\"max_tokens\" value=\"2048\""));
        assert!(page.contains("name=\"temperature\" value=\"0.3\""));
        assert!(page.contains("name=\"stop\" value=\"END\""));
        assert!(page.contains("generation-settings"));
    }

    #[test]
    fn empty_state_escapes_an_untrusted_chat_id() {
        let mut chat = fixture_chat("Unsafe", vec![]);
        chat.id = "x\"><img src=x onerror=alert(1)>".to_string();
        let page = chat_page_with(&AppSettings::default(), Some(&chat), &[], None);
        assert!(
            !page.contains("<img src=x"),
            "untrusted id broke out of action"
        );
        assert!(page.contains("&lt;img src=x"));
    }

    #[tokio::test]
    async fn empty_model_completion_is_an_error() {
        let response = Response::new(axum::body::Body::from(
            r#"{"choices":[{"message":{"content":""}}]}"#,
        ));
        assert!(read_chat_response(response).await.is_err());
    }

    #[tokio::test]
    async fn non_json_model_completion_is_an_error() {
        let response = Response::new(axum::body::Body::from("upstream proxy said no"));
        assert!(read_chat_response(response).await.is_err());
    }

    #[test]
    fn notice_gets_its_own_full_width_composer_row() {
        assert!(CSS.contains(".composer-wrap > .notice"));
        assert!(CSS.contains("grid-column: 1 / -1"));
    }

    #[test]
    fn unavailable_model_explains_itself_visibly() {
        let view = models::ModelView {
            name: "Blocked".to_string(),
            path: "/tmp/blocked.gguf".to_string(),
            format: "gguf".to_string(),
            architecture: Some("inkling2_loop".to_string()),
            size: 1,
            size_human: "1 B".to_string(),
            weights_path: Some("/tmp/blocked.gguf".to_string()),
            runnable: false,
            reason: "llama.cpp b12359 does not support the 'inkling2_loop' architecture"
                .to_string(),
            loaded: false,
        };
        let html = model_cards(&[view]);
        assert!(html.contains("model-reason"));
        assert!(html.contains("inkling2_loop"));
        assert!(!html.contains("sr-only"));
    }
}
