use std::{io, path::Path};

pub(super) async fn remove_database_file(path: &Path) -> io::Result<()> {
    match remove_file(path).await {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(not(windows))]
async fn remove_file(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

#[cfg(windows)]
async fn remove_file(path: &Path) -> io::Result<()> {
    // SQLite or filesystem scanners can briefly retain a handle after pool shutdown.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match std::fs::remove_file(path) {
            Err(error)
                if matches!(error.raw_os_error(), Some(32 | 33))
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            result => return result,
        }
    }
}

#[cfg(all(test, windows))]
#[path = "db_cleanup_tests.rs"]
mod tests;
