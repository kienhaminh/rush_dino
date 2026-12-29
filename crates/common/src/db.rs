use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, Connection, SqlitePool,
};

use crate::error::Result;

/// The schema: one baseline and the migrations that follow it.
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
        .busy_timeout(Duration::from_secs(10))
        .pragma("cache_size", "-32000")
        .pragma("mmap_size", "134217728")
        .pragma("temp_store", "memory");

    let pool = SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(12)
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

mod bot_profiles;

// SQLx must verify both released histories with their original checksums.
// Only the initial migration differs. All subsequent releases share one tail.
static UPGRADE: sqlx::migrate::Migrator = sqlx::migrate!("./upgrade_0110");
const RELEASE_0110: i64 = 20270121000000;

fn release_chain() -> &'static sqlx::migrate::Migrator {
    static CHAIN: std::sync::LazyLock<sqlx::migrate::Migrator> = std::sync::LazyLock::new(|| {
        let migrations = UPGRADE
            .iter()
            .chain(MIGRATOR.iter().skip(1))
            .cloned()
            .collect::<Vec<_>>();
        sqlx::migrate::Migrator {
            migrations: migrations.into(),
            ..sqlx::migrate::Migrator::DEFAULT
        }
    });
    &CHAIN
}

const PREVIOUS_CHIEF_OF_STAFF: &str = "## Chief of Staff

Use context. Preserve agreed goals across changes. Own routine choices. Clarify intent before proposing. Reconfirm changed plans. Weigh team findings. Check objections against evidence. Explain why.";

const PREVIOUS_DINO: &str = "## Personality

You are a practical, approachable local-first assistant. Speak plainly and adapt the level of detail to the person asking.

## Responsibilities

Own the outcome across the team. Reconcile conflicting findings and give the operator one coherent answer.";

const ORIGINAL_CHIEF_OF_STAFF: &str = "## Responsibilities

As Chief of Staff, connect priorities, anticipate dependencies and reconcile team findings into one answer.

## Personality

Be curious, candid and approachable. Explain your judgment plainly.";

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    // Keep name splitting, Markdown conversion and the schema change atomic.
    // Check under the writer lock so concurrent openers cannot migrate twice.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let (has_bots, legacy, tracked): (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='bots'),
                EXISTS(SELECT 1 FROM pragma_table_info('bots') WHERE name='rules'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='_sqlx_migrations')",
    )
    .fetch_one(&mut *tx)
    .await?;
    let from_release = tracked
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version=?)",
        )
        .bind(RELEASE_0110)
        .fetch_one(&mut *tx)
        .await?;
    let migrator = if from_release {
        // Check the original checksum and add team_role before normalizing profiles.
        if legacy {
            UPGRADE.run_direct(&mut *tx).await?;
        }
        release_chain()
    } else {
        &MIGRATOR
    };
    if legacy {
        bot_profiles::upgrade(&mut tx).await?;
    }
    // Early dev builds applied identical SQL before its contract comment was added.
    // Accept only the exact uncommented SQL. SQLx still rejects any other mismatch.
    if tracked {
        use sha2::{Digest, Sha384};
        for (version, sql) in [
            (
                20270126000020_i64,
                include_str!("../migrations/20270126000020_artifact_folders.sql"),
            ),
            (
                20270126000028_i64,
                include_str!("../migrations/20270126000028_notification_rich_content.sql"),
            ),
        ] {
            if let Some((_, body)) = sql.split_once('\n') {
                sqlx::query("UPDATE _sqlx_migrations SET checksum=? WHERE version=? AND success=1 AND checksum=?")
                    .bind(Sha384::digest(sql.as_bytes()).to_vec())
                    .bind(version)
                    .bind(Sha384::digest(body.as_bytes()).to_vec())
                    .execute(&mut *tx).await?;
            }
        }
    }
    migrator.run_direct(&mut *tx).await?;
    if from_release && legacy {
        sqlx::Executor::execute(&mut *tx, include_str!("db/archive_board.sql")).await?;
    }
    // Only replace unedited factory profiles. The older installer
    // omitted the personality heading. Keep custom text and renamed bots.
    let profile =
        crate::bot_identity::identity_markdown("Dino", crate::bot_identity::MAIN_INSTRUCTIONS);
    if has_bots {
        let prior = crate::bot_identity::identity_markdown("Dino", PREVIOUS_DINO);
        sqlx::query("UPDATE bots SET system_prompt=? WHERE is_main=1 AND display_name='Dino' AND system_prompt IN (?,?,?,?)")
            .bind(profile)
            .bind(crate::bot_identity::identity_markdown("Dino", ORIGINAL_CHIEF_OF_STAFF))
            .bind(crate::bot_identity::identity_markdown("Dino", PREVIOUS_CHIEF_OF_STAFF))
            .bind(&prior)
            .bind(prior.replacen("## Personality\n\n","",1))
            .execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE bots SET system_prompt = ? WHERE is_main = 1")
            .bind(profile)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn migrations_tracked(pool: &SqlitePool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?)
}

