use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, SqlitePool,
};

use crate::error::Result;

/// Initialises a SQLite connection pool with performance-tuned pragma settings.
///
/// All pragmas are set via `SqliteConnectOptions` so they are applied at
/// connection-open time (one syscall) rather than as separate async queries
/// after the pool is created. This removes at least 2 extra round-trips from
/// the startup critical path.
///
/// Pragma choices:
/// - `journal_mode = WAL`           — concurrent readers + single writer; durable on crash
/// - `synchronous  = NORMAL`        — safe with WAL; skips `fsync` on every write (default=FULL)
/// - `foreign_keys = ON`            — enforce FK constraints
/// - `busy_timeout = 5000`          — wait up to 5 s instead of failing on lock contention
/// - `cache_size   = -8000`         — 8 MB page cache per connection (negative = KB)
/// - `mmap_size    = 134217728`     — up to 128 MB memory-mapped reads; faster sequential scans
/// - `temp_store   = MEMORY`        — hold temp tables in RAM instead of on disk
pub async fn init_pool(db_path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = db_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .disable_statement_logging()
        // Performance-tuned pragmas applied at connection open time
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .pragma("cache_size", "-2000") // 2 MB page cache per connection (was 8 MB)
        .pragma("mmap_size", "33554432") // 32 MB memory-mapped I/O (was 128 MB)
        .pragma("temp_store", "memory"); // temp tables stay in RAM

    let pool = SqlitePoolOptions::new()
        .min_connections(1) // keep one connection warm; avoids cold-open on first query
        .max_connections(8) // 8 connections balances RAM and concurrency (was 16)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    // Keep this wrapper close to the migration directory so new SQL files
    // are picked up by rebuilds in test-only crates as well.
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

/// Open the application database and bring it to the current schema.
///
/// A database created before the schema baseline is copied to
/// `<db>.pre-baseline-<timestamp>` and replaced by a fresh one.
pub async fn open_and_migrate(db_path: &Path) -> Result<SqlitePool> {
    let mut pool = init_pool(db_path).await?;
    if predates_baseline(&pool).await? {
        let backup = backup_path(db_path);
        sqlx::query("VACUUM INTO ?1")
            .bind(backup.to_string_lossy().into_owned())
            .execute(&pool)
            .await?;
        pool.close().await;
        for suffix in ["", "-wal", "-shm"] {
            let mut path = db_path.as_os_str().to_os_string();
            path.push(suffix);
            match std::fs::remove_file(PathBuf::from(path)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        tracing::warn!(
            backup = %backup.display(),
            "database predates the schema baseline; saved a backup and started a new database"
        );
        pool = init_pool(db_path).await?;
    }
    run_migrations(&pool).await?;
    Ok(pool)
}

/// True when the database holds tables but was not built from the current migrations.
async fn predates_baseline(pool: &SqlitePool) -> Result<bool> {
    let tracked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !tracked {
        let has_tables: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%')",
        )
        .fetch_one(pool)
        .await?;
        return Ok(has_tables);
    }
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await?;
    let migrator = sqlx::migrate!("./migrations");
    Ok(applied
        .iter()
        .any(|version| !migrator.iter().any(|m| m.version == *version)))
}

fn backup_path(db_path: &Path) -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let mut name = db_path.as_os_str().to_os_string();
    name.push(format!(".pre-baseline-{stamp}"));
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_database_migrates_to_the_baseline() {
        let home = tempfile::tempdir().expect("temp dir");
        let db_path = home.path().join("data.db");
        let pool = open_and_migrate(&db_path).await.expect("open fresh db");
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('works', 'workflow_attempts', 'conversations')",
        )
        .fetch_all(&pool)
        .await
        .expect("list tables");
        assert_eq!(tables.len(), 3);
        pool.close().await;

        let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
        reopened.close().await;
        let backups = std::fs::read_dir(home.path())
            .expect("read home")
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("pre-baseline"))
            .count();
        assert_eq!(backups, 0, "a current database is never reset");
    }

    #[tokio::test]
    async fn database_from_before_the_baseline_is_backed_up_and_rebuilt() {
        let home = tempfile::tempdir().expect("temp dir");
        let db_path = home.path().join("data.db");
        let lock_path = home.path().join("data.db.workflow-dispatcher.lock");
        std::fs::write(&lock_path, "").expect("lock file");
        {
            let legacy = init_pool(&db_path).await.expect("legacy pool");
            sqlx::raw_sql(
                "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY);
                 INSERT INTO _sqlx_migrations VALUES (1), (24);
                 CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT);
                 INSERT INTO conversations VALUES ('main', 'Main');",
            )
            .execute(&legacy)
            .await
            .expect("seed legacy schema");
            legacy.close().await;
        }

        let pool = open_and_migrate(&db_path).await.expect("rebuild legacy db");
        let conversations: Vec<String> = sqlx::query_scalar("SELECT id FROM conversations")
            .fetch_all(&pool)
            .await
            .expect("list conversations");
        assert_eq!(conversations, ["desktop"]);
        pool.close().await;
        assert!(
            lock_path.exists(),
            "dispatcher lock files are never removed"
        );

        let backup = std::fs::read_dir(home.path())
            .expect("read home")
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.to_string_lossy().contains(".pre-baseline-"))
            .expect("backup file");
        let saved = SqlitePool::connect(&format!("sqlite://{}", backup.display()))
            .await
            .expect("open backup");
        let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&saved)
            .await
            .expect("count legacy versions");
        let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'main'")
            .fetch_one(&saved)
            .await
            .expect("legacy row");
        assert_eq!((versions, title.as_str()), (2, "Main"));
    }
}
