//! File-backed conversation library.
//!
//! Every chat is one versioned JSON file named by UUID. User titles are never
//! used as file names. Writes are atomic so a crash cannot leave a half chat.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const SCHEMA_VERSION: u32 = 1;

static WRITE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub stop: Vec<String>,
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub message_count: usize,
}

#[derive(Debug, Clone, Copy)]
pub enum ExportFormat {
    Json,
    Markdown,
}

fn lock() -> MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is not set; cannot locate SimpleStudio data"))
}

pub fn chats_dir() -> Result<PathBuf> {
    Ok(home_dir()?
        .join("Library")
        .join("Application Support")
        .join("SimpleStudio")
        .join("chats"))
}

pub fn export_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join("Downloads").join("SimpleStudio"))
}

fn validate_id(id: &str) -> Result<()> {
    Uuid::parse_str(id).map(|_| ()).context("invalid chat id")
}

fn validate_title(title: &str) -> Result<String> {
    let title = title.trim();
    let len = title.chars().count();
    if len == 0 || len > 80 {
        return Err(anyhow!("chat title must be 1 to 80 characters"));
    }
    Ok(title.to_string())
}

fn validate_chat(chat: &mut Chat) -> Result<()> {
    if chat.schema_version != SCHEMA_VERSION {
        return Err(anyhow!(
            "unsupported chat schema version {}; expected {}",
            chat.schema_version,
            SCHEMA_VERSION
        ));
    }
    validate_id(&chat.id)?;
    chat.title = validate_title(&chat.title)?;
    if let Some(max_tokens) = chat.max_tokens {
        if !(1..=32768).contains(&max_tokens) {
            return Err(anyhow!("max_tokens must be between 1 and 32768"));
        }
    }
    if let Some(temperature) = chat.temperature {
        if !(0.0..=2.0).contains(&temperature) {
            return Err(anyhow!("temperature must be between 0 and 2"));
        }
    }
    if chat.stop.len() > 8 {
        return Err(anyhow!("at most 8 stop sequences are allowed"));
    }
    for stop in &chat.stop {
        if stop.is_empty() || stop.chars().count() > 64 {
            return Err(anyhow!("each stop sequence must be 1 to 64 characters"));
        }
    }
    Ok(())
}

fn set_private_mode(file: &File) -> Result<()> {
    #[cfg(unix)]
    {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = file;
    }
    Ok(())
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("json");
    let tmp = path.with_extension(format!("{extension}.{}.tmp", Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        set_private_mode(&file)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        if let Some(parent) = path.parent() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_chat(dir: &Path, chat: &mut Chat) -> Result<()> {
    validate_chat(chat)?;
    chat.updated_at = now();
    let bytes = serde_json::to_string_pretty(chat).context("serialize chat")?;
    write_bytes_atomic(&dir.join(format!("{}.json", chat.id)), bytes.as_bytes())
}

fn check_loaded_chat(chat: &mut Chat, expected_id: &str) -> Result<()> {
    validate_chat(chat)?;
    if chat.id != expected_id {
        return Err(anyhow!(
            "stored chat id '{}' does not match the file name '{expected_id}'",
            chat.id
        ));
    }
    Ok(())
}

fn read_chat(dir: &Path, id: &str) -> Result<Chat> {
    validate_id(id)?;
    let path = dir.join(format!("{id}.json"));
    let bytes = fs::read(&path).with_context(|| format!("read chat {}", path.display()))?;
    let mut chat: Chat = serde_json::from_slice(&bytes).context("parse chat JSON")?;
    check_loaded_chat(&mut chat, id)?;
    Ok(chat)
}

pub fn create_in(dir: &Path, title: Option<&str>) -> Result<Chat> {
    let _guard = lock();
    let ts = now();
    let mut chat = Chat {
        schema_version: SCHEMA_VERSION,
        id: Uuid::new_v4().to_string(),
        title: title.unwrap_or("New chat").to_string(),
        created_at: ts.clone(),
        updated_at: ts,
        max_tokens: Some(1024),
        temperature: Some(0.7),
        stop: Vec::new(),
        messages: Vec::new(),
    };
    write_chat(dir, &mut chat)?;
    Ok(chat)
}

pub fn list_in(dir: &Path) -> Result<Vec<ChatSummary>> {
    let _guard = lock();
    let mut summaries = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(summaries),
        Err(err) => return Err(err).context("read chat directory"),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        match fs::read(&path)
            .context("read chat")
            .and_then(|bytes| serde_json::from_slice::<Chat>(&bytes).context("parse chat"))
        {
            Ok(mut chat) => match check_loaded_chat(&mut chat, &stem) {
                Ok(()) => summaries.push(ChatSummary {
                    id: chat.id,
                    title: chat.title,
                    updated_at: chat.updated_at,
                    message_count: chat.messages.len(),
                }),
                Err(err) => {
                    crate::logs::push(
                        "chats",
                        format!("Skipping chat {}: {}", path.display(), err),
                    );
                }
            },
            Err(err) => {
                crate::logs::push(
                    "chats",
                    format!("Skipping chat {}: {}", path.display(), err),
                );
            }
        }
    }
    summaries.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(summaries)
}

pub fn load_in(dir: &Path, id: &str) -> Result<Chat> {
    let _guard = lock();
    read_chat(dir, id)
}

pub fn save_in(dir: &Path, chat: &mut Chat) -> Result<()> {
    let _guard = lock();
    write_chat(dir, chat)
}

pub fn delete_in(dir: &Path, id: &str) -> Result<()> {
    let _guard = lock();
    validate_id(id)?;
    fs::remove_file(dir.join(format!("{id}.json"))).context("delete chat")
}

pub fn rename_in(dir: &Path, id: &str, title: &str) -> Result<Chat> {
    let _guard = lock();
    let mut chat = read_chat(dir, id)?;
    chat.title = validate_title(title)?;
    write_chat(dir, &mut chat)?;
    Ok(chat)
}

pub fn derive_title(content: &str) -> String {
    let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(60).collect();
    if truncated.is_empty() {
        "New chat".to_string()
    } else {
        truncated
    }
}

fn safe_slug(title: &str) -> String {
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c.is_whitespace() {
                '-'
            } else {
                '\0'
            }
        })
        .filter(|c| *c != '\0')
        .collect();
    let slug: String = slug.chars().take(60).collect();
    if slug.is_empty() {
        "chat".to_string()
    } else {
        slug
    }
}

