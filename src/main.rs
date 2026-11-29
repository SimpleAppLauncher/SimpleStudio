use simple_studio::{api, backend, logs, settings::AppSettings, single_instance};
use tauri::Manager;

#[tauri::command]
fn get_settings() -> AppSettings {
    AppSettings::load()
}

#[tauri::command]
fn set_settings(new_settings: AppSettings) -> Result<(), String> {
    new_settings.save().map_err(|err| err.to_string())
}

#[tauri::command]
fn server_status() -> serde_json::Value {
    let current = AppSettings::load();
    let bound = api::server::bound_port();
    let port = if bound != 0 {
        bound
    } else {
        current.effective_port()
    };
    serde_json::json!({
        "running": bound != 0,
        "port": port,
        "host": current.host,
    })
}

/// Spawn llama-server for a GGUF model chosen by the UI.
#[tauri::command]
async fn start_llama(model_path: String) -> Result<(), String> {
    let mut settings = AppSettings::load();
    backend::manager::start(&model_path)
        .await
        .map_err(|err| err.to_string())?;
    settings.last_llama_model_path = Some(model_path);
    settings.save().map_err(|err| err.to_string())
}

/// Stop the tracked llama-server process.
#[tauri::command]
fn stop_llama() -> Result<(), String> {
    backend::manager::stop("llama").map_err(|err| err.to_string())
}

/// Spawn the MLX server for a model directory chosen by the UI.
#[tauri::command]
async fn start_mlx(model_path: String) -> Result<(), String> {
    let mut settings = AppSettings::load();
    backend::manager::start_mlx(&model_path)
        .await
        .map_err(|err| err.to_string())?;
    settings.last_mlx_model_path = Some(model_path);
    settings.save().map_err(|err| err.to_string())
}

/// Stop the tracked MLX server process.
#[tauri::command]
fn stop_mlx() -> Result<(), String> {
    backend::manager::stop("mlx").map_err(|err| err.to_string())
}

/// Only normal web links may leave the app; `file:`, `javascript:` and
/// `data:` URLs are rejected before they reach the OS handler.
fn validate_external_url(raw: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(raw).map_err(|err| format!("invalid URL: {err}"))?;
    match url.scheme() {
        "http" | "https" => Ok(url.to_string()),
        scheme => Err(format!("unsupported URL scheme: {scheme}")),
    }
}

/// Open a link in the user's browser instead of navigating the app webview.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    std::process::Command::new("open")
        .arg(url)
        .spawn()
        .map_err(|err| format!("could not open browser: {err}"))?;
    Ok(())
}

fn main() {
    // Refuse a second copy before it can reap the first copy's engine or bind
    // another API port. The lock is held until this process exits.
    let _instance = match single_instance::acquire_default() {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            eprintln!("SimpleStudio is already running; refusing to start a second copy");
            return;
        }
        Err(err) => {
            eprintln!("SimpleStudio could not take its single-instance lock: {err}");
            return;
        }
    };

    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            set_settings,
            server_status,
            start_llama,
            stop_llama,
            start_mlx,
            stop_mlx,
            open_url
        ])
        .setup(|app| {
            let settings = AppSettings::load();
            // Persist logs across crashes/force-quits. Best-effort: a failure
            // here must not stop the app from starting.
            if let Ok(dir) = AppSettings::data_dir() {
                if let Err(err) = logs::init_file_logging(dir.join("logs")) {
                    eprintln!("SimpleStudio file logging unavailable: {err}");
                }
            }
            // A force-quit cannot run our shutdown path; reap the engine the
            // previous run left behind before starting anything new.
            match backend::reap_orphans() {
                Ok(Some(pid)) => {
                    logs::push("app", format!("reaped orphan engine pid={pid}"));
                    println!("SimpleStudio reaped orphan engine pid {pid}");
                }
                Ok(None) => {}
                Err(err) => eprintln!("SimpleStudio orphan cleanup failed: {err}"),
            }
            logs::push("app", "SimpleStudio started");
            match api::server::start_background_server(&settings) {
                Ok(port) => {
                    println!("SimpleStudio UI listening on 127.0.0.1:{port}");
                    if let Some(window) = app.get_webview_window("main") {
                        match tauri::Url::parse(&format!("http://127.0.0.1:{port}/")) {
                            Ok(url) => {
                                if let Err(err) = window.navigate(url) {
                                    eprintln!("SimpleStudio could not open its local UI: {err}");
                                }
                            }
                            Err(err) => eprintln!("SimpleStudio built an invalid UI URL: {err}"),
                        }
                    }
                }
                Err(err) => eprintln!("SimpleStudio API failed to start: {err}"),
            }
            // Phase 7: auto-start the llama backend from settings when enabled.
            if settings.auto_start_llama {
                let settings = settings.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = backend::manager::start_from_settings(&settings).await {
                        eprintln!("SimpleStudio auto-start failed: {err}");
                    }
                });
            }
            if settings.auto_start_mlx {
                let settings = settings.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = backend::manager::start_mlx_from_settings(&settings).await {
                        eprintln!("SimpleStudio MLX auto-start failed: {err}");
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!());

    // Killing on the way out covers normal window-close shutdown.
    backend::manager::shutdown();
    backend::shutdown();
    app.expect("error while running SimpleStudio");
}

#[cfg(test)]
mod tests {
    #[test]
    fn external_links_are_limited_to_http_and_https() {
        assert!(super::validate_external_url("https://example.com/a").is_ok());
        assert!(super::validate_external_url("http://example.com").is_ok());
        for url in [
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "file:///etc/passwd",
            "not a url",
        ] {
            assert!(
                super::validate_external_url(url).is_err(),
                "{url} must not be opened externally"
            );
        }
    }
}
