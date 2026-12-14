use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, Connection, SqlitePool,
};

use crate::error::Result;

#[path = "db_bot_refs.rs"]
mod bot_refs;
#[path = "db_cleanup.rs"]
mod cleanup;
#[path = "db_drafts.rs"]
mod drafts;
#[path = "db_identity.rs"]
mod identity;

/// The schema: one baseline and the migrations that follow it.
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The incremental history the first baseline replaced, frozen. It runs only to bring a database
/// created before that baseline up to it, keeping its data; nothing is added here.
static LEGACY: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_legacy");

/// The first baseline and the migrations that followed it, frozen when the current baseline
/// replaced them. It runs only to bring a database on that history up to the current baseline,
/// keeping its data; nothing is added here.
static LEGACY_2026_11: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_legacy_2026_11");

/// `migrations_legacy_2026_11/20261129000000_initial.sql`: the schema `LEGACY` produces.
const FIRST_BASELINE_VERSION: i64 = 20261129000000;

/// `migrations/20261205090000_initial.sql`: the schema `LEGACY_2026_11` produces.
const BASELINE_VERSION: i64 = 20261205090000;

/// `migrations_legacy_2026_11/20261129060000_bot_seat_notes_self_source.sql`, once recorded under
/// the first baseline's version.
const SEAT_NOTES_SELF_SOURCE_VERSION: i64 = 20261129060000;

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

fn pre_identity_schema() -> sqlx::migrate::Migrator {
    sqlx::migrate::Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version < identity::VERSION)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    }
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    upgrade_legacy_history(pool).await?;
    drafts::heal_personal_lessons_draft(pool).await?;
    identity::upgrade(pool).await?;
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// A database still on a frozen history finishes it, which yields exactly the baseline that
/// replaced it with its data kept, and then records that baseline in its place: `LEGACY` ends on
/// the first baseline, and `LEGACY_2026_11` ends on the current one.
async fn upgrade_legacy_history(pool: &SqlitePool) -> Result<()> {
    if !migrations_tracked(pool).await? {
        return Ok(());
    }
    forget_seat_notes_at_baseline_version(pool).await?;
    if recorded_before(pool, FIRST_BASELINE_VERSION).await? {
        let compatible = historical_migrator(pool).await?;
        let legacy = compatible.as_ref().unwrap_or(&LEGACY);
        carry_telegram_across_its_removal(pool, legacy).await?;
        legacy.run(pool).await?;
        restore_carried_telegram(pool).await?;
        record_baseline(pool, &LEGACY_2026_11, FIRST_BASELINE_VERSION).await?;
        tracing::info!("database upgraded from the legacy migration history to the first baseline");
    }
    if recorded_before(pool, BASELINE_VERSION).await? {
        LEGACY_2026_11.run(pool).await?;
        record_baseline(pool, &MIGRATOR, BASELINE_VERSION).await?;
        tracing::info!(
            "database upgraded from the first baseline's history to the schema baseline"
        );
    }
    Ok(())
}

async fn recorded_before(pool: &SqlitePool, version: i64) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version < ?)")
            .bind(version)
            .fetch_one(pool)
            .await?,
    )
}

/// Replaces every recorded version older than `version` with the baseline `version` names.
async fn record_baseline(
    pool: &SqlitePool,
    migrator: &sqlx::migrate::Migrator,
    version: i64,
) -> Result<()> {
    let baseline = migrator
        .iter()
        .find(|migration| migration.version == version)
        .expect("the baseline migration is embedded");
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version < ?")
        .bind(version)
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
    Ok(())
}

/// Development builds briefly shipped `bot_seat_notes_self_source` under the first baseline's own
/// version; it follows that baseline as `20261129060000`. A database that recorded it under the
/// first baseline's version forgets that row, so the legacy upgrade can record that baseline, and
/// the migration runs again under its own version (it only rebuilds `bot_seat_notes` with its rows).
async fn forget_seat_notes_at_baseline_version(pool: &SqlitePool) -> Result<()> {
    let Some(seat_notes) = LEGACY_2026_11
        .iter()
        .find(|migration| migration.version == SEAT_NOTES_SELF_SOURCE_VERSION)
    else {
        return Ok(());
    };
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ? AND checksum = ?")
        .bind(FIRST_BASELINE_VERSION)
        .bind(seat_notes.checksum.as_ref())
        .execute(pool)
        .await?;
    Ok(())
}

/// `migrations_legacy/20261113150000_drop_telegram.sql` deletes the Telegram conversations and
/// drops every Telegram table; Telegram returned per bot in
/// `20261127153000_bot_telegram_connections.sql`.
const LEGACY_TELEGRAM_DROP: i64 = 20261113150000;

