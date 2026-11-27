//! One running app per data directory.
//!
//! A second SimpleStudio instance must not reap the first instance's engine or
//! bind another API port. The lock is an OS advisory lock held for the whole
//! process lifetime; the kernel releases it on crash/exit.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};

use crate::settings::AppSettings;

/// Held for the lifetime of the process. Dropping it releases the lock.
pub struct InstanceGuard {
    _file: File,
}

/// Try to take the single-instance lock at `path`.
///
/// Returns `Ok(None)` when another live process owns the lock.
pub fn acquire(path: &Path) -> io::Result<Option<InstanceGuard>> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(InstanceGuard { _file: file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

/// Take the lock in the app data directory.
pub fn acquire_default() -> io::Result<Option<InstanceGuard>> {
    let dir = AppSettings::data_dir()
        .map_err(|err| io::Error::new(io::ErrorKind::Other, err.to_string()))?;
    fs::create_dir_all(&dir)?;
    acquire(&dir.join("simplestudio.lock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_path() -> PathBuf {
        std::env::temp_dir()
            .join(format!("simplestudio-instance-{}", std::process::id()))
            .join("simplestudio.lock")
    }

    #[test]
    fn second_instance_cannot_take_the_lock_until_the_first_drops_it() {
        let path = temp_path();
        let _ = fs::remove_dir_all(path.parent().unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let first = acquire(&path).expect("first acquire").expect("first lock");
        let second = acquire(&path).expect("second acquire");
        assert!(second.is_none(), "a second instance must be refused");

        drop(first);
        let third = acquire(&path).expect("third acquire");
        assert!(
            third.is_some(),
            "lock must be released when the guard drops"
        );

        drop(third);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