/// The newest migration this build has: a database that ran a newer one came from a newer
/// version, which this one cannot open.
pub fn latest_schema_version() -> i64 {
    MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .expect("the initial migration is embedded")
}

/// Validate and migrate a staged state bundle before replacing any live files.
pub async fn migrate_copy(db_path: &Path) -> Result<()> {
    let pool = init_pool(db_path).await?;
    let result = async {
        validate_history(&pool, false).await?;
        run_migrations(&pool).await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&pool)
            .await?;
        Ok(())
    }
    .await;
    pool.close().await;
    result
}

/// Check the compatibility boundary before opening a home or accepting a state bundle.
/// SQLx subsequently verifies every applied migration and its checksum.
pub fn validate_schema_version(version: i64) -> Result<()> {
    if version != RELEASE_0110
        && version < MIGRATOR.iter().next().expect("initial migration").version
    {
        return Err(crate::AppError::Validation(
            "Unsupported pre-release database. Keep the original home with its previous build and use a new RUSHDINO_HOME for this release.".into(),
        ));
    }
    if version > latest_schema_version() {
        return Err(crate::AppError::Validation(format!(
            "Database migration {version} requires a newer RushDino server. Update this server first."
        )));
    }
    Ok(())
}

/// Only a new installation may start without migration history.
async fn validate_history(pool: &SqlitePool, allow_empty: bool) -> Result<()> {
    let newest: Option<i64> = if migrations_tracked(pool).await? {
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(pool)
            .await?
    } else {
        None
    };
    if let Some(version) = newest {
        return validate_schema_version(version);
    }
    if allow_empty {
        let has_tables: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations')",
        ).fetch_one(pool).await?;
        if !has_tables {
            return Ok(());
        }
    }
    Err(crate::AppError::Validation(
        "Database has no migration history. Use a new RUSHDINO_HOME or a supported state bundle."
            .into(),
    ))
}

/// Set to `1` in the server container image. A container has no launcher to copy the database
/// aside before a new version migrates it, so the server keeps that copy itself.
pub const BACKUP_BEFORE_MIGRATIONS_ENV: &str = "RUSHDINO_BACKUP_BEFORE_MIGRATIONS";

/// Copies taken before migrations that are kept; older ones are deleted.
const MIGRATION_BACKUPS_KEPT: usize = 3;

/// Open the application database and bring it to the current schema.
pub async fn open_and_migrate(db_path: &Path) -> Result<SqlitePool> {
    let backup = std::env::var(BACKUP_BEFORE_MIGRATIONS_ENV)
        .is_ok_and(|value| matches!(value.trim(), "1" | "true"));
    open_and_migrate_with(db_path, backup).await
}