/// Holds what the old Telegram module knew while the legacy history drops its tables, so a
/// database carried across that drop keeps its Telegram chats and its pairing. The table lives
/// only during the upgrade; an interrupted upgrade finds it again and finishes.
const TELEGRAM_CARRY: &str = "legacy_telegram_carry";

/// Before the drop runs: finish the history up to it, then set aside the old pairing and mark the
/// private Telegram conversations so the drop does not delete them. Their runs stop, as the drop
/// did. Group chats have no place in per-bot Telegram, so the drop removes them as before.
async fn carry_telegram_across_its_removal(
    pool: &SqlitePool,
    legacy: &sqlx::migrate::Migrator,
) -> Result<()> {
    let dropped: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version = ?)")
            .bind(LEGACY_TELEGRAM_DROP)
            .fetch_one(pool)
            .await?;
    if dropped {
        return Ok(());
    }
    let before_drop = sqlx::migrate::Migrator {
        migrations: legacy
            .migrations
            .iter()
            .filter(|migration| migration.version < LEGACY_TELEGRAM_DROP)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ignore_missing: legacy.ignore_missing,
        locking: legacy.locking,
        no_tx: legacy.no_tx,
    };
    before_drop.run(pool).await?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS legacy_telegram_carry (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           bot_username TEXT,
           allowed_chat_id INTEGER,
           allowed_username TEXT,
           last_update_id INTEGER NOT NULL DEFAULT 0,
           paired_at TEXT
         )",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS legacy_telegram_conversations (id TEXT PRIMARY KEY)")
        .execute(&mut *tx)
        .await?;
    // The pairing that counts is the newest operator paired with the bot token last connected.
    // A private chat's id is its user's id.
    sqlx::query(
        "INSERT OR REPLACE INTO legacy_telegram_carry
           (id, bot_username, allowed_chat_id, allowed_username, last_update_id, paired_at)
         SELECT 1,
                COALESCE(status.bot_username, state.username),
                paired.user_id, paired.username,
                MAX(COALESCE(state.next_update_offset, 0) - 1, 0),
                paired.paired_at
         FROM telegram_runtime_status status
         LEFT JOIN telegram_bot_state state
           ON state.bot_id = status.bot_id
         LEFT JOIN telegram_paired_users paired
           ON paired.connection_fingerprint = status.token_fingerprint
          AND paired.bot_id = status.bot_id
          AND paired.paired_at = (
            SELECT MAX(p.paired_at) FROM telegram_paired_users p
            WHERE p.connection_fingerprint = status.token_fingerprint AND p.bot_id = status.bot_id)
         WHERE status.id = 1 AND status.bot_id IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT OR IGNORE INTO legacy_telegram_conversations (id)
         SELECT id FROM conversations
         WHERE source = 'telegram'
           AND id NOT IN (SELECT conversation_id FROM telegram_group_bindings)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runtime_runs
         SET state = 'aborted', abort_requested = 1, active_tool = NULL, queue_position = NULL,
             error = 'Telegram moved to per-bot connections',
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
             completed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE state NOT IN ('completed', 'failed', 'aborted')
           AND conversation_id IN (SELECT id FROM legacy_telegram_conversations)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE conversations SET source = 'telegram-carried'
         WHERE id IN (SELECT id FROM legacy_telegram_conversations)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// After the history: the old chats come back as archived Telegram conversations, and Main's
/// per-bot connection starts paired to the operator's old private chat. The token moves over in
/// `credentials.toml` (see `CredentialsConfig::load_from_path`).
async fn restore_carried_telegram(pool: &SqlitePool) -> Result<()> {
    let carried: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)",
    )
    .bind(TELEGRAM_CARRY)
    .fetch_one(pool)
    .await?;
    if !carried {
        return Ok(());
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE conversations
         SET source = 'telegram',
             archived_at = COALESCE(archived_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         WHERE id IN (SELECT id FROM legacy_telegram_conversations)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT OR IGNORE INTO bot_telegram_connections
           (agent_id, enabled, bot_username, allowed_chat_id, allowed_username,
            last_update_id, state, last_connected_at)
         SELECT 'main', 1, carry.bot_username, carry.allowed_chat_id,
                carry.allowed_username,
                carry.last_update_id,
                CASE WHEN carry.allowed_chat_id IS NULL THEN 'disconnected' ELSE 'connected' END,
                carry.paired_at
         FROM legacy_telegram_carry carry
         WHERE EXISTS (SELECT 1 FROM bots WHERE id = 'main')",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("DROP TABLE legacy_telegram_conversations")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DROP TABLE legacy_telegram_carry")
        .execute(&mut *tx)
        .await?;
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

/// The newest migration this build has: a database that ran a newer one came from a newer
/// version, which this one cannot open.
pub fn latest_schema_version() -> i64 {
    MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or(BASELINE_VERSION)
}

/// Brings a copy of a database (a state bundle's) to the current schema, keeping its data, and
/// leaves it as one file. Unlike [`open_and_migrate`] it never starts a new database: a copy
/// older than the legacy history, or from a newer version, is refused.
pub async fn migrate_copy(db_path: &Path) -> Result<()> {
    let pool = init_pool(db_path).await?;
    let result = migrate_copy_with(&pool).await;
    if result.is_ok() {
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&pool)
            .await?;
    }
    pool.close().await;
    result
}

