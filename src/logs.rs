//! In-memory log ring buffer.
//!
//! `llama-server` writes useful diagnostics (model load, slot errors, crashes)
//! to stdout/stderr. The app pipes both into this buffer so the UI can show
//! them without writing log files or leaking child output to the terminal.

use serde::Serialize;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const CAPACITY: usize = 800;

/// Name of the active on-disk log file inside the logging directory.
const LOG_FILE_NAME: &str = "simplestudio.log";
/// Rotate when the active file exceeds 5 MiB.
const ROTATE_AT_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub ts: String,
    /// `app` or `llama`.
    pub source: String,
    pub line: String,
}

fn buffer() -> &'static Mutex<VecDeque<LogLine>> {
    static LINES: OnceLock<Mutex<VecDeque<LogLine>>> = OnceLock::new();
    LINES.get_or_init(|| Mutex::new(VecDeque::with_capacity(CAPACITY)))
}

pub fn push(source: &str, line: impl Into<String>) {
    let line = line.into();
    let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    {
        let entry = LogLine {
            ts: ts.clone(),
            source: source.to_string(),
            line: line.clone(),
        };
        let mut lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
        if lines.len() == CAPACITY {
            lines.pop_front();
        }
        lines.push_back(entry);
    }
    // Disk is strictly best-effort: it must never panic or affect the
    // in-memory buffer above.
    if let Some(sink) = sink_cell().get() {
        let sink = sink.lock().unwrap_or_else(|err| err.into_inner());
        let rendered = format!("{} {} {}\n", ts, sanitize(source), sanitize(&line));
        let _ = append_and_rotate(&sink.path, rendered.as_bytes(), ROTATE_AT_BYTES);
    }
}

/// A global on-disk sink. One line per push, RFC3339 UTC timestamp first.
struct FileSink {
    path: PathBuf,
}

fn sink_cell() -> &'static OnceLock<Mutex<FileSink>> {
    static SINK: OnceLock<Mutex<FileSink>> = OnceLock::new();
    &SINK
}

/// Create `dir`, open/create `simplestudio.log` in append mode inside it, and
/// install it as the global on-disk sink for `push`. Calling this twice does
/// not panic; a second call returns `Ok(())` without replacing the sink.
pub fn init_file_logging(dir: PathBuf) -> std::io::Result<()> {
    let cell = sink_cell();
    if cell.get().is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(LOG_FILE_NAME);
    // Open in append mode to surface errors and create the file; appends
    // reopen per write so rotation can safely rename the active file.
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let _ = cell.set(Mutex::new(FileSink { path }));
    Ok(())
}

/// Append `bytes`, then rotate if the active file exceeds `max_bytes`.
/// Serialized by the caller; failures are returned, never panic.
fn append_and_rotate(path: &Path, bytes: &[u8], max_bytes: u64) -> std::io::Result<()> {
    {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        file.write_all(bytes)?;
    } // close before any rename
    rotate_if_needed(path, max_bytes)?;
    Ok(())
}

/// If `path` exceeds `max_bytes`, rotate it. Returns whether rotation ran.
fn rotate_if_needed(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    let len = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    if len <= max_bytes {
        return Ok(false);
    }
    rotate(path)?;
    Ok(true)
}

