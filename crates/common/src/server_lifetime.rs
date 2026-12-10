//! Server ownership of a runtime home, shared by managed and foreground starts.
use std::{
    fs::{self, File},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{AppError, Result};

static DESKTOP_BOUND: AtomicBool = AtomicBool::new(false);

pub fn mark_desktop_bound() {
    DESKTOP_BOUND.store(true, Ordering::Relaxed);
}

pub fn desktop_bound() -> bool {
    DESKTOP_BOUND.load(Ordering::Relaxed)
}

/// Identity used when a local desktop authenticates a service it did not spawn.
pub fn home_id(home: &Path) -> Result<String> {
    Ok(crate::digest::sha256_hex(
        home.canonicalize()?.as_os_str().as_encoded_bytes(),
    ))
}

/// Hold the file until all workers have stopped. OS locks release on process exit.
pub fn lock_home(home: &Path) -> Result<File> {
    let service = home.join("service");
    fs::create_dir_all(&service)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(service.join("server.lock"))?;
    file.try_lock().map_err(|error| {
        AppError::Conflict(format!(
            "cannot take ownership of the RushDino home: {error}"
        ))
    })?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_and_foreground_cannot_share_one_scheduler() {
        let dir = tempfile::tempdir().unwrap();
        let held = lock_home(dir.path()).unwrap();
        assert!(lock_home(dir.path()).is_err());
        assert_eq!(
            home_id(dir.path()).unwrap(),
            home_id(&dir.path().join(".")).unwrap()
        );
        drop(held);
        assert!(lock_home(dir.path()).is_ok());
    }
}
