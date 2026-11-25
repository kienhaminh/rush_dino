use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use rushdino_common::{AppError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    Sqlite, SqliteConnection, SqlitePool, Transaction,
};

use crate::{validate_id, Space, SpaceReader};

/// Where one listed Space stands in this database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpaceStatus {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub description: String,
    pub installed: bool,
}

/// The core's record of what every Space installed, so it can upgrade and remove exactly that.
#[derive(Clone)]
pub struct SpaceLedger {
    pool: SqlitePool,
    db_path: PathBuf,
    spaces: Arc<RwLock<Vec<Arc<dyn Space>>>>,
}

/// One schema object as SQLite records it: (kind, table it belongs to, defining SQL).
type Objects = BTreeMap<String, (String, String, Option<String>)>;

async fn validate_space(pool: &SqlitePool, objects: &Objects, space: &dyn Space) -> Result<()> {
    let id = space.id();
    validate_id(id)?;
    if space.migrations().is_empty() {
        return Err(AppError::Validation(format!(
            "space `{id}` ships no migrations; installing it records its first one"
        )));
    }
    let prefix = format!("{id}_");
    let owned = owned_objects(pool, id).await?;
    if let Some(name) = objects
        .keys()
        .find(|name| name.starts_with(&prefix) && !owned.contains(name))
    {
        return Err(AppError::Validation(format!(
            "space id `{id}` collides with core object `{name}`"
        )));
    }
    Ok(())
}

impl SpaceLedger {
    /// Refuses a list with an invalid or repeated id, or an id that prefixes a core table.
    pub async fn new(
        pool: SqlitePool,
        db_path: &Path,
        spaces: Vec<Arc<dyn Space>>,
    ) -> Result<Self> {
        let objects = schema_objects(&mut *pool.acquire().await?).await?;
        let mut seen = Vec::new();
        for space in &spaces {
            let id = space.id().to_owned();
            if seen.contains(&id) {
                return Err(AppError::Validation(format!(
                    "space `{id}` is listed twice"
                )));
            }
            validate_space(&pool, &objects, space.as_ref()).await?;
            seen.push(id);
        }
        Ok(Self {
            pool,
            db_path: db_path.to_path_buf(),
            spaces: Arc::new(RwLock::new(spaces)),
        })
    }

    pub fn spaces(&self) -> Vec<Arc<dyn Space>> {
        self.spaces.read().expect("space registry lock").clone()
    }

