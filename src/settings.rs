use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const APP_DIR: &str = "SimpleStudio";
/// Pre-rename directory; settings are migrated on first read.
const LEGACY_APP_DIR: &str = "LiteStudio";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    /// Legacy field kept for existing settings files / Tauri callers.
    pub port: u16,
    pub host: String,
    pub model_dirs: Vec<String>,
    pub server_running: bool,
    /// Port the axum API binds to (overridden by `SIMPLESTUDIO_PORT` when set).
    pub server_port: u16,
    /// Path to the `llama-server` binary. `None` means the llama backend is
    /// unavailable (nothing to spawn).
    pub llama_server_path: Option<String>,
    /// Port `llama-server` listens on (overridden by `SIMPLESTUDIO_LLAMA_PORT`).
    pub llama_port: u16,
    /// Value passed to `llama-server --threads` (4 suits macOS arm64).
    pub llama_threads: u32,
    /// Start the llama backend automatically when the app launches.
    pub auto_start_llama: bool,
    /// Model path the last successful llama start used; feeds auto-start.
    #[serde(default)]
    pub last_llama_model_path: Option<String>,
    /// Python executable that has `mlx-lm` installed. When unset, the app
    /// looks for `~/.simple-studio/mlx-venv/bin/python`.
    #[serde(default)]
    pub mlx_python_path: Option<String>,
    /// Port the MLX server listens on (overridden by `SIMPLESTUDIO_MLX_PORT`).
    pub mlx_port: u16,
    /// Start the MLX backend automatically when the app launches.
    pub auto_start_mlx: bool,
    /// Model directory the last successful MLX start used; feeds auto-start.
    #[serde(default)]
    pub last_mlx_model_path: Option<String>,
    /// `developer`, `nontechnical`, or `unset`. Chosen once during onboarding.
    #[serde(default = "default_user_kind")]
    pub user_kind: String,
    /// Whether the first-run setup has been completed or explicitly skipped.
    #[serde(default)]
    pub onboarded: bool,
}

fn default_user_kind() -> String {
    "unset".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "auto".to_string(),
            port: 1234,
            host: "127.0.0.1".to_string(),
            model_dirs: vec![
                "~/.lmstudio/models".to_string(),
                "~/.cache/lm-studio/models".to_string(),
            ],
            server_running: false,
            server_port: 1234,
            llama_server_path: None,
            llama_port: 1245,
            llama_threads: 4,
            auto_start_llama: false,
            last_llama_model_path: None,
            mlx_python_path: None,
            mlx_port: 1246,
            auto_start_mlx: false,
            last_mlx_model_path: None,
            user_kind: default_user_kind(),
            onboarded: false,
        }
    }
}

fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var("HOME").context("HOME is not set")?,
    ))
}

fn expand_home(value: &str, home: &Path) -> PathBuf {
    if value == "~" {
        return home.to_path_buf();
    }
    match value.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(value),
    }
}

/// Expand a user-configured path (`~`, `~/...`) without failing when HOME is
/// unavailable; an empty home simply leaves relative paths relative.
pub(crate) fn expand_user_path(value: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    expand_home(value, &home)
}

fn app_dir(home: &Path, name: &str) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join(name)
        .join("settings.json")
}

impl AppSettings {
    /// ~/Library/Application Support/SimpleStudio/settings.json
    pub fn path() -> Result<PathBuf> {
        Ok(Self::path_in(&home()?))
    }

    pub fn data_dir() -> Result<PathBuf> {
        Ok(home()?
            .join("Library")
            .join("Application Support")
            .join(APP_DIR))
    }

    fn path_in(home: &Path) -> PathBuf {
        app_dir(home, APP_DIR)
    }

    fn legacy_path_in(home: &Path) -> PathBuf {
        app_dir(home, LEGACY_APP_DIR)
    }

