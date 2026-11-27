//! PID file for the spawned `llama-server`.
//!
//! Normal quit kills the child. A force-quit cannot, so the next launch finds
//! the recorded PID and terminates it — but only after confirming the process
//! command line still matches our configured binary and `--port` flag, so a
//! recycled PID is never killed by mistake.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PidRecord {
    pub pid: u32,
    pub port: u16,
    pub binary: String,
    pub model_path: String,
    /// PID of the app instance that spawned the engine. Older PID files lack
    /// it, hence the serde default; 0 means "unknown owner".
    #[serde(default)]
    pub app_pid: u32,
}

pub fn path() -> Result<PathBuf> {
    Ok(crate::settings::AppSettings::data_dir()?.join("llama.pid"))
}

pub fn write(record: &PidRecord) -> Result<()> {
    write_at(&path()?, record)
}

fn write_at(path: &Path, record: &PidRecord) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(record)?)?;
    Ok(())
}

/// Remove the PID file only when it still describes `pid`. A stale adapter
/// dropping after a newer engine has written its file must not delete it.
pub fn remove_if(pid: u32) {
    if let Ok(path) = path() {
        remove_if_at(&path, pid);
    }
}

fn remove_if_at(path: &Path, pid: u32) {
    if read_at(path).is_some_and(|record| record.pid == pid) {
        let _ = fs::remove_file(path);
    }
}

fn read_at(path: &Path) -> Option<PidRecord> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn process_alive(pid: u32) -> bool {
    // `kill -0` also succeeds for zombies; a reaped-but-not-waited process is
    // effectively gone, so read the process state instead.
    let output = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let state = String::from_utf8_lossy(&output.stdout);
            let state = state.trim();
            !state.is_empty() && !state.starts_with('Z')
        }
        _ => false,
    }
}