    pub fn space(&self, id: &str) -> Result<Arc<dyn Space>> {
        self.spaces
            .read()
            .expect("space registry lock")
            .iter()
            .find(|space| space.id() == id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not installed")))
    }

    /// Registers an installed Space package at runtime.
    pub async fn register(&self, space: Arc<dyn Space>) -> Result<()> {
        let objects = schema_objects(&mut *self.pool.acquire().await?).await?;
        validate_space(&self.pool, &objects, space.as_ref()).await?;
        let mut guard = self.spaces.write().expect("space registry lock");
        if guard.iter().any(|existing| existing.id() == space.id()) {
            return Err(AppError::Conflict(format!(
                "space `{}` is already registered",
                space.id()
            )));
        }
        guard.push(space);
        Ok(())
    }

    /// Unregisters a Space from the runtime registry after it has been disabled and uninstalled.
    pub fn unregister(&self, id: &str) -> bool {
        let mut guard = self.spaces.write().expect("space registry lock");
        let before = guard.len();
        guard.retain(|space| space.id() != id);
        guard.len() < before
    }

    /// A handle whose connections can only read, for a Space's query functions.
    pub async fn reader(&self) -> Result<SpaceReader> {
        let options = SqliteConnectOptions::new()
            .filename(&self.db_path)
            .read_only(true)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_lazy_with(options);
        Ok(SpaceReader::new(pool))
    }

    pub async fn status(&self) -> Result<Vec<SpaceStatus>> {
        let spaces = self.spaces();
        let mut out = Vec::with_capacity(spaces.len());
        for space in spaces {
            out.push(SpaceStatus {
                id: space.id().to_owned(),
                version: space.version().map(str::to_owned),
                description: space.description().to_owned(),
                installed: self.is_installed(space.id()).await?,
            });
        }
        Ok(out)
    }

    pub async fn is_installed(&self, id: &str) -> Result<bool> {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM space_migrations WHERE space_id = ?1")
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
        Ok(count > 0)
    }

    /// Applies every migration of `id` not yet recorded: installs a new Space, upgrades an old one.
    /// Each migration commits alone and only if it created `<id>_…` objects and changed no other.
    pub async fn install(&self, id: &str) -> Result<()> {
        let space = self.space(id)?;
        let recorded: Vec<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT version, checksum FROM space_migrations WHERE space_id = ?1 ORDER BY version",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut last = None;
        for migration in space.migrations() {
            if last.is_some_and(|last| migration.version <= last) {
                return Err(AppError::Validation(format!(
                    "space `{id}` migration {} is out of order",
                    migration.version
                )));
            }
            last = Some(migration.version);
            let checksum = Sha256::digest(migration.sql.as_bytes()).to_vec();
            if let Some((_, applied)) = recorded.iter().find(|(v, _)| *v == migration.version) {
                if *applied != checksum {
                    return Err(AppError::Conflict(format!(
                        "space `{id}` migration {} changed after it was applied",
                        migration.version
                    )));
                }
                continue;
            }
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let before = schema_objects(&mut tx).await?;
            run_guarded(&mut tx, id, &before, &migration.sql).await?;
            let after = schema_objects(&mut tx).await?;
            let created = checked_changes(id, &before, &after)?;
            let prefix = format!("{id}_");
            for name in before
                .keys()
                .filter(|name| name.starts_with(&prefix) && !after.contains_key(*name))
            {
                sqlx::query("DELETE FROM space_objects WHERE space_id = ?1 AND name = ?2")
                    .bind(id)
                    .bind(name)
                    .execute(&mut *tx)
                    .await?;
            }
            for (name, (kind, _, _)) in &created {
                sqlx::query("INSERT INTO space_objects (space_id, kind, name) VALUES (?1, ?2, ?3)")
                    .bind(id)
                    .bind(kind)
                    .bind(name)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO space_migrations (space_id, version, description, checksum)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(id)
            .bind(migration.version)
            .bind(&*migration.description)
            .bind(&checksum)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// Backs up the database, then drops everything `id` created and forgets it, in one transaction.
    /// Returns the backup path.
    pub async fn uninstall(&self, id: &str) -> Result<PathBuf> {
        self.space(id)?;
        if !self.is_installed(id).await? {
            return Err(AppError::NotFound(format!("space `{id}` is not installed")));
        }
        let backup = backup_path(&self.db_path, id);
        sqlx::query("VACUUM INTO ?1")
            .bind(backup.to_string_lossy().into_owned())
            .execute(&self.pool)
            .await?;
        if let Err(error) = self.drop_and_forget(id).await {
            // Nothing was dropped, so the copy would only pile up across retries. Best effort: a
            // copy left behind is harmless and the drop error is the one the caller needs.
            let _ = std::fs::remove_file(&backup);
            return Err(error);
        }
        Ok(backup)
    }

    /// In one transaction, drops everything `id` created and deletes its ledger rows.
    async fn drop_and_forget(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Space tables may reference each other; check foreign keys once all are gone.
        sqlx::query("PRAGMA defer_foreign_keys = ON")
            .execute(&mut *tx)
            .await?;
        drop_owned(&mut tx, id).await?;
        sqlx::query("DELETE FROM space_objects WHERE space_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM space_migrations WHERE space_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn drop_owned(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<()> {
    let owned: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, name FROM space_objects WHERE space_id = ?1")
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
    let prefix = format!("{id}_");
    if let Some((_, name)) = owned.iter().find(|(_, name)| !name.starts_with(&prefix)) {
        return Err(AppError::Conflict(format!(
            "space `{id}` ledger names `{name}`, which is not one of its objects"
        )));
    }
    // Dependents first: dropping a table also drops its indexes and triggers.
    for kind in ["trigger", "view", "index", "table"] {
        for (_, name) in owned.iter().filter(|(k, _)| k == kind) {
            let sql = format!(
                "DROP {} IF EXISTS \"{}\"",
                kind.to_uppercase(),
                name.replace('"', "\"\"")
            );
            sqlx::query(&sql).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

/// The objects a migration created, refused when it touched anything outside `<id>_…`.
fn checked_changes(id: &str, before: &Objects, after: &Objects) -> Result<Objects> {
    let prefix = format!("{id}_");
    for (name, object) in before {
        if after.get(name) != Some(object) && !name.starts_with(&prefix) {
            return Err(AppError::Refused {
                kind: rushdino_common::error::RefusalKind::Conflict,
                code: "space_touched_core",
                message: format!("space `{id}` migration changed or dropped core object `{name}`"),
            });
        }
    }
    let mut created = Objects::new();
    for (name, object) in after {
        if before.contains_key(name) {
            continue;
        }
        let (_, table, _) = object;
        if !name.starts_with(&prefix) || !table.starts_with(&prefix) {
            return Err(AppError::Refused {
                kind: rushdino_common::error::RefusalKind::Conflict,
                code: "space_object_unprefixed",
                message: format!(
                    "space `{id}` migration created `{name}` on `{table}`; both must be named `{prefix}…`"
                ),
            });
        }
        created.insert(name.clone(), object.clone());
    }
    Ok(created)
}

/// The prefix of the temporary triggers that refuse a migration's writes outside its Space.
const GUARD_PREFIX: &str = "rushdino_space_guard_";

/// Runs `sql` with every table outside `<id>_…` refusing row writes, and with any commit the SQL
/// issues itself turned into a rollback, so a migration can neither touch core rows nor commit
/// half of itself. The guards are temporary triggers on this connection and are gone afterwards.
async fn run_guarded(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    before: &Objects,
    sql: &str,
) -> Result<()> {
    let prefix = format!("{id}_");
    let guarded: Vec<&String> = before
        .iter()
        .filter(|(name, (kind, _, ddl))| {
            kind == "table"
                && !name.starts_with(&prefix)
                && !ddl
                    .as_deref()
                    .is_some_and(|ddl| ddl.to_ascii_uppercase().starts_with("CREATE VIRTUAL"))
        })
        .map(|(name, _)| name)
        .collect();
    for (n, table) in guarded.iter().enumerate() {
        let quoted = table.replace('"', "\"\"");
        let message = format!("{GUARD_PREFIX}{table}").replace('\'', "''");
        for (event, slot) in ["INSERT", "UPDATE", "DELETE"].iter().zip(['i', 'u', 'd']) {
            sqlx::query(&format!(
                "CREATE TEMP TRIGGER \"{GUARD_PREFIX}{n}{slot}\" BEFORE {event} ON main.\"{quoted}\"
                 BEGIN SELECT RAISE(ABORT, '{message}'); END"
            ))
            .execute(&mut **tx)
            .await?;
        }
    }
    tx.lock_handle().await?.set_commit_hook(|| false);
    let ran = sqlx::Executor::execute(&mut **tx, sql).await;
    tx.lock_handle().await?.remove_commit_hook();
    if let Err(error) = &ran {
        let text = error.to_string();
        if let Some(at) = text.find(GUARD_PREFIX) {
            let table = text[at + GUARD_PREFIX.len()..].trim();
            return Err(touched_core(format!(
                "space `{id}` migration wrote rows of core table `{table}`"
            )));
        }
    }
    // A COMMIT or ROLLBACK in the SQL ends the transaction; BEGIN only succeeds outside one.
    if sqlx::query("BEGIN").execute(&mut **tx).await.is_ok() {
        return Err(touched_core(format!(
            "space `{id}` migration ended its own transaction"
        )));
    }
    ran?;
    for (n, _) in guarded.iter().enumerate() {
        for slot in ['i', 'u', 'd'] {
            sqlx::query(&format!("DROP TRIGGER temp.\"{GUARD_PREFIX}{n}{slot}\""))
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(())
}

fn touched_core(message: String) -> AppError {
    AppError::Refused {
        kind: rushdino_common::error::RefusalKind::Conflict,
        code: "space_touched_core",
        message,
    }
}

async fn schema_objects(conn: &mut SqliteConnection) -> Result<Objects> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT name, type, tbl_name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(name, kind, table, sql)| (name, (kind, table, sql)))
        .collect())
}

async fn owned_objects(pool: &SqlitePool, id: &str) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT name FROM space_objects WHERE space_id = ?1")
            .bind(id)
            .fetch_all(pool)
            .await?,
    )
}

fn backup_path(db_path: &Path, id: &str) -> PathBuf {
    let stamp = chrono_stamp();
    let mut name = db_path.as_os_str().to_os_string();
    name.push(format!(".pre-uninstall-{id}-{stamp}"));
    PathBuf::from(name)
}

fn chrono_stamp() -> String {
    chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string()
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;

#[allow(dead_code)]
fn assert_send(ledger: &SpaceLedger) {
    fn is_send<T: Send>(_: T) {}
    is_send(ledger.install(""));
    is_send(ledger.uninstall(""));
    is_send(ledger.status());
    is_send(SpaceLedger::new(
        ledger.pool.clone(),
        Path::new(""),
        Vec::new(),
    ));
}