async fn migrate_copy_with(pool: &SqlitePool) -> Result<()> {
    if !migrations_tracked(pool).await? || predates_baseline(pool).await? {
        return Err(crate::AppError::Validation(
            "the database is older than this version can upgrade".into(),
        ));
    }
    let newest: Option<i64> =
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1")
            .fetch_one(pool)
            .await?;
    if newest.is_some_and(|newest| newest > latest_schema_version()) {
        return Err(crate::AppError::Validation(format!(
            "the database comes from a newer RushDino (schema {}); update this server first",
            newest.unwrap_or_default()
        )));
    }
    run_migrations(pool).await
}

/// Set to `1` in the server container image. A container has no launcher to copy the database
/// aside before a new version migrates it, so the server keeps that copy itself.
pub const BACKUP_BEFORE_MIGRATIONS_ENV: &str = "RUSHDINO_BACKUP_BEFORE_MIGRATIONS";

/// Copies taken before migrations that are kept; older ones are deleted.
const MIGRATION_BACKUPS_KEPT: usize = 3;

/// Open the application database and bring it to the current schema.
///
/// A database on the legacy history is upgraded in place with its data. Only one older than the
/// legacy history itself (or untracked) is copied to `<db>.pre-baseline-<timestamp>` and replaced
/// by a fresh one. With [`BACKUP_BEFORE_MIGRATIONS_ENV`] set, a database with pending migrations
/// is first copied to `<db>.pre-migrate-<timestamp>`.
pub async fn open_and_migrate(db_path: &Path) -> Result<SqlitePool> {
    let backup = std::env::var(BACKUP_BEFORE_MIGRATIONS_ENV)
        .is_ok_and(|value| matches!(value.trim(), "1" | "true"));
    open_and_migrate_with(db_path, backup).await
}

async fn open_and_migrate_with(db_path: &Path, backup_pending: bool) -> Result<SqlitePool> {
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
    if backup_pending {
        backup_before_pending_migrations(&pool, db_path).await?;
    }
    run_migrations(&pool).await?;
    Ok(pool)
}

/// Copies the database to `<db>.pre-migrate-<timestamp>` when a migration is about to run on it,
/// and keeps only the newest [`MIGRATION_BACKUPS_KEPT`] such copies. A new database has nothing
/// to keep.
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
    let pending = MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .any(|migration| !applied.contains(&migration.version));
    if !pending {
        return Ok(None);
    }
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let backup = suffixed(db_path, &format!(".pre-migrate-{stamp}"));
    if !backup.exists() {
        sqlx::query("VACUUM INTO ?1")
            .bind(backup.to_string_lossy().into_owned())
            .execute(pool)
            .await?;
    }
    tracing::info!(backup = %backup.display(), "copied the database before migrating it");
    prune_migration_backups(db_path)?;
    Ok(Some(backup))
}

fn prune_migration_backups(db_path: &Path) -> Result<()> {
    let (Some(folder), Some(name)) = (db_path.parent(), db_path.file_name()) else {
        return Ok(());
    };
    let prefix = format!("{}.pre-migrate-", name.to_string_lossy());
    let mut backups: Vec<PathBuf> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|entry| {
            // Only the copies themselves, not a `-wal` or `-shm` left by someone opening one.
            entry
                .file_name()
                .to_string_lossy()
                .strip_prefix(&prefix)
                .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|entry| entry.path())
        .collect();
    // The timestamp in the name sorts oldest first.
    backups.sort();
    let excess = backups.len().saturating_sub(MIGRATION_BACKUPS_KEPT);
    for old in &backups[..excess] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

fn suffixed(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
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