fn markdown(chat: &Chat) -> String {
    let mut out = format!("# {}\n\n", chat.title);
    for message in &chat.messages {
        let role = if message.role == "assistant" {
            "SimpleStudio"
        } else {
            "You"
        };
        out.push_str(&format!("**{role}:** {}\n\n", message.content));
    }
    out
}

pub fn create(title: Option<&str>) -> Result<Chat> {
    create_in(&chats_dir()?, title)
}

pub fn list() -> Result<Vec<ChatSummary>> {
    list_in(&chats_dir()?)
}

pub fn load(id: &str) -> Result<Chat> {
    load_in(&chats_dir()?, id)
}

pub fn save(chat: &mut Chat) -> Result<()> {
    save_in(&chats_dir()?, chat)
}

pub fn delete(id: &str) -> Result<()> {
    delete_in(&chats_dir()?, id)
}

pub fn rename(id: &str, title: &str) -> Result<Chat> {
    rename_in(&chats_dir()?, id, title)
}

pub fn export_to(dir: &Path, chat: &Chat, format: ExportFormat) -> Result<PathBuf> {
    let _guard = lock();
    validate_id(&chat.id)?;
    let extension = match format {
        ExportFormat::Json => "json",
        ExportFormat::Markdown => "md",
    };
    let short_id: String = chat.id.chars().take(8).collect();
    let name = format!("{}-{}.{}", safe_slug(&chat.title), short_id, extension);
    let path = dir.join(name);
    let bytes = match format {
        ExportFormat::Json => serde_json::to_string_pretty(chat).context("serialize chat")?,
        ExportFormat::Markdown => markdown(chat),
    };
    write_bytes_atomic(&path, bytes.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "simplestudio-chats-{}-{name}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create temp dir");
        path
    }

    fn now() -> String {
        "2026-12-01T00:00:00.000Z".to_string()
    }

    #[test]
    fn create_load_save_round_trips_schema_v1() {
        let dir = temp_dir("round-trip");
        let mut chat = create_in(&dir, None).unwrap();
        assert_eq!(chat.schema_version, SCHEMA_VERSION);
        assert_eq!(chat.title, "New chat");
        assert_eq!(chat.max_tokens, Some(1024));
        assert_eq!(chat.temperature, Some(0.7));
        chat.messages.push(ChatMessage {
            role: "user".into(),
            content: "Hello".into(),
            created_at: now(),
        });
        save_in(&dir, &mut chat).unwrap();
        let loaded = load_in(&dir, &chat.id).unwrap();
        assert_eq!(loaded.messages[0].content, "Hello");
        assert!(!dir.join(format!("{}.json.tmp", chat.id)).exists());
    }

    #[test]
    fn list_sorts_newest_first_and_skips_corrupt_files() {
        let dir = temp_dir("list");
        let mut a = create_in(&dir, Some("Older")).unwrap();
        let mut b = create_in(&dir, Some("Newer")).unwrap();
        a.updated_at = "2026-01-01T00:00:00.000Z".into();
        b.updated_at = "2026-02-01T00:00:00.000Z".into();
        save_in(&dir, &mut a).unwrap();
        save_in(&dir, &mut b).unwrap();
        std::fs::write(dir.join("broken.json"), "{not json").unwrap();
        let list = list_in(&dir).unwrap();
        assert_eq!(list[0].id, b.id);
        assert_eq!(list[1].id, a.id);
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn unknown_schema_and_invalid_titles_are_rejected() {
        let dir = temp_dir("reject");
        let mut chat = create_in(&dir, None).unwrap();
        assert!(rename_in(&dir, &chat.id, "").is_err());
        assert!(rename_in(&dir, &chat.id, &"x".repeat(81)).is_err());
        chat.schema_version = 2;
        let err = save_in(&dir, &mut chat).unwrap_err().to_string();
        assert!(err.contains("schema"));
    }

    #[test]
    fn invalid_save_preserves_the_existing_file() {
        let dir = temp_dir("preserve");
        let mut chat = create_in(&dir, Some("Keep me")).unwrap();
        save_in(&dir, &mut chat).unwrap();
        chat.title.clear();
        assert!(save_in(&dir, &mut chat).is_err());
        assert_eq!(load_in(&dir, &chat.id).unwrap().title, "Keep me");
    }

    #[test]
    fn export_writes_json_and_markdown_without_path_traversal() {
        let dir = temp_dir("export");
        let mut chat = create_in(&dir, Some("../../Bad: Name")).unwrap();
        chat.messages.push(ChatMessage {
            role: "user".into(),
            content: "Hi".into(),
            created_at: now(),
        });
        let json = export_to(&dir, &chat, ExportFormat::Json).unwrap();
        let md = export_to(&dir, &chat, ExportFormat::Markdown).unwrap();
        assert!(json.starts_with(&dir));
        assert!(json.to_string_lossy().ends_with(".json"));
        assert!(md.to_string_lossy().ends_with(".md"));
        assert!(!json.to_string_lossy().contains(".."));
        assert!(std::fs::read_to_string(md).unwrap().contains("Hi"));
    }

    #[test]
    fn delete_removes_the_chat_file() {
        let dir = temp_dir("delete");
        let chat = create_in(&dir, None).unwrap();
        let path = dir.join(format!("{}.json", chat.id));
        assert!(path.exists());
        delete_in(&dir, &chat.id).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn load_rejects_a_stored_id_that_does_not_match_the_file() {
        let dir = temp_dir("stored-id");
        let mut chat = create_in(&dir, Some("Real")).unwrap();
        let requested = chat.id.clone();
        let path = dir.join(format!("{requested}.json"));
        chat.id = Uuid::new_v4().to_string();
        std::fs::write(&path, serde_json::to_vec(&chat).unwrap()).unwrap();

        let err = load_in(&dir, &requested).unwrap_err().to_string();
        assert!(err.contains("does not match"), "{err}");
        assert!(list_in(&dir).unwrap().is_empty());
    }

    #[test]
    fn load_rejects_an_invalid_stored_id_and_list_skips_it() {
        let dir = temp_dir("stored-invalid");
        let mut chat = create_in(&dir, Some("Real")).unwrap();
        let requested = chat.id.clone();
        let path = dir.join(format!("{requested}.json"));
        chat.id = "not-a-uuid\"><script>".to_string();
        std::fs::write(&path, serde_json::to_vec(&chat).unwrap()).unwrap();

        assert!(load_in(&dir, &requested).is_err());
        assert!(list_in(&dir).unwrap().is_empty());
    }

    #[test]
    fn list_skips_a_file_with_an_invalid_title() {
        let dir = temp_dir("stored-title");
        let mut chat = create_in(&dir, Some("Real")).unwrap();
        chat.title = "x".repeat(81);
        let path = dir.join(format!("{}.json", chat.id));
        std::fs::write(&path, serde_json::to_vec(&chat).unwrap()).unwrap();

        assert!(list_in(&dir).unwrap().is_empty());
        assert!(load_in(&dir, &chat.id).is_err());
    }

    #[test]
    fn derive_title_collapses_whitespace_and_truncates() {
        let title = derive_title("  Hello   world\nagain  ");
        assert_eq!(title, "Hello world again");
        let long = derive_title(&"x".repeat(100));
        assert_eq!(long.chars().count(), 60);
        assert_eq!(derive_title("   "), "New chat");
    }
}
