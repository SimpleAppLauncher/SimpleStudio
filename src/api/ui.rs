//! Server-rendered, no-JavaScript UI.
//!
//! Tauri hosts the window; every interaction is an HTML form submitted to this
//! axum server. The browser navigates and the next page is rendered in Rust.

use axum::{
    body::to_bytes,
    extract::{Form, Query},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

use crate::{backend, catalog, downloads, models, settings::AppSettings};

const CSS: &str = include_str!("ui.css");

#[derive(Clone, Debug)]
struct ChatLine {
    role: String,
    content: String,
}

fn chat_history() -> &'static Mutex<Vec<ChatLine>> {
    static HISTORY: OnceLock<Mutex<Vec<ChatLine>>> = OnceLock::new();
    HISTORY.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn router() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/ui/app.css", get(css))
        .route("/ui/onboarding", post(onboarding))
        .route("/ui/new-chat", post(new_chat))
        .route("/ui/chat", post(send_chat))
        .route("/ui/model/load", post(load_model))
        .route("/ui/model/unload", post(unload_model))
        .route("/ui/download", get(download_page))
        .route("/ui/download/search", post(download_search))
        .route("/ui/download/start", post(download_start))
        .route("/ui/settings", get(settings_page).post(save_settings))
        .route("/ui/logs", get(logs_page))
}

async fn index() -> Html<String> {
    let settings = AppSettings::load();
    if settings.onboarded {
        Html(chat_page(&settings))
    } else {
        Html(onboarding_page())
    }
}

async fn css() -> Response {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], CSS).into_response()
}

#[derive(Debug, Deserialize)]
struct OnboardingForm {
    kind: Option<String>,
}

async fn onboarding(Form(form): Form<OnboardingForm>) -> Redirect {
    let mut settings = AppSettings::load();
    settings.user_kind = match form.kind.as_deref() {
        Some("developer") => "developer",
        Some("nontechnical") => "nontechnical",
        _ => "unset",
    }
    .to_string();
    settings.onboarded = true;
    let _ = settings.save();
    Redirect::to("/")
}

async fn new_chat() -> Redirect {
    chat_history()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clear();
    Redirect::to("/")
}

#[derive(Debug, Deserialize)]
struct DownloadQuery {
    repo: Option<String>,
    q: Option<String>,
    done: Option<String>,
    error: Option<String>,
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
        match downloads::repo_files(repo).await {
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
    Html(download_html(
        &AppSettings::load(),
        memory,
        &catalog_models,
        query.repo.as_deref().unwrap_or(""),
        query.q.as_deref().unwrap_or(""),
        &files,
        &results,
        query.done.is_some(),
        error.as_deref(),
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
        return Redirect::to(&format!("/ui/download?repo={}", encode_component(repo)));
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
            "/ui/download?done={}",
            encode_component(&model.name)
        )),
        Err(err) => Redirect::to(&format!(
            "/ui/download?error={}",
            encode_component(&err.to_string())
        )),
    }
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

#[derive(Debug, Deserialize)]
struct ChatForm {
    message: String,
}

async fn send_chat(Form(form): Form<ChatForm>) -> Redirect {
    let message = form.message.trim().to_string();
    if message.is_empty() {
        return Redirect::to("/");
    }

    {
        let mut history = chat_history().lock().unwrap_or_else(|err| err.into_inner());
        history.push(ChatLine {
            role: "user".to_string(),
            content: message,
        });
    }

    let reply = match models::loaded_model() {
        Some(model) => {
            let messages: Vec<Value> = chat_history()
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .iter()
                .map(|line| json!({ "role": line.role, "content": line.content }))
                .collect();
            let body = json!({
                "model": model.name,
                "messages": messages,
                "stream": false,
            });
            match backend::try_proxy(&body).await {
                Some(response) => read_chat_response(response).await,
                None => "The model stopped responding. Load it again and retry.".to_string(),
            }
        }
        None => "No model is loaded yet. Choose a model above, press Load, then send your message."
            .to_string(),
    };

    chat_history()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(ChatLine {
            role: "assistant".to_string(),
            content: reply,
        });
    Redirect::to("/")
}

async fn read_chat_response(response: Response) -> String {
    let status = response.status();
    let bytes = match to_bytes(response.into_body(), 16 * 1024 * 1024).await {
        Ok(bytes) => bytes,
        Err(err) => return format!("Could not read the model response: {err}"),
    };
    let text = String::from_utf8_lossy(&bytes).to_string();

    if !status.is_success() {
        let short: String = text.chars().take(800).collect();
        return format!("The model returned an error ({status}): {short}");
    }

    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => value["choices"][0]["message"]["content"]
            .as_str()
            .or_else(|| value["choices"][0]["text"].as_str())
            .filter(|text| !text.trim().is_empty())
            .unwrap_or("The model returned an empty response.")
            .to_string(),
        Err(_) => text,
    }
}

