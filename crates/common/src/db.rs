use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, SqlitePool,
};

use crate::error::Result;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Opens a SQLite connection pool with the application's connection settings.
pub async fn init_pool(db_path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = db_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .disable_statement_logging()
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .pragma("cache_size", "-2000")
        .pragma("mmap_size", "33554432")
        .pragma("temp_store", "memory");

    let pool = SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(8)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    let compatible = historical_session_migrator(pool).await?;
    compatible.as_ref().unwrap_or(&MIGRATOR).run(pool).await?;
    Ok(())
}

async fn historical_session_migrator(pool: &SqlitePool) -> Result<Option<sqlx::migrate::Migrator>> {
    let tracked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !tracked {
        return Ok(None);
    }
    let recorded: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT checksum FROM _sqlx_migrations WHERE version = ? AND success = 1",
    )
    .bind(20261007090000_i64)
    .fetch_optional(pool)
    .await?;
    let Some(recorded) = recorded else {
        return Ok(None);
    };
    // This pre-commit variant differs only by one trailing LF. Keep its history intact.
    if hex::encode(&recorded) != "5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26" {
        return Ok(None);
    }
    let mut migrations = MIGRATOR.migrations.to_vec();
    let Some(canonical) = migrations
        .iter_mut()
        .find(|entry| entry.version == 20261007090000)
    else {
        return Ok(None);
    };
    let historical = sqlx::migrate::Migration::new(
        canonical.version,
        canonical.description.clone(),
        canonical.migration_type,
        format!("{}\n", canonical.sql).into(),
        canonical.no_tx,
    );
    if recorded.as_slice() != historical.checksum.as_ref() {
        return Ok(None);
    }
    *canonical = historical;
    Ok(Some(sqlx::migrate::Migrator {
        migrations: migrations.into(),
        ignore_missing: MIGRATOR.ignore_missing,
        locking: MIGRATOR.locking,
        no_tx: MIGRATOR.no_tx,
    }))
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

/// True when an untracked database has tables or tracked versions predate the baseline.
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
    let Some(baseline_version) = MIGRATOR.iter().map(|migration| migration.version).min() else {
        return Ok(false);
    };
    let newest_applied: Option<i64> =
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(pool)
            .await?;
    Ok(matches!(newest_applied, Some(version) if version < baseline_version))
}

fn backup_path(db_path: &Path) -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let mut name = db_path.as_os_str().to_os_string();
    name.push(format!(".pre-baseline-{stamp}"));
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;
