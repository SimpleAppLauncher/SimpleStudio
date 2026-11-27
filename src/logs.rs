//! In-memory log ring buffer.
//!
//! `llama-server` writes useful diagnostics (model load, slot errors, crashes)
//! to stdout/stderr. The app pipes both into this buffer so the UI can show
//! them without writing log files or leaking child output to the terminal.

use serde::Serialize;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    sync::{Mutex, OnceLock},
};

const CAPACITY: usize = 800;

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
    let entry = LogLine {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        source: source.to_string(),
        line: line.into(),
    };
    let mut lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
    if lines.len() == CAPACITY {
        lines.pop_front();
    }
    lines.push_back(entry);
}

/// Newest `limit` lines, oldest first (the order a terminal would show).
pub fn tail(limit: usize) -> Vec<LogLine> {
    let lines = buffer().lock().unwrap_or_else(|err| err.into_inner());
    let skip = lines.len().saturating_sub(limit);
    lines.iter().skip(skip).cloned().collect()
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

    #[test]
    fn ring_buffer_keeps_the_newest_lines() {
        // The buffer is global; use the tail contract rather than assuming it
        // starts empty (other tests may log too).
        for i in 0..(CAPACITY + 50) {
            push("test", format!("line-{i}"));
        }
        let lines = tail(CAPACITY + 100);
        assert_eq!(lines.len(), CAPACITY, "capacity is enforced");
        assert_eq!(lines.last().unwrap().line, format!("line-{}", CAPACITY + 49));
        assert!(!lines.iter().any(|l| l.line == "line-0"), "oldest dropped");
        assert_eq!(tail(5).len(), 5);
    }

    #[test]
    fn spawn_reader_captures_child_output() {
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
}
