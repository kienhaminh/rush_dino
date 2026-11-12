//! `sqlite-copy` writes a consistent snapshot of the repository's SQLite file into the
//! worktree, so it is removed with the worktree.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use sqlx::{
    ConnectOptions,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};

use rushdino_common::{AppError, Result};

#[cfg(test)]
#[path = "data_tests.rs"]
mod tests;

/// How long a copy waits for a writer holding the source file.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Refuses a `sqlite-copy` source that leaves the repository through a symlink.
pub(crate) fn check_inside(repository: &Path, source: &Path) -> Result<()> {
    let path = repository.join(source);
    let (Ok(root), Ok(resolved)) = (repository.canonicalize(), path.canonicalize()) else {
        return Err(AppError::Validation(format!(
            "[data] source {} does not exist in the repository",
            source.display()
        )));
    };
    if !resolved.starts_with(&root) {
        return Err(AppError::Validation(format!(
            "[data] source {} resolves outside the repository",
            source.display()
        )));
    }
    Ok(())
}

/// Copies the SQLite database at `source` to `target` as one consistent snapshot, replacing a
/// file the worktree already has there (a committed database) and its journal.
pub(crate) async fn copy_sqlite(source: &Path, target: &Path) -> Result<()> {
    if !source.is_file() {
        return Err(AppError::Validation(format!(
            "[data] source {} does not exist in the project folder",
            source.display()
        )));
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = target.as_os_str().to_owned();
        name.push(suffix);
        let path = PathBuf::from(name);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let copied = async {
        let mut connection = SqliteConnectOptions::new()
            .filename(source)
            .read_only(true)
            .busy_timeout(BUSY_TIMEOUT)
            .journal_mode(SqliteJournalMode::Wal)
            .connect()
            .await?;
        sqlx::query("VACUUM INTO ?")
            .bind(target.to_string_lossy().into_owned())
            .execute(&mut connection)
            .await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    let Err(error) = copied else {
        return Ok(());
    };
    tracing::warn!(%error, "sqlx could not copy the database; trying /usr/bin/sqlite3");
    let quoted = target.to_string_lossy().replace('\'', "''");
    let output = tokio::process::Command::new("/usr/bin/sqlite3")
        .arg("-readonly")
        .arg(source)
        .arg(format!(".timeout {}", BUSY_TIMEOUT.as_millis()))
        .arg(format!("VACUUM INTO '{quoted}'"))
        .stdin(Stdio::null())
        .output()
        .await?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "[data] copying {} failed: {error}; sqlite3: {}",
            source.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}