    /// Load settings, falling back to defaults on any read/parse problem.
    /// Reads the pre-rename LiteStudio directory when the new one is empty.
    pub fn load() -> Self {
        let home = match home() {
            Ok(home) => home,
            Err(_) => return Self::default(),
        };
        let mut settings = Self::load_paths(&Self::path_in(&home), &Self::legacy_path_in(&home));
        if settings.llama_server_path.is_none() {
            settings.llama_server_path = discover_llama_server(&home);
        }
        settings
    }

    fn load_paths(primary: &Path, legacy: &Path) -> Self {
        for path in [primary, legacy] {
            if let Ok(contents) = fs::read_to_string(path) {
                if let Ok(settings) = serde_json::from_str(&contents) {
                    return settings;
                }
            }
        }
        Self::default()
    }

    /// Persist settings as pretty JSON, creating the parent directory if needed.
    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = Self::path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_string_pretty(self)?;
        write_atomic(&path, &contents)?;
        Ok(())
    }

    /// Reject values that would make either server unusable. Empty paths are
    /// allowed: the user may configure the binary after first launch.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=65535).contains(&self.server_port),
            "server_port must be between 1 and 65535"
        );
        ensure!(
            (1..=65535).contains(&self.llama_port),
            "llama_port must be between 1 and 65535"
        );
        ensure!(
            (1..=65535).contains(&self.mlx_port),
            "mlx_port must be between 1 and 65535"
        );
        ensure!(
            self.server_port != self.llama_port,
            "server_port and llama_port must differ"
        );
        ensure!(
            self.server_port != self.mlx_port,
            "server_port and mlx_port must differ"
        );
        ensure!(
            self.llama_port != self.mlx_port,
            "llama_port and mlx_port must differ"
        );
        ensure!(
            (1..=256).contains(&self.llama_threads),
            "llama_threads must be between 1 and 256"
        );
        Ok(())
    }

    /// `SIMPLESTUDIO_PORT` wins when set and valid; otherwise the configured
    /// `server_port` (default 1234) is used.
    pub fn effective_port(&self) -> u16 {
        std::env::var("SIMPLESTUDIO_PORT")
            .ok()
            .and_then(|value| value.trim().parse::<u16>().ok())
            .filter(|port| *port != 0)
            .unwrap_or(self.server_port)
    }

    /// `SIMPLESTUDIO_LLAMA_PORT` wins when set and valid; otherwise the
    /// configured `llama_port` (default 1245) is used.
    pub fn effective_llama_port(&self) -> u16 {
        std::env::var("SIMPLESTUDIO_LLAMA_PORT")
            .ok()
            .and_then(|value| value.trim().parse::<u16>().ok())
            .filter(|port| *port != 0)
            .unwrap_or(self.llama_port)
    }

    /// `SIMPLESTUDIO_MLX_PORT` wins when set and valid; otherwise the
    /// configured `mlx_port` (default 1246) is used.
    pub fn effective_mlx_port(&self) -> u16 {
        std::env::var("SIMPLESTUDIO_MLX_PORT")
            .ok()
            .and_then(|value| value.trim().parse::<u16>().ok())
            .filter(|port| *port != 0)
            .unwrap_or(self.mlx_port)
    }

    /// Resolve the Python executable for the MLX backend.
    ///
    /// Order: `SIMPLESTUDIO_MLX_PYTHON`, the configured path, then the
    /// conventional app-managed virtualenv. Only existing files are returned.
    pub fn mlx_python(&self) -> Option<PathBuf> {
        let home = home().ok()?;
        self.mlx_python_in(&home)
    }

    fn mlx_python_in(&self, home: &Path) -> Option<PathBuf> {
        let candidates = [
            std::env::var("SIMPLESTUDIO_MLX_PYTHON").ok(),
            self.mlx_python_path.clone(),
        ];
        for candidate in candidates.into_iter().flatten() {
            let candidate = candidate.trim();
            if candidate.is_empty() {
                continue;
            }
            let path = expand_home(candidate, home);
            if path.is_file() {
                return Some(path);
            }
        }
        let default = home
            .join(".simple-studio")
            .join("mlx-venv")
            .join("bin")
            .join("python");
        default.is_file().then_some(default)
    }

    /// Overlay a partial JSON object onto the current settings, leaving
    /// unspecified fields untouched.
    pub fn merge(&mut self, patch: &Value) -> Result<()> {
        let patch = patch
            .as_object()
            .context("settings patch must be a JSON object")?;
        let mut current = serde_json::to_value(&*self).context("serialize settings")?;
        let current = current
            .as_object_mut()
            .expect("AppSettings serializes to an object");
        for (key, value) in patch {
            current.insert(key.clone(), value.clone());
        }
        let candidate: AppSettings = serde_json::from_value(Value::Object(current.clone()))
            .context("invalid settings values")?;
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }
}