#[derive(Debug, Deserialize)]
struct ModelForm {
    name: String,
}

async fn load_model(Form(form): Form<ModelForm>) -> Redirect {
    let Some(view) = models::find_model(&form.name) else {
        return Redirect::to("/");
    };
    if !view.runnable {
        return Redirect::to("/");
    }
    let Some(weights) = view.weights_path.clone() else {
        return Redirect::to("/");
    };
    if backend::manager::start_model(&view.format, &weights)
        .await
        .is_ok()
    {
        let mut settings = AppSettings::load();
        if view.format == "mlx" {
            settings.last_mlx_model_path = Some(weights);
        } else {
            settings.last_llama_model_path = Some(weights);
        }
        let _ = settings.save();
    }
    Redirect::to("/")
}

async fn unload_model() -> Redirect {
    if let Some(loaded) = models::loaded_model() {
        let _ = backend::manager::stop(&loaded.engine);
    }
    Redirect::to("/")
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
<main class="onboarding-card">
  <p class="eyebrow">SimpleStudio</p>
  <h1>Private AI, without the cloud.</h1>
  <p class="lede">Run a language model on your Mac. Your prompts and files stay on this machine.</p>
  <form method="post" action="/ui/onboarding" class="onboarding-form">
    <fieldset>
      <legend>How should we set things up?</legend>
      <label class="choice">
        <input type="radio" name="kind" value="nontechnical" checked>
        <span><strong>I'm new to local AI</strong><small>Plain-language labels, safe defaults, fewer knobs.</small></span>
      </label>
      <label class="choice">
        <input type="radio" name="kind" value="developer">
        <span><strong>I'm a developer</strong><small>Show ports, paths, engine details, and logs sooner.</small></span>
      </label>
    </fieldset>
    <button class="button primary wide" type="submit">Continue</button>
    <button class="link-button" type="submit" name="kind" value="skip">Skip for now</button>
  </form>
  <p class="fineprint">You can change this later in Settings. No account, no telemetry.</p>
</main>
</body>
</html>"#
    )
}

fn theme_class(settings: &AppSettings) -> &'static str {
    match settings.theme.as_str() {
        "dark" => " theme-dark",
        "light" => " theme-light",
        _ => "",
    }
}