fn command_line(pid: u32) -> Option<String> {
    let output = Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn signal(pid: u32, name: &str) {
    let _ = Command::new("kill").args([name, &pid.to_string()]).status();
}

fn wait_dead(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !process_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    !process_alive(pid)
}

/// Kill a stale engine recorded in the PID file. Returns the PID when one was
/// reaped. Safe on every launch: no file, dead PID, or mismatched command line
/// all mean "nothing to do" (the file is removed).
pub fn reap() -> Result<Option<u32>> {
    reap_file(&path()?)
}

/// The PID file describes the process we spawned, so the recorded binary and
/// model path are the identity — not whatever settings point at today.
pub fn reap_file(path: &Path) -> Result<Option<u32>> {
    let Some(record) = read_at(path) else {
        // Missing or corrupt: nothing to identify, but do not keep garbage.
        let _ = fs::remove_file(path);
        return Ok(None);
    };
    if !process_alive(record.pid) {
        let _ = fs::remove_file(path);
        return Ok(None);
    }
    if record.app_pid != 0 && process_alive(record.app_pid) {
        // The app that owns this engine is still running (e.g. a second
        // instance launched while the first one is active). Leave it alone.
        return Ok(None);
    }
    let command = command_line(record.pid).unwrap_or_default();
    let matches = !record.binary.is_empty()
        && !record.model_path.is_empty()
        && command.contains(&record.binary)
        && command.contains(&record.model_path)
        && command.contains("--port")
        && command.contains(&record.port.to_string());
    if !matches {
        // PID was recycled (or the record is from an older install): never
        // kill a process we cannot identify as ours.
        let _ = fs::remove_file(path);
        return Ok(None);
    }

    signal(record.pid, "-TERM");
    if !wait_dead(record.pid, Duration::from_secs(2)) {
        signal(record.pid, "-KILL");
        let _ = wait_dead(record.pid, Duration::from_secs(1));
    }
    let _ = fs::remove_file(path);
    Ok(Some(record.pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("simplestudio-pid-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reaps_recorded_engine_even_if_settings_changed() {
        let dir = temp_dir("changed-settings");
        let script = dir.join("old-llama.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        let model = dir.join("model.gguf");
        fs::write(&model, b"fake").unwrap();

        let child = Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(30)",
                script.to_str().unwrap(),
                "--model",
                model.to_str().unwrap(),
                "--port",
                "4567",
            ])
            .spawn()
            .expect("spawn fake engine");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: script.display().to_string(),
                model_path: model.display().to_string(),
                app_pid: 0,
            },
        )
        .unwrap();

        // The user has since pointed settings at a different binary. The PID
        // file still describes the process we started, so it must be reaped.
        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, Some(pid), "recorded binary must win over settings");
        assert!(!process_alive(pid));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn does_not_reap_when_recorded_model_differs() {
        let dir = temp_dir("model-mismatch");
        let script = dir.join("llama.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        let other = dir.join("other.gguf");
        fs::write(&other, b"fake").unwrap();

        let child = Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(30)",
                script.to_str().unwrap(),
                "--model",
                other.to_str().unwrap(),
                "--port",
                "4567",
            ])
            .spawn()
            .expect("spawn unrelated engine");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: script.display().to_string(),
                model_path: dir.join("recorded.gguf").display().to_string(),
                app_pid: 0,
            },
        )
        .unwrap();

        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, None, "a different model means a different process");
        assert!(process_alive(pid), "process must survive");
        signal(pid, "-TERM");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn does_not_reap_engine_owned_by_a_live_app() {
        let dir = temp_dir("live-app");
        let script = dir.join("llama.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        let model = dir.join("model.gguf");
        fs::write(&model, b"fake").unwrap();

        let child = Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(30)",
                script.to_str().unwrap(),
                "--model",
                model.to_str().unwrap(),
                "--port",
                "4567",
            ])
            .spawn()
            .expect("spawn fake engine");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: script.display().to_string(),
                model_path: model.display().to_string(),
                app_pid: std::process::id(),
            },
        )
        .unwrap();

        // A second instance must not kill the engine of a running instance.
        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, None);
        assert!(process_alive(pid), "engine owned by a live app survives");
        assert!(pidfile.exists(), "record kept for the owning app");

        signal(pid, "-TERM");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reaps_mlx_process_even_when_python_reexecs_another_path() {
        let dir = temp_dir("mlx-reexec");
        let model = dir.join("mlx-model");
        fs::create_dir_all(&model).unwrap();

        // A venv Python re-execs the framework interpreter, so `ps` does not
        // show the venv path recorded at spawn time. `mlx_lm` is the stable
        // identity.
        let child = Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(30)",
                "-m",
                "mlx_lm",
                "server",
                "--model",
                model.to_str().unwrap(),
                "--port",
                "4567",
            ])
            .spawn()
            .expect("spawn fake MLX engine");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: "mlx_lm".to_string(),
                model_path: model.display().to_string(),
                app_pid: 0,
            },
        )
        .unwrap();

        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, Some(pid));
        assert!(!process_alive(pid));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_if_keeps_a_newer_engines_pid_file() {
        let dir = temp_dir("remove-if");
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid: 2222,
                port: 4567,
                binary: "/bin/llama".to_string(),
                model_path: "/tmp/model".to_string(),
                app_pid: 0,
            },
        )
        .unwrap();

        remove_if_at(&pidfile, 1111);
        assert!(
            pidfile.exists(),
            "stale adapter must not delete a newer file"
        );

        remove_if_at(&pidfile, 2222);
        assert!(!pidfile.exists(), "the owning adapter removes its file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn removes_a_corrupt_pid_file_without_killing_anything() {
        let dir = temp_dir("corrupt");
        let pidfile = dir.join("llama.pid");
        fs::write(&pidfile, "{not json").unwrap();
        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, None);
        assert!(!pidfile.exists(), "corrupt record is cleaned up");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reaps_only_a_matching_process() {
        let dir = temp_dir("match");
        let script = dir.join("fake-llama.sh");
        fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();

        let model = dir.join("model.gguf");
        fs::write(&model, b"fake").unwrap();
        let child = Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(30)",
                script.to_str().unwrap(),
                "--model",
                model.to_str().unwrap(),
                "--port",
                "4567",
            ])
            .spawn()
            .expect("spawn fake engine");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: script.display().to_string(),
                model_path: model.display().to_string(),
                app_pid: 0,
            },
        )
        .unwrap();

        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, Some(pid));
        assert!(!process_alive(pid), "matching engine must be terminated");
        assert!(!pidfile.exists(), "pid file removed after reaping");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaves_unrelated_processes_alone() {
        let dir = temp_dir("nomatch");
        let child = Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let pidfile = dir.join("llama.pid");
        write_at(
            &pidfile,
            &PidRecord {
                pid,
                port: 4567,
                binary: "/somewhere/llama-server".into(),
                model_path: "/tmp/model.gguf".into(),
                app_pid: 0,
            },
        )
        .unwrap();

        let reaped = reap_file(&pidfile).unwrap();
        assert_eq!(reaped, None);
        assert!(process_alive(pid), "unrelated process must survive");
        assert!(!pidfile.exists(), "stale pid file still cleaned up");

        signal(pid, "-TERM");
        let _ = fs::remove_dir_all(&dir);
    }
}