/// Write a file via a same-directory temporary file and rename. On Unix the
/// file is created mode 0600: settings can contain executable paths.
fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let name = path
        .file_name()
        .context("settings path has no file name")?
        .to_string_lossy();
    let tmp = path.with_file_name(format!("{name}.tmp"));

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Find a usable `llama-server` without asking the user to configure one.
///
/// The app bundle ships its own copy under `Contents/Resources/llama`. A local
/// LM Studio install is also common, so we check its versioned folders before
/// falling back to Homebrew/system paths.
fn discover_llama_server(home: &Path) -> Option<String> {
    discover_llama_server_in(home, std::env::current_exe().ok().as_deref())
}

fn discover_llama_server_in(home: &Path, exe: Option<&Path>) -> Option<String> {
    if let Some(exe) = exe {
        if let Some(resources) = exe.parent().and_then(Path::parent) {
            let bundled = resources.join("Resources/llama/llama-server");
            if bundled.is_file() {
                return Some(bundled.display().to_string());
            }
        }
    }

    let direct = [
        home.join(".simple-studio/llama/llama-server"),
        PathBuf::from("/opt/homebrew/bin/llama-server"),
        PathBuf::from("/usr/local/bin/llama-server"),
    ];
    for candidate in direct {
        if candidate.is_file() {
            return Some(candidate.display().to_string());
        }
    }

    let lmstudio = home.join(".lmstudio/llama");
    let mut versions: Vec<PathBuf> = fs::read_dir(&lmstudio)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("llama-server"))
        .filter(|path| path.is_file())
        .collect();
    versions.sort();
    versions.pop().map(|path| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_preserves_unspecified_fields() {
        let mut settings = AppSettings::default();
        settings.theme = "dark".to_string();
        settings.server_port = 2048;
        settings
            .merge(&serde_json::json!({ "model_dirs": ["/tmp/models"] }))
            .unwrap();

        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.server_port, 2048);
        assert_eq!(settings.model_dirs, vec!["/tmp/models"]);
    }

    #[test]
    fn auto_start_defaults_off_and_last_model_unset() {
        let settings = AppSettings::default();
        assert!(!settings.auto_start_llama);
        assert!(settings.last_llama_model_path.is_none());
    }

    #[test]
    fn a_new_install_has_not_completed_onboarding() {
        let settings = AppSettings::default();
        assert!(!settings.onboarded);
        assert_eq!(settings.user_kind, "unset");
    }

    #[test]
    fn old_settings_files_gain_onboarding_defaults() {
        let settings: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(!settings.onboarded);
        assert_eq!(settings.user_kind, "unset");
    }

    #[test]
    fn bundled_llama_server_is_discovered_next_to_the_app_binary() {
        let home =
            std::env::temp_dir().join(format!("simplestudio-bundled-llama-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let app = home.join("SimpleStudio.app");
        let exe = app.join("Contents/MacOS/SimpleStudio");
        let server = app.join("Contents/Resources/llama/llama-server");
        fs::create_dir_all(server.parent().unwrap()).unwrap();
        fs::write(&server, b"#!/bin/sh\n").unwrap();

        let found = discover_llama_server_in(&home, Some(&exe));
        assert_eq!(found.as_deref(), Some(server.to_str().unwrap()));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn lm_studio_llama_server_is_discovered_from_the_home_directory() {
        let home = std::env::temp_dir().join(format!(
            "simplestudio-lmstudio-llama-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        let server = home.join(".lmstudio/llama/llama-b12359/llama-server");
        fs::create_dir_all(server.parent().unwrap()).unwrap();
        fs::write(&server, b"#!/bin/sh\n").unwrap();

        let found = discover_llama_server_in(&home, None);
        assert_eq!(found.as_deref(), Some(server.to_str().unwrap()));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn settings_path_uses_the_simple_studio_directory() {
        let path = AppSettings::path_in(Path::new("/Users/someone"));
        assert!(path.ends_with("Library/Application Support/SimpleStudio/settings.json"));
    }

    #[test]
    fn legacy_lite_studio_settings_are_migrated_on_read() {
        let dir = std::env::temp_dir().join(format!("simplestudio-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let legacy = dir.join("LiteStudio/settings.json");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();

        let mut old = AppSettings::default();
        old.llama_threads = 6;
        fs::write(&legacy, serde_json::to_string(&old).unwrap()).unwrap();

        let loaded = AppSettings::load_paths(&dir.join("SimpleStudio/settings.json"), &legacy);
        assert_eq!(loaded.llama_threads, 6, "legacy settings file must be read");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_unusable_ports_and_threads() {
        assert!(AppSettings::default().validate().is_ok());

        let mut same_ports = AppSettings::default();
        same_ports.llama_port = same_ports.server_port;
        assert!(
            same_ports.validate().is_err(),
            "API and llama ports must differ"
        );

        let mut zero_server = AppSettings::default();
        zero_server.server_port = 0;
        assert!(zero_server.validate().is_err());

        let mut zero_llama = AppSettings::default();
        zero_llama.llama_port = 0;
        assert!(zero_llama.validate().is_err());

        let mut zero_threads = AppSettings::default();
        zero_threads.llama_threads = 0;
        assert!(zero_threads.validate().is_err());

        let mut many_threads = AppSettings::default();
        many_threads.llama_threads = 4096;
        assert!(many_threads.validate().is_err());

        let mut zero_mlx = AppSettings::default();
        zero_mlx.mlx_port = 0;
        assert!(zero_mlx.validate().is_err());

        let mut mlx_collides = AppSettings::default();
        mlx_collides.mlx_port = mlx_collides.llama_port;
        assert!(
            mlx_collides.validate().is_err(),
            "llama and MLX ports must differ"
        );
    }

    #[test]
    fn mlx_python_prefers_configured_path_and_detects_the_managed_venv() {
        let home =
            std::env::temp_dir().join(format!("simplestudio-mlx-python-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let configured = home.join("custom-python");
        fs::create_dir_all(&home).unwrap();
        fs::write(&configured, b"#!/bin/sh\n").unwrap();

        let mut settings = AppSettings::default();
        settings.mlx_python_path = Some("~/custom-python".to_string());
        assert_eq!(settings.mlx_python_in(&home), Some(configured.clone()));

        // Missing configured path falls back to the conventional venv.
        settings.mlx_python_path = Some("~/missing".to_string());
        assert_eq!(settings.mlx_python_in(&home), None);
        let managed = home.join(".simple-studio/mlx-venv/bin/python");
        fs::create_dir_all(managed.parent().unwrap()).unwrap();
        fs::write(&managed, b"#!/bin/sh\n").unwrap();
        assert_eq!(settings.mlx_python_in(&home), Some(managed));

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn merge_rejects_invalid_values_and_keeps_old_ones() {
        let mut settings = AppSettings::default();
        settings.llama_threads = 8;

        assert!(settings
            .merge(&serde_json::json!({ "llama_threads": 0 }))
            .is_err());
        assert_eq!(settings.llama_threads, 8, "failed merge must not mutate");
    }

    #[test]
    fn settings_are_written_privately_and_without_a_temporary_leftover() {
        let dir =
            std::env::temp_dir().join(format!("simplestudio-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");

        write_atomic(&path, "{\"theme\":\"dark\"}").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"theme\":\"dark\"}");
        assert!(
            !dir.join("settings.json.tmp").exists(),
            "temp file must be renamed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "settings may contain sensitive paths");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