fn chat_page(settings: &AppSettings) -> String {
    let views = models::model_views();
    let loaded = models::loaded_model();
    let model_options = if views.is_empty() {
        "<option value=\"\">No models found yet</option>".to_string()
    } else {
        views
            .iter()
            .map(|view| {
                let disabled = if view.runnable { "" } else { " disabled" };
                let label = if view.runnable {
                    format!("{} · {}", view.name, view.size_human)
                } else {
                    format!("{} · unavailable", view.name)
                };
                format!(
                    "<option value=\"{}\"{}>{}</option>",
                    escape_html(&view.name),
                    disabled,
                    escape_html(&label)
                )
            })
            .collect::<String>()
    };

    let loaded_block = match &loaded {
        Some(model) => format!(
            r#"<div class="loaded-model">
  <span class="status-dot"></span>
  <span><strong>{}</strong><small>{} · port {}</small></span>
  <form method="post" action="/ui/model/unload"><button class="button ghost small" type="submit">Stop</button></form>
</div>"#,
            escape_html(&model.name),
            escape_html(&model.engine),
            model.port
        ),
        None => r#"<div class="loaded-model empty">
  <span class="status-dot idle"></span>
  <span><strong>No model loaded</strong><small>Pick one below, then press Load.</small></span>
</div>"#
            .to_string(),
    };

    let messages = chat_history()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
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
                r#"<article class="message {role}">
  <p class="message-who">{who}</p>
  <div class="message-body">{body}</div>
</article>"#,
                role = role,
                who = who,
                body = render_text(&line.content)
            )
        })
        .collect::<String>();

    let empty_state = if messages.is_empty() {
        r#"<section class="empty-state">
  <h1>What do you want to work on?</h1>
  <p>Ask a question, draft something, or paste text you want help with. Everything stays on this Mac.</p>
  <div class="suggestions">
    <form method="post" action="/ui/chat" class="suggestion-form"><input type="hidden" name="message" value="Summarize this document: "><button class="suggestion" type="submit">Summarize a document</button></form>
    <form method="post" action="/ui/chat" class="suggestion-form"><input type="hidden" name="message" value="Explain this code: "><button class="suggestion" type="submit">Explain this code</button></form>
    <form method="post" action="/ui/chat" class="suggestion-form"><input type="hidden" name="message" value="Draft an email about "><button class="suggestion" type="submit">Draft an email</button></form>
  </div>
</section>"#
            .to_string()
    } else {
        String::new()
    };
    let empty_class = if messages.is_empty() { " empty" } else { "" };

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
<title>SimpleStudio</title>
<link rel="stylesheet" href="/ui/app.css">
</head>
<body class="app-body {theme_class}">
<div class="app-shell">
  <aside class="sidebar">
    <div class="brand"><span>SimpleStudio</span></div>
    <form method="post" action="/ui/new-chat" class="new-chat-form">
      <button class="new-chat" type="submit">＋ New chat</button>
    </form>
    <nav class="side-nav" aria-label="Workspace">
      <span class="side-label">Workspace</span>
      <a class="side-link active" href="/">Chat</a>
      <a class="side-link" href="/ui/download">Model downloader</a>
    </nav>
    <div class="side-spacer"></div>
    <div class="side-links">{developer_note}</div>
  </aside>

  <main class="workspace">
    <header class="topbar">
      <div>
        <p class="eyebrow">Local workspace</p>
        <h1 class="topbar-title">Chat</h1>
      </div>
      <div class="topbar-actions">
        {loaded_block}
      </div>
    </header>

    <section class="content">
      <div class="chat-column{empty_class}">
        {empty_state}
        <div class="messages" aria-live="polite">{messages}</div>
      </div>
      <aside class="inspector">
        <p class="eyebrow">Model</p>
        <form method="post" action="/ui/model/load" class="model-form">
          <label class="field">
            <span>Choose a model</span>
            <select name="name">{model_options}</select>
          </label>
          <button class="button primary" type="submit">Load model</button>
        </form>
        <a class="side-link download-link" href="/ui/download">Get more models →</a>
      </aside>
    </section>

    <div class="composer-wrap">
      <form method="post" action="/ui/chat" class="composer">
        <label class="sr-only" for="message">Message</label>
        <textarea id="message" name="message" rows="2" placeholder="Ask anything…" required></textarea>
        <div class="composer-row">
          <button class="button primary" type="submit">Send</button>
        </div>
      </form>
    </div>
  </main>
</div>
</body>
</html>"#,
        developer_note = developer_note,
        loaded_block = loaded_block,
        empty_state = empty_state,
        empty_class = empty_class,
        messages = messages,
        model_options = model_options,
        theme_class = theme_class(settings),
    )
}