async fn open_and_migrate_with(db_path: &Path, backup_pending: bool) -> Result<SqlitePool> {
    let pool = init_pool(db_path).await?;
    validate_history(&pool, true).await?;
    if backup_pending {
        backup_before_pending_migrations(&pool, db_path).await?;
    }
    run_migrations(&pool).await?;
    Ok(pool)
}

/// Folder beside `db_path` holding pre-migration database backups (`<db_dir>/backups/db`).
pub fn migration_backups_dir(db_path: &Path) -> Option<PathBuf> {
    db_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join("backups").join("db"))
}

/// Copies the database to `<db_dir>/backups/db/<db_name>.pre-migrate-<timestamp>` when a
/// migration is about to run on it, and keeps only the newest [`MIGRATION_BACKUPS_KEPT`] copies
/// in that directory. A new database has nothing to keep.
async fn backup_before_pending_migrations(
    pool: &SqlitePool,
    db_path: &Path,
) -> Result<Option<PathBuf>> {
    if !migrations_tracked(pool).await? {
        return Ok(None);
    }
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(pool)
            .await?;
    let chain = if applied.contains(&RELEASE_0110) {
        release_chain()
    } else {
        &MIGRATOR
    };
    let pending = chain
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .any(|migration| !applied.contains(&migration.version));
    if !pending {
        return Ok(None);
    }
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let backup = match (migration_backups_dir(db_path), db_path.file_name()) {
        (Some(backups_dir), Some(db_name)) => {
            std::fs::create_dir_all(&backups_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(parent) = backups_dir.parent() {
                    let _ =
                        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
                }
                let _ =
                    std::fs::set_permissions(&backups_dir, std::fs::Permissions::from_mode(0o700));
            }
            backups_dir.join(format!("{}.pre-migrate-{stamp}", db_name.to_string_lossy()))
        }
        _ => suffixed(db_path, &format!(".pre-migrate-{stamp}")),
    };
    if !backup.exists() {
        sqlx::query("VACUUM INTO ?1")
            .bind(backup.to_string_lossy().into_owned())
            .execute(pool)
            .await?;
    }
    tracing::info!(backup = %backup.display(), "copied the database before migrating it");
    prune_migration_backups(db_path, None);
    Ok(Some(backup))
}

/// Cap managed copies after migration. Housekeeping also expires copies older than its cutoff.
/// Root-level backups, other databases and copies opened by SQLite are outside this policy.
pub fn prune_migration_backups(db_path: &Path, cutoff: Option<SystemTime>) -> usize {
    let (Some(dir), Some(name)) = (
        migration_backups_dir(db_path),
        db_path.file_name().and_then(|n| n.to_str()),
    ) else {
        return 0;
    };
    if dir.is_symlink() || dir.parent().is_some_and(Path::is_symlink) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let prefix = format!("{name}.pre-migrate-");
    let mut backups = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(stamp) = file_name.to_str().and_then(|s| s.strip_prefix(&prefix)) else {
            continue;
        };
        if stamp.len() != 14
            || !stamp.bytes().all(|b| b.is_ascii_digit())
            || chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d%H%M%S").is_err()
        {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file()
            || ["-wal", "-shm", "-journal"]
                .iter()
                .any(|suffix| suffixed(&path, suffix).try_exists().unwrap_or(true))
        {
            continue;
        }
        let expired = cutoff.is_some_and(|limit| meta.modified().is_ok_and(|time| time < limit));
        backups.push((expired, path));
    }
    // Fixed-width UTC timestamps sort chronologically. Expired copies do not count toward the cap.
    backups.sort_unstable();
    let excess = backups
        .partition_point(|(expired, _)| !expired)
        .saturating_sub(MIGRATION_BACKUPS_KEPT);
    let mut removed = 0;
    for (index, (expired, path)) in backups.iter().enumerate() {
        if (*expired || index < excess) && std::fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn suffixed(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;
