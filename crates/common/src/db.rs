use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, Connection, SqlitePool,
};

use crate::error::Result;

#[path = "db_cleanup.rs"]
mod cleanup;

/// The schema: one baseline and the migrations that follow it.
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The incremental history the baseline replaced, frozen. It runs only to bring a database
/// created before the baseline up to it, keeping its data; nothing is added here.
static LEGACY: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_legacy");

/// `migrations/20261129000000_initial.sql`: the schema the whole legacy history produces.
const BASELINE_VERSION: i64 = 20261129000000;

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
        .after_release(|connection, _| {
            Box::pin(async move {
                if connection.is_in_transaction() {
                    // Flush a dropped guard's rollback before rejecting an orphaned BEGIN.
                    connection.ping().await?;
                }
                Ok(!connection.is_in_transaction())
            })
        })
        .connect_with(options)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    upgrade_legacy_history(pool).await?;
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// A database still on the legacy history finishes that history, which yields exactly the
/// baseline schema with its data kept, and then records the baseline in its place.
async fn upgrade_legacy_history(pool: &SqlitePool) -> Result<()> {
    if !migrations_tracked(pool).await? {
        return Ok(());
    }
    let on_legacy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version < ?)",
    )
    .bind(BASELINE_VERSION)
    .fetch_one(pool)
    .await?;
    if !on_legacy {
        return Ok(());
    }
    let compatible = historical_migrator(pool).await?;
    compatible.as_ref().unwrap_or(&LEGACY).run(pool).await?;

    let baseline = MIGRATOR
        .iter()
        .find(|migration| migration.version == BASELINE_VERSION)
        .expect("the baseline migration is embedded");
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version < ?")
        .bind(BASELINE_VERSION)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) \
         VALUES (?, ?, CURRENT_TIMESTAMP, 1, ?, 0)",
    )
    .bind(baseline.version)
    .bind(baseline.description.as_ref())
    .bind(baseline.checksum.as_ref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!("database upgraded from the legacy migration history to the schema baseline");
    Ok(())
}

async fn migrations_tracked(pool: &SqlitePool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?)
}

async fn historical_migrator(pool: &SqlitePool) -> Result<Option<sqlx::migrate::Migrator>> {
    let tracked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !tracked {
        return Ok(None);
    }
    let mut migrations = LEGACY.migrations.to_vec();
    let mut changed = false;
    for (version, checksum) in [
        (20261103023608_i64, "779af79ba9d211a1c9d50a95662c7d16ecc1cb09808515ab54aa7db26d9ecb9b0e495c5305d5db17814df51c02bdaf78"),
        (20261103034229_i64, "612fb663bd6209b7f682276bfd47c70cf90f754d818bc00e29f518be7334e413f2aa890e7eda7d716b91a002497a7ac9"),
    ] {
        let applied: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT checksum FROM _sqlx_migrations WHERE version = ? AND success = 1",
        )
        .bind(version)
        .fetch_optional(pool)
        .await?;
        if let Some(applied) = applied {
            let expected = hex::decode(checksum).expect("valid retired migration checksum");
            if applied != expected {
                return Err(sqlx::migrate::MigrateError::VersionMismatch(version).into());
            }
            migrations.push(sqlx::migrate::Migration {
                version,
                description: "retired peer migration".into(),
                migration_type: sqlx::migrate::MigrationType::Simple,
                sql: "SELECT RAISE(ABORT, 'retired migration must not be applied')".into(),
                checksum: expected.into(),
                no_tx: false,
            });
            changed = true;
        }
    }
    let recorded: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT checksum FROM _sqlx_migrations WHERE version = ? AND success = 1",
    )
    .bind(20261007090000_i64)
    .fetch_optional(pool)
    .await?;
    // This pre-commit variant differs only by one trailing LF. Keep its history intact.
    if let Some(recorded) = recorded.filter(|value| {
        hex::encode(value) == "5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26"
    }) {
        if let Some(canonical) = migrations.iter_mut().find(|entry| entry.version == 20261007090000) {
            let historical = sqlx::migrate::Migration::new(
                canonical.version,
                canonical.description.clone(),
                canonical.migration_type,
                format!("{}\n", canonical.sql).into(),
                canonical.no_tx,
            );
            if recorded.as_slice() == historical.checksum.as_ref() {
                *canonical = historical;
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(None);
    }
    migrations.sort_unstable_by_key(|migration| migration.version);
    Ok(Some(sqlx::migrate::Migrator {
        migrations: migrations.into(),
        ignore_missing: LEGACY.ignore_missing,
        locking: LEGACY.locking,
        no_tx: LEGACY.no_tx,
    }))
}

/// Open the application database and bring it to the current schema.
///
/// A database on the legacy history is upgraded in place with its data. Only one older than the
/// legacy history itself (or untracked) is copied to `<db>.pre-baseline-<timestamp>` and replaced
/// by a fresh one.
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
            cleanup::remove_database_file(&PathBuf::from(path)).await?;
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
    // The oldest history that can still be upgraded is the start of the legacy history.
    let Some(baseline_version) = LEGACY.iter().map(|migration| migration.version).min() else {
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