fn download_html(
    settings: &AppSettings,
    memory: Option<u64>,
    catalog_models: &[catalog::CatalogModel],
    repo: &str,
    query: &str,
    files: &[String],
    results: &[String],
    done: bool,
    error: Option<&str>,
) -> String {
    let result_rows = results
        .iter()
        .map(|name| {
            format!(
                r#"<form method="post" action="/ui/download/search" class="result-row">
  <input type="hidden" name="repo" value="{}">
  <button class="result" type="submit"><span>{}</span><small>View GGUF files →</small></button>
</form>"#,
                escape_html(name),
                escape_html(name)
            )
        })
        .collect::<String>();

    let file_rows = files
        .iter()
        .map(|name| {
            format!(
                r#"<form method="post" action="/ui/download/start" class="result-row">
  <input type="hidden" name="repo" value="{}">
  <input type="hidden" name="file" value="{}">
  <button class="result download-result" type="submit"><span>{}</span><small>Download</small></button>
</form>"#,
                escape_html(repo),
                escape_html(name),
                escape_html(name)
            )
        })
        .collect::<String>();

    let model_cards = catalog_models
        .iter()
        .map(|model| {
            let alternatives = model
                .alternatives
                .iter()
                .filter(|(name, size)| name != &model.file && *size > 0)
                .map(|(name, size)| {
                    format!(
                        r#"<form method="post" action="/ui/download/start" class="quant-row">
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
            format!(
                r#"<article class="model-card">
  <div class="model-card-head">
    <div>
      <h2>{name}</h2>
      <p class="model-meta">{params} parameters · {file} · {size}</p>
    </div>
    <span class="fit-badge {fit_class}">{fit_label}</span>
  </div>
  <p class="model-blurb">{blurb}</p>
  <div class="model-actions">
    <form method="post" action="/ui/download/start">
      <input type="hidden" name="repo" value="{repo}">
      <input type="hidden" name="file" value="{file}">
      <button class="button primary" type="submit">Download · {size}</button>
    </form>
    {alternatives_block}
  </div>
</article>"#,
                name = escape_html(&model.name),
                params = escape_html(&model.params),
                file = escape_html(&model.file),
                size = catalog::size_label(model.size),
                fit_class = model.fit.class(),
                fit_label = model.fit.label(),
                blurb = escape_html(&model.blurb),
                repo = escape_html(&model.repo),
                alternatives_block = alternatives_block,
            )
        })
        .collect::<String>();

    let downloaded = downloads::list()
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
        format!("<p class=\"error-text\">{}</p>", escape_html(error))
    } else if done {
        "<p class=\"success-text\">Downloaded. The model is now in your model picker.</p>"
            .to_string()
    } else {
        String::new()
    };

    let result_block = if !result_rows.is_empty() {
        format!(
            "<section class=\"download-section\"><h2>Search results</h2>{result_rows}</section>"
        )
    } else {
        String::new()
    };
    let file_block = if !file_rows.is_empty() {
        format!(
            "<section class=\"download-section\"><h2>GGUF files in {}</h2>{file_rows}</section>",
            escape_html(repo)
        )
    } else {
        String::new()
    };
    let downloaded_block = if downloaded.is_empty() {
        "<p class=\"hint\">Nothing downloaded yet. Pick a model above.</p>".to_string()
    } else {
        format!("<ul class=\"downloaded-list\">{downloaded}</ul>")
    };
    let catalog_block = if model_cards.is_empty() {
        "<p class=\"error-text\">Could not reach Hugging Face. Check your connection and reload.</p>"
            .to_string()
    } else {
        model_cards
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
<body class="page-body{theme_class}">
<main class="page wide-page">
  <a class="back-link" href="/">← Back to chat</a>
  <p class="eyebrow">Model library</p>
  <h1>Models for this Mac</h1>
  <p class="lede">{memory_label} · sorted by how well each one fits. Download one, then load it from the chat screen.</p>
  {notice}
  <section class="model-list">{catalog_block}</section>
  <section class="download-section">
    <h2>Downloaded models</h2>
    {downloaded_block}
  </section>
  <details class="search-details">
    <summary>Search all of Hugging Face</summary>
    <p class="hint">Advanced: find another GGUF repository by name or paste its id.</p>
    <section class="panel download-panel">
      <form method="post" action="/ui/download/search" class="download-form">
        <label class="field wide"><span>Search Hugging Face</span><input name="q" value="{query}" placeholder="e.g. Qwen2.5 3B GGUF"></label>
        <button class="button primary" type="submit">Search</button>
      </form>
      <form method="post" action="/ui/download/search" class="download-form">
        <label class="field wide"><span>Or paste a repository id</span><input name="repo" value="{repo}" placeholder="owner/model-GGUF"></label>
        <button class="button" type="submit">Open repository</button>
      </form>
    </section>
    {result_block}
    {file_block}
  </details>
</main>
</body>
</html>"#,
        theme_class = theme_class(settings),
        memory_label = catalog::memory_label(memory),
        notice = notice,
        catalog_block = catalog_block,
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
<main class="page">
  <a class="back-link" href="/">← Back to chat</a>
  <p class="eyebrow">SimpleStudio</p>
  <h1>Settings</h1>
  <p class="lede">Paths and ports. Most people can leave these alone.</p>
  <form method="post" action="/ui/settings" class="panel settings-form">
    <div class="form-grid">
      <label class="field"><span>Theme</span>
        <select name="theme">
          <option value="auto" {auto}>System</option>
          <option value="light" {light}>Light</option>
          <option value="dark" {dark}>Dark</option>
        </select>
      </label>
      <label class="field"><span>I am a</span>
        <select name="user_kind">
          <option value="nontechnical" {nontechnical}>Non-technical Mac user</option>
          <option value="developer" {developer}>Developer</option>
          <option value="unset" {unset}>Prefer not to say</option>
        </select>
      </label>
      <label class="field"><span>API port</span><input name="server_port" value="{server_port}" inputmode="numeric"></label>
      <label class="field"><span>llama.cpp port</span><input name="llama_port" value="{llama_port}" inputmode="numeric"></label>
      <label class="field"><span>MLX port</span><input name="mlx_port" value="{mlx_port}" inputmode="numeric"></label>
      <label class="field"><span>llama.cpp threads</span><input name="llama_threads" value="{threads}" inputmode="numeric"></label>
      <label class="field wide"><span>llama-server path</span><input name="llama_server_path" value="{llama_path}" placeholder="/path/to/llama-server"></label>
      <label class="field wide"><span>MLX Python path</span><input name="mlx_python_path" value="{mlx_path}" placeholder="Optional"></label>
    </div>
    <label class="check"><input type="checkbox" name="auto_start_llama" value="on" {auto_llama}> Start llama.cpp when SimpleStudio opens</label>
    <label class="check"><input type="checkbox" name="auto_start_mlx" value="on" {auto_mlx}> Start MLX when SimpleStudio opens</label>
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
        nontechnical = selected(&settings.user_kind, "nontechnical"),
        developer = selected(&settings.user_kind, "developer"),
        unset = selected(&settings.user_kind, "unset"),
        server_port = settings.server_port,
        llama_port = settings.llama_port,
        mlx_port = settings.mlx_port,
        threads = settings.llama_threads,
        llama_path = escape_html(settings.llama_server_path.as_deref().unwrap_or("")),
        mlx_path = escape_html(settings.mlx_python_path.as_deref().unwrap_or("")),
        auto_llama = checked(settings.auto_start_llama),
        auto_mlx = checked(settings.auto_start_mlx),
        theme_class = theme_class(settings),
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
        "<p class=\"hint\">No log lines yet.</p>".to_string()
    } else {
        format!("<div class=\"logs\">{lines}</div>")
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
<main class="page wide-page">
  <a class="back-link" href="/">← Back to chat</a>
  <p class="eyebrow">Diagnostics</p>
  <h1>Logs</h1>
  <p class="lede">Recent app and engine output. Newest last.</p>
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
<body class="page-body"><main class="page"><a class="back-link" href="/ui/settings">← Back to settings</a><h1>That did not save</h1><p class="error-text">{}</p></main></body>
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

    #[test]
    fn html_escaping_blocks_markup_and_attribute_breakout() {
        let escaped = escape_html(r#"<script>alert("x")</script> & 'quoted'"#);
        assert_eq!(
            escaped,
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;quoted&#39;"
        );
    }

    #[test]
    fn a_fresh_install_sees_onboarding() {
        let page = onboarding_page();
        assert!(page.contains("How should we set things up?"));
        assert!(page.contains("action=\"/ui/onboarding\""));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn the_chat_page_has_no_scripts_and_uses_forms() {
        let mut settings = AppSettings::default();
        settings.onboarded = true;
        settings.user_kind = "developer".to_string();
        let page = chat_page(&settings);
        assert!(page.contains("action=\"/ui/chat\""));
        assert!(page.contains("action=\"/ui/model/load\""));
        assert!(page.contains("Engine &amp; ports"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn messages_are_escaped_before_rendering() {
        chat_history()
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
        chat_history()
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(ChatLine {
                role: "user".to_string(),
                content: "<img src=x onerror=alert(1)>".to_string(),
            });
        let mut settings = AppSettings::default();
        settings.onboarded = true;
        let page = chat_page(&settings);
        assert!(page.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!page.contains("<img src=x onerror=alert(1)>"));
        chat_history()
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
    }
}