/// `active` -> `.1`, `.1` -> `.2`, delete oldest; keep at most 3 files total
/// (active + `.1` + `.2`). A fresh empty active file is recreated.
fn rotate(path: &Path) -> std::io::Result<()> {
    let dot1 = with_suffix(path, ".1");
    let dot2 = with_suffix(path, ".2");
    match std::fs::remove_file(&dot2) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    match std::fs::rename(&dot1, &dot2) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    match std::fs::rename(path, &dot1) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// One pushed line stays one disk line.
fn sanitize(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// Newest `limit` lines, oldest first (the order a terminal would show).
pub fn tail(limit: usize) -> Vec<LogLine> {
    let lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
    let skip = lines.len().saturating_sub(limit);
    lines.iter().skip(skip).cloned().collect()
}

/// Newest lines from one source, capped at `limit`, oldest first.
pub fn tail_source(source: &str, limit: usize) -> Vec<LogLine> {
    let lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
    let mut matching = lines
        .iter()
        .filter(|line| line.source == source)
        .rev()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>();
    matching.reverse();
    matching
}

/// Newest lines from one source at or after `since`, capped at `limit`.
/// `since` is an RFC3339 timestamp; timestamps sort lexicographically.
pub fn tail_source_since(source: &str, since: &str, limit: usize) -> Vec<LogLine> {
    let lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
    let mut matching = lines
        .iter()
        .filter(|line| line.source == source && line.ts.as_str() >= since)
        .rev()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>();
    matching.reverse();
    matching
}

pub fn len() -> usize {
    buffer().lock().unwrap_or_else(|err| err.into_inner()).len()
}

/// Drain a child's pipe line by line on a background thread. Returns the
/// thread handle so tests can join it.
pub fn spawn_reader<R>(source: &'static str, reader: R) -> std::thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    std::thread::Builder::new()
        .name(format!("{source}-log"))
        .spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                push(source, line);
            }
        })
        .expect("spawn log reader thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The log buffer and file sink are process-global, so tests that assert
    /// on their contents must not run concurrently.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
    }

    #[test]
    fn tail_source_filters_by_source_and_limit() {
        let _guard = test_guard();
        push("filter-test-a", "a-1");
        push("filter-test-b", "b-1");
        push("filter-test-a", "a-2");
        push("filter-test-b", "b-2");
        push("filter-test-a", "a-3");
        let only_a = tail_source("filter-test-a", 2);
        assert_eq!(only_a.len(), 2);
        assert!(only_a.iter().all(|line| line.source == "filter-test-a"));
        assert_eq!(only_a[0].line, "a-2");
        assert_eq!(only_a[1].line, "a-3");
        assert!(tail_source("filter-test-never", 5).is_empty());
    }

    #[test]
    fn tail_source_since_skips_output_from_a_previous_run() {
        let _guard = test_guard();
        push("since-test", "old-line");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let since = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        std::thread::sleep(std::time::Duration::from_millis(5));
        push("since-test", "new-line");
        let lines = tail_source_since("since-test", &since, 8);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line, "new-line");
    }

    #[test]
    fn ring_buffer_keeps_the_newest_lines() {
        let _guard = test_guard();
        // The buffer is global; use the tail contract rather than assuming it
        // starts empty (other tests may log too).
        for i in 0..(CAPACITY + 50) {
            push("test", format!("line-{i}"));
        }
        let lines = tail(CAPACITY + 100);
        assert_eq!(lines.len(), CAPACITY, "capacity is enforced");
        assert_eq!(
            lines.last().unwrap().line,
            format!("line-{}", CAPACITY + 49)
        );
        assert!(!lines.iter().any(|l| l.line == "line-0"), "oldest dropped");
        assert_eq!(tail(5).len(), 5);
    }

    #[test]
    fn spawn_reader_captures_child_output() {
        let _guard = test_guard();
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg("echo hello-from-child; echo oops >&2")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn child");
        let out = spawn_reader("test-child", child.stdout.take().unwrap());
        let err = spawn_reader("test-child", child.stderr.take().unwrap());
        child.wait().expect("child exit");
        out.join().expect("stdout reader");
        err.join().expect("stderr reader");

        let lines = tail(10);
        assert!(lines.iter().any(|l| l.line.contains("hello-from-child")));
        assert!(lines.iter().any(|l| l.line.contains("oops")));
    }

    fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
        static CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = CTR.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "simplestudio-logs-test-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn file_logging_appends_timestamped_line_and_double_init_is_ok() {
        let _guard = test_guard();
        let dir = unique_temp_dir("file");
        init_file_logging(dir.clone()).expect("init file logging");
        // Calling it twice must not panic; second call may be a no-op.
        init_file_logging(dir.clone()).expect("second init ok");

        let marker = format!("file-logging-marker-{}", std::process::id());
        push("llama", marker.clone());

        let path = dir.join("simplestudio.log");
        let content = std::fs::read_to_string(&path).expect("read log file");
        let line = content
            .lines()
            .find(|l| l.contains(&marker))
            .expect("pushed line written to disk");

        // `2026-11-27T12:34:56.789Z llama some text`
        let mut parts = line.splitn(3, ' ');
        let ts = parts.next().expect("timestamp field");
        let source = parts.next().expect("source field");
        let text = parts.next().expect("line field");
        assert_eq!(source, "llama", "source recorded: {line}");
        assert_eq!(text, marker, "line recorded: {line}");
        assert!(ts.ends_with('Z'), "UTC timestamp: {ts}");
        chrono::DateTime::parse_from_rfc3339(ts)
            .unwrap_or_else(|_| panic!("RFC3339 timestamp: {ts}"));

        // Disk failures must not break the in-memory buffer either.
        let in_mem = tail(usize::MAX);
        assert!(in_mem.iter().any(|l| l.line == marker));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotate_if_needed_rotates_with_small_threshold_and_keeps_three_files() {
        let _guard = test_guard();
        let dir = unique_temp_dir("rotate");
        let path = dir.join("simplestudio.log");
        let dot1 = dir.join("simplestudio.log.1");
        let dot2 = dir.join("simplestudio.log.2");

        std::fs::write(&path, b"ACTIVE-CONTENT").unwrap(); // 14 bytes
        std::fs::write(&dot1, b"prev-one").unwrap();
        std::fs::write(&dot2, b"prev-two").unwrap();

        // Under a large threshold nothing happens.
        assert!(!rotate_if_needed(&path, 1_000_000).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"ACTIVE-CONTENT");
        assert_eq!(std::fs::read(&dot1).unwrap(), b"prev-one");
        assert_eq!(std::fs::read(&dot2).unwrap(), b"prev-two");

        // Over a small threshold: active -> .1, .1 -> .2, old .2 deleted.
        assert!(rotate_if_needed(&path, 4).unwrap());
        assert!(path.exists(), "active recreated");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "active empty");
        assert_eq!(std::fs::read(&dot1).unwrap(), b"ACTIVE-CONTENT");
        assert_eq!(std::fs::read(&dot2).unwrap(), b"prev-one", "old .2 dropped");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            3,
            "at most 3 files total"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
