//! Checking and staging a bundle, and applying it when the server starts. Applying moves the
//! state it replaces into `state-transfer/backups/<time>/` and journals every move, so a failure
//! (or a stop half-way) puts everything back, and `rushdino state undo` can bring it back later.

use std::{
    io::{self, BufReader},
    path::{Path, PathBuf},
};

use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use serde::{Deserialize, Serialize};
use sqlx::Connection;

use super::{
    bundle::{self, BundleKey, Entry, EntryReader, OpeningReader, FORMAT},
    classify::{self, TableClass},
    export::{
        open_copy, parse_table, portable_config, tables, Meta, BROWSER_MACHINE_KEYS, CONFIG_PATH,
        CREDENTIALS_PATH, DATABASE_PATH, HOME_PREFIX, MACHINE_KEYS, META_PATH,
    },
    linked, transfer_dir, Manifest, DIR,
};

/// Backups of replaced state that are kept; older ones are deleted.
const BACKUPS_KEPT: usize = 3;
const READY: &str = "ready";
const PENDING: &str = "pending.json";
const UNDO: &str = "undo.json";
const JOURNAL: &str = "journal.json";
const ABOUT: &str = "about.json";
const LAST_RESULT: &str = "last-result.json";
/// Where a backup keeps the hand-over record of the state it holds.
const HAND_OVER_PATH: &str = "transfer/hand-over.json";

/// A bundle that checked out and waits for the server's next start.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedImport {
    pub manifest: Manifest,
    /// What the operator should know: work turned off, folders this machine lacks, secrets kept.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Nothing was waiting.
    Nothing,
    /// The staged bundle replaced the state; the old one is in this backup.
    Imported { backup: String },
    /// A backup replaced the state; the state it replaced is in this backup.
    Restored { from: String, backup: String },
    /// Applying failed and everything was put back.
    Failed(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    manifest: Manifest,
    notes: Vec<String>,
    staged_at: String,
    /// The schema the staged database was migrated to: a build that knows less cannot open it.
    staged_schema: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndoRequest {
    backup: String,
}

/// What the last apply did, for `rushdino state status` and the desktop.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastResult {
    pub ok: bool,
    pub at: String,
    pub kind: String,
    pub backup: Option<String>,
    pub manifest: Option<Manifest>,
    pub notes: Vec<String>,
    pub error: Option<String>,
}

fn staging_dir(home: &Path) -> io::Result<PathBuf> {
    let dir = transfer_dir(home)?.join("staging");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn backups_dir(home: &Path) -> io::Result<PathBuf> {
    let dir = transfer_dir(home)?.join("backups");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn invalid(error: io::Error) -> AppError {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
            AppError::Validation(error.to_string())
        }
        _ => AppError::Io(error),
    }
}

/// Reads a bundle's manifest without its key.
pub fn inspect(bundle_path: &Path) -> Result<Manifest> {
    let mut file = BufReader::new(std::fs::File::open(bundle_path)?);
    let (header, _) = bundle::read_header(&mut file).map_err(invalid)?;
    Ok(header.manifest)
}

/// Whether the bundle opens with a passphrase (`rushdino state export`) rather than a one-time
/// key the desktop handed over with it.
pub fn needs_passphrase(bundle_path: &Path) -> Result<bool> {
    let mut file = BufReader::new(std::fs::File::open(bundle_path)?);
    let (header, _) = bundle::read_header(&mut file).map_err(invalid)?;
    Ok(matches!(header.kdf, bundle::Kdf::Pbkdf2Sha256 { .. }))
}

/// Refuses a bundle from a newer schema than this build knows.
fn check_schema(version: i64) -> Result<()> {
    let latest = rushdino_common::db::latest_schema_version();
    if version > latest {
        return Err(AppError::Validation(format!(
            "this bundle comes from a newer RushDino (database schema {version}); this server \
             knows schema {latest}. Update this server, then import again."
        )));
    }
    Ok(())
}

/// Opens, checks and unpacks the bundle at `bundle_path` into `home`'s staging, migrates its
/// database to this version's schema and moves its paths to `home`. The server applies it when
/// it next starts; nothing it runs on changes before then. A bundle staged earlier and not yet
/// applied is replaced.
/// Linked Spaces the bundle copies or clones land in the user's home folder.
pub async fn stage_import(home: &Path, bundle_path: &Path, key: BundleKey) -> Result<StagedImport> {
    let user_home = dirs::home_dir().and_then(|home| home.canonicalize().ok());
    stage_import_with(home, bundle_path, key, user_home.as_deref()).await
}

/// [`stage_import`], putting linked Spaces in `linked_parent`.
pub(super) async fn stage_import_with(
    home: &Path,
    bundle_path: &Path,
    key: BundleKey,
    linked_parent: Option<&Path>,
) -> Result<StagedImport> {
    let staging = staging_dir(home)?;
    let incoming = staging.join(format!("incoming-{}", uuid::Uuid::new_v4().simple()));
    let result = stage_into(home, bundle_path, key, &incoming, linked_parent).await;
    match result {
        Ok(staged) => {
            let ready = staging.join(READY);
            remove_if_present(&ready)?;
            remove_if_present(&staging.join(UNDO))?;
            std::fs::rename(&incoming, &ready)?;
            Ok(staged)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&incoming);
            Err(error)
        }
    }
}

async fn stage_into(
    home: &Path,
    bundle_path: &Path,
    key: BundleKey,
    incoming: &Path,
    linked_parent: Option<&Path>,
) -> Result<StagedImport> {
    let source = bundle_path.to_path_buf();
    let dest = incoming.to_path_buf();
    let (manifest, meta) = tokio::task::spawn_blocking(move || unpack(&source, key, &dest))
        .await
        .map_err(|error| AppError::Agent(error.to_string()))??;

    // The settings must load on this server, merged with its own machine settings.
    let live = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    let merged = merged_config(&std::fs::read_to_string(incoming.join(CONFIG_PATH))?, &live)?;
    let check = incoming.join("config/check.toml");
    std::fs::write(&check, &merged)?;
    let loaded = AppConfig::load_from_path(&check);
    std::fs::remove_file(&check)?;
    loaded?;
    let credentials = incoming.join(CREDENTIALS_PATH);
    if credentials.exists() {
        CredentialsConfig::load_from_path(&credentials)?;
    }

    let database = incoming.join(DATABASE_PATH);
    rushdino_common::db::migrate_copy(&database).await?;
    let target_home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let mut conn = open_copy(&database).await?;
    super::context::verify(&mut conn).await?;
    rewrite_paths(
        &mut conn,
        &meta.source_homes,
        &target_home.to_string_lossy(),
    )
    .await?;
    // Last, as it makes folders outside the staging: nothing after it refuses the bundle.
    let (linked_notes, _made) = linked::place(
        incoming,
        &meta.linked,
        linked_parent,
        &target_home,
        &mut conn,
    )
    .await?;
    let missing = missing_linked_folders(&mut conn).await?;
    conn.close().await?;

    let mut notes = linked_notes;
    if !manifest.hand_over {
        notes.push(
            "Telegram connections and routines start turned off here, because the source keeps \
             running; turn them on once the source no longer runs them."
                .to_owned(),
        );
        notes.push(
            "OpenAI and Anthropic sign-ins stay with the source; sign in again here if you use \
             them."
                .to_owned(),
        );
    } else {
        notes.push(format!(
            "{} handed its work over: Telegram, routines, event triggers, scheduled Dreaming and \
             the OpenAI and Anthropic sign-ins run here now.",
            manifest.server_name
        ));
    }
    if !manifest.secrets {
        notes.push("The bundle carries no secrets; this server keeps its own.".to_owned());
    }
    if meta.skipped_links > 0 {
        notes.push(format!(
            "{} symbolic links or special files were left out.",
            meta.skipped_links
        ));
    }
    for (name, path) in missing {
        notes.push(format!(
            "Space \"{name}\" links {path}, which this server does not have; add the folder or \
             remove the Space."
        ));
    }
    notes.push(
        "Coding CLIs (codex, claude, agy, opencode) keep their own sign-ins; sign in to them on \
         this server in Settings › Providers."
            .to_owned(),
    );
    let pending = Pending {
        manifest: manifest.clone(),
        notes: notes.clone(),
        staged_at: now(),
        staged_schema: rushdino_common::db::latest_schema_version(),
    };
    write_json(&incoming.join(PENDING), &pending)?;
    Ok(StagedImport { manifest, notes })
}

/// Decrypts the bundle into `dest`, refusing paths outside what a bundle may carry.
fn unpack(bundle_path: &Path, key: BundleKey, dest: &Path) -> Result<(Manifest, Meta)> {
    let mut file = BufReader::new(std::fs::File::open(bundle_path)?);
    let (header, raw) = bundle::read_header(&mut file).map_err(invalid)?;
    if header.format != FORMAT {
        return Err(AppError::Validation(format!(
            "this bundle has format {}; this server reads format {FORMAT}",
            header.format
        )));
    }
    check_schema(header.manifest.schema_version)?;
    let secret = bundle::derive(&header.kdf, &key).map_err(invalid)?;
    let mut entries =
        EntryReader::new(OpeningReader::new(file, &header, raw, &secret).map_err(invalid)?);
    std::fs::create_dir_all(dest)?;
    while let Some(entry) = entries.next_entry().map_err(invalid)? {
        let path = match &entry {
            Entry::File { path, .. } | Entry::Dir { path } => path.clone(),
        };
        if !allowed_in_bundle(&path) {
            return Err(AppError::Validation(format!(
                "the bundle holds `{path}`, which a state bundle never carries"
            )));
        }
        let target = dest.join(&path);
        match entry {
            Entry::Dir { .. } => std::fs::create_dir_all(&target)?,
            Entry::File { mode, .. } => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode((mode & 0o777) | 0o600);
                }
                #[cfg(not(unix))]
                let _ = mode;
                let mut out = io::BufWriter::new(options.open(&target)?);
                entries.copy_file(&mut out).map_err(invalid)?;
                io::Write::flush(&mut out)?;
            }
        }
    }
    let meta: Meta =
        serde_json::from_slice(&std::fs::read(dest.join(META_PATH)).map_err(|_| {
            AppError::Validation("the bundle has no description of its source".into())
        })?)
        .map_err(|error| {
            AppError::Validation(format!("the bundle's description is malformed: {error}"))
        })?;
    for required in [DATABASE_PATH, CONFIG_PATH] {
        if !dest.join(required).is_file() {
            return Err(AppError::Validation(format!(
                "the bundle has no `{required}`"
            )));
        }
    }
    if header.manifest.secrets != dest.join(CREDENTIALS_PATH).is_file() {
        return Err(AppError::Validation(
            "the bundle's secrets do not match its manifest".into(),
        ));
    }
    Ok((header.manifest, meta))
}

fn allowed_in_bundle(path: &str) -> bool {
    if [META_PATH, DATABASE_PATH, CONFIG_PATH, CREDENTIALS_PATH].contains(&path)
        || linked::allowed(path)
    {
        return true;
    }
    let mut steps = path.split('/');
    steps.next() == Some(HOME_PREFIX)
        && steps
            .next()
            .is_some_and(|dir| classify::CARRIED_DIRS.contains(&dir))
}

/// Moves every path under one of `old_homes` to the same place under `new_home`.
async fn rewrite_paths(
    conn: &mut sqlx::SqliteConnection,
    old_homes: &[String],
    new_home: &str,
) -> Result<()> {
    let present = tables(conn).await?;
    let mut old_homes: Vec<&String> = old_homes
        .iter()
        .filter(|old| !old.is_empty() && old.as_str() != new_home)
        .collect();
    // The longest first, so a home inside another is matched whole.
    old_homes.sort_by_key(|old| std::cmp::Reverse(old.len()));
    for (table, column) in classify::PATH_COLUMNS {
        if !present.iter().any(|name| name == table) {
            continue;
        }
        for old in &old_homes {
            sqlx::query(&format!(
                "UPDATE \"{table}\" SET \"{column}\" = ?2 || substr(\"{column}\", length(?1) + 1) \
                 WHERE \"{column}\" = ?1 OR substr(\"{column}\", 1, length(?1) + 1) = ?1 || '/'"
            ))
            .bind(old.as_str())
            .bind(new_home)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// Moves every path at or under `old` to the same place under `new`.
pub(super) async fn rewrite_prefix(
    conn: &mut sqlx::SqliteConnection,
    old: &str,
    new: &str,
) -> Result<()> {
    rewrite_paths(conn, &[old.to_owned()], new).await
}

/// Linked Spaces whose folder this machine does not have.
async fn missing_linked_folders(
    conn: &mut sqlx::SqliteConnection,
) -> Result<Vec<(String, String)>> {
    if !tables(conn).await?.iter().any(|name| name == "spaces") {
        return Ok(Vec::new());
    }
    let spaces: Vec<(String, String)> =
        sqlx::query_as("SELECT name, path FROM spaces WHERE managed = 0 ORDER BY name")
            .fetch_all(&mut *conn)
            .await?;
    Ok(spaces
        .into_iter()
        .filter(|(_, path)| !Path::new(path).is_dir())
        .collect())
}

/// The bundle's portable settings with this server's machine settings.
fn merged_config(bundle: &str, live: &str) -> Result<String> {
    let mut merged = portable_config(parse_table(bundle)?);
    let live = parse_table(live)?;
    for key in MACHINE_KEYS {
        if let Some(value) = live.get(*key) {
            merged.insert((*key).to_owned(), value.clone());
        }
    }
    if let Some(browser) = live.get("browser").and_then(toml::Value::as_table) {
        let kept: Vec<(String, toml::Value)> = BROWSER_MACHINE_KEYS
            .iter()
            .filter_map(|key| {
                browser
                    .get(*key)
                    .map(|value| ((*key).to_owned(), value.clone()))
            })
            .collect();
        if !kept.is_empty() {
            let target = merged
                .entry("browser")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(target) = target.as_table_mut() {
                target.extend(kept);
            }
        }
    }
    toml::to_string(&merged)
        .map_err(|error| AppError::Validation(format!("cannot write the settings: {error}")))
}

/// Asks the next start to bring back the newest backup an import or undo left, and returns its
/// name. A bundle staged and not yet applied is dropped.
pub fn stage_undo(home: &Path) -> Result<String> {
    let backups = backups_dir(home)?;
    let newest = list_backups(&backups)?
        .into_iter()
        .rev()
        .find(|name| journal_state(&backups.join(name)).as_deref() == Some("done"))
        .ok_or_else(|| AppError::NotFound("there is no earlier state to bring back".into()))?;
    let staging = staging_dir(home)?;
    remove_if_present(&staging.join(READY))?;
    write_json(
        &staging.join(UNDO),
        &UndoRequest {
            backup: newest.clone(),
        },
    )?;
    Ok(newest)
}

/// What the last apply did, if anything.
pub fn last_result(home: &Path) -> Option<LastResult> {
    let raw = std::fs::read(home.join(DIR).join(LAST_RESULT)).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// Whether an import or undo waits for the next start.
pub fn is_pending(home: &Path) -> bool {
    let staging = home.join(DIR).join("staging");
    staging.join(READY).join(PENDING).is_file() || staging.join(UNDO).is_file()
}

/// Applies what waits in `home`'s staging, before the server opens the database at `db_path`.
/// A failure puts the old state back and is recorded; only a failure to put it back is an error.
pub async fn apply_pending(home: &Path, db_path: &Path) -> Result<ApplyOutcome> {
    if !home.join(DIR).is_dir() {
        return Ok(ApplyOutcome::Nothing);
    }
    recover_interrupted(home)?;
    let staging = staging_dir(home)?;
    let backups = backups_dir(home)?;
    let ready = staging.join(READY);
    let (source, kind, manifest, notes) = if ready.join(PENDING).is_file() {
        let pending: Pending = read_json(&ready.join(PENDING))?;
        if pending.staged_schema > rushdino_common::db::latest_schema_version() {
            let error = format!(
                "the import was prepared by a newer RushDino (schema {}); update this server, \
                 then import again",
                pending.staged_schema
            );
            remove_if_present(&ready)?;
            write_last(
                home,
                LastResult {
                    ok: false,
                    at: now(),
                    kind: "import".into(),
                    backup: None,
                    manifest: Some(pending.manifest),
                    notes: pending.notes,
                    error: Some(error.clone()),
                },
            )?;
            return Ok(ApplyOutcome::Failed(error));
        }
        (
            ready.clone(),
            "import",
            Some(pending.manifest),
            pending.notes,
        )
    } else if staging.join(UNDO).is_file() {
        let undo: UndoRequest = read_json(&staging.join(UNDO))?;
        let source = backups.join(&undo.backup);
        if undo.backup.contains(['/', '\\']) || !source.is_dir() {
            std::fs::remove_file(staging.join(UNDO))?;
            return Ok(ApplyOutcome::Failed(format!(
                "backup `{}` is gone",
                undo.backup
            )));
        }
        (source, "undo", None, Vec::new())
    } else {
        return Ok(ApplyOutcome::Nothing);
    };
    let name = format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%d%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let backup = backups.join(&name);
    std::fs::create_dir_all(&backup)?;
    let mut journal = Journal::new(backup.join(JOURNAL));
    journal.save()?;
    let applied = replace_state(home, db_path, &source, &backup, &mut journal).await;
    let outcome = match applied {
        Ok(()) => {
            journal.state = "done".into();
            journal.save()?;
            write_json(
                &backup.join(ABOUT),
                &serde_json::json!({ "kind": kind, "at": now(), "manifest": manifest }),
            )?;
            match kind {
                "import" => remove_if_present(&ready)?,
                _ => {
                    std::fs::remove_file(staging.join(UNDO))?;
                    // Everything it held moved back into place.
                    let _ = std::fs::remove_dir_all(&source);
                }
            }
            rushdino_common::init::ensure_rushdino_dir_at(home)?;
            prune_backups(&backups)?;
            write_last(
                home,
                LastResult {
                    ok: true,
                    at: now(),
                    kind: kind.into(),
                    backup: Some(name.clone()),
                    manifest,
                    notes,
                    error: None,
                },
            )?;
            if kind == "import" {
                ApplyOutcome::Imported { backup: name }
            } else {
                let from = source
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ApplyOutcome::Restored { from, backup: name }
            }
        }
        Err(error) => {
            journal.roll_back()?;
            let _ = std::fs::remove_dir_all(&backup);
            if kind == "import" {
                remove_if_present(&ready)?;
            } else {
                std::fs::remove_file(staging.join(UNDO))?;
            }
            write_last(
                home,
                LastResult {
                    ok: false,
                    at: now(),
                    kind: kind.into(),
                    backup: None,
                    manifest,
                    notes,
                    error: Some(error.to_string()),
                },
            )?;
            ApplyOutcome::Failed(error.to_string())
        }
    };
    Ok(outcome)
}

/// Replaces the database, carried folders, settings and secrets in `home` with those in
/// `source`, moving what they replace into `backup`.
async fn replace_state(
    home: &Path,
    db_path: &Path,
    source: &Path,
    backup: &Path,
    journal: &mut Journal,
) -> Result<()> {
    let incoming_db = source.join(DATABASE_PATH);
    if !incoming_db.is_file() {
        return Err(AppError::Validation(
            "the staged state has no database".into(),
        ));
    }
    keep_server_identity(&incoming_db, db_path).await?;

    for suffix in ["", "-wal", "-shm"] {
        let live = suffixed(db_path, suffix);
        if live.exists() {
            journal.move_path(&live, &suffixed(&backup.join(DATABASE_PATH), suffix))?;
        }
    }
    for suffix in ["", "-wal", "-shm"] {
        let staged = suffixed(&incoming_db, suffix);
        if staged.exists() {
            journal.move_path(&staged, &suffixed(db_path, suffix))?;
        }
    }
    for dir in classify::CARRIED_DIRS {
        let live = home.join(dir);
        if live.exists() {
            journal.move_path(&live, &backup.join(HOME_PREFIX).join(dir))?;
        }
        let staged = source.join(HOME_PREFIX).join(dir);
        if staged.exists() {
            journal.move_path(&staged, &live)?;
        }
    }

    let config_path = home.join("config.toml");
    let staged_config = source.join(CONFIG_PATH);
    if staged_config.is_file() {
        let live = std::fs::read_to_string(&config_path).unwrap_or_default();
        let merged = merged_config(&std::fs::read_to_string(&staged_config)?, &live)?;
        if config_path.exists() {
            journal.move_path(&config_path, &backup.join(CONFIG_PATH))?;
        }
        journal.create(&config_path)?;
        let tmp = config_path.with_extension("import.tmp");
        std::fs::write(&tmp, merged)?;
        std::fs::rename(&tmp, &config_path)?;
    }

    let credentials_path = home.join("credentials.toml");
    let staged_credentials = source.join(CREDENTIALS_PATH);
    if staged_credentials.is_file() {
        let live = CredentialsConfig::load_from_path(&credentials_path)?;
        let mut incoming = CredentialsConfig::load_from_path(&staged_credentials)?;
        // This server's operator secret stays: its CLI and launcher sign with it.
        incoming.api_secret = live.api_secret.clone();
        if credentials_path.exists() {
            journal.move_path(&credentials_path, &backup.join(CREDENTIALS_PATH))?;
        }
        journal.create(&credentials_path)?;
        incoming.save_to_path(&credentials_path)?;
    }

    // A hand-over recorded here belongs to the state being replaced: the incoming state runs its
    // own work. An undo brings the record back with the state it belongs to.
    let record = super::hand_over::record_path(home);
    if record.exists() {
        journal.move_path(&record, &backup.join(HAND_OVER_PATH))?;
    }
    let staged_record = source.join(HAND_OVER_PATH);
    if staged_record.is_file() {
        journal.move_path(&staged_record, &record)?;
    }
    Ok(())
}

/// Copies this server's identity rows (paired desktops, connect codes) from the live database
/// into the incoming one, which carries none of its own, and leaves it as one file.
async fn keep_server_identity(incoming: &Path, live: &Path) -> Result<()> {
    let mut conn = open_copy(incoming).await?;
    let mut result = Ok(());
    if live.is_file() {
        sqlx::query("ATTACH DATABASE ?1 AS live")
            .bind(live.to_string_lossy().into_owned())
            .execute(&mut conn)
            .await?;
        result = async {
            copy_identity_rows(&mut conn).await?;
            super::context::keep_withdrawals(&mut conn).await
        }
        .await;
        sqlx::query("DETACH DATABASE live")
            .execute(&mut conn)
            .await?;
    }
    result?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut conn)
        .await?;
    sqlx::query("PRAGMA journal_mode = DELETE")
        .execute(&mut conn)
        .await?;
    conn.close().await?;
    Ok(())
}

async fn copy_identity_rows(conn: &mut sqlx::SqliteConnection) -> Result<()> {
    let present = tables(conn).await?;
    for (table, class) in classify::TABLES {
        if *class != TableClass::ServerIdentity || !present.iter().any(|name| name == table) {
            continue;
        }
        let columns: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT m.name FROM main.pragma_table_info('{table}') AS m \
             JOIN live.pragma_table_info('{table}') AS l ON l.name = m.name ORDER BY m.cid"
        ))
        .fetch_all(&mut *conn)
        .await
        .unwrap_or_default();
        sqlx::query(&format!("DELETE FROM main.\"{table}\""))
            .execute(&mut *conn)
            .await?;
        if columns.is_empty() {
            continue;
        }
        let list = columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        sqlx::query(&format!(
            "INSERT INTO main.\"{table}\" ({list}) SELECT {list} FROM live.\"{table}\""
        ))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The moves an apply made, saved before each one, so they can be undone after a failure or
/// a stop half-way.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    #[serde(skip)]
    path: PathBuf,
    state: String,
    steps: Vec<Step>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Step {
    Move { from: PathBuf, to: PathBuf },
    Create { path: PathBuf },
}

impl Journal {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: "applying".into(),
            steps: Vec::new(),
        }
    }

    fn load(path: &Path) -> Result<Self> {
        let mut journal: Self = read_json(path)?;
        journal.path = path.to_path_buf();
        Ok(journal)
    }

    fn save(&self) -> Result<()> {
        write_json(&self.path, self)
    }

    fn move_path(&mut self, from: &Path, to: &Path) -> Result<()> {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        self.steps.push(Step::Move {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
        self.save()?;
        if let Err(error) = move_path(from, to) {
            self.steps.pop();
            self.save()?;
            return Err(error.into());
        }
        Ok(())
    }

    fn create(&mut self, path: &Path) -> Result<()> {
        self.steps.push(Step::Create {
            path: path.to_path_buf(),
        });
        self.save()
    }

    /// Undoes every step, newest first.
    fn roll_back(&mut self) -> Result<()> {
        while let Some(step) = self.steps.pop() {
            match &step {
                Step::Create { path } => remove_if_present(path)?,
                Step::Move { from, to } => {
                    if to.exists() && !from.exists() {
                        move_path(to, from)?;
                    }
                }
            }
            self.save()?;
        }
        self.state = "rolled-back".into();
        self.save()
    }
}

fn journal_state(backup: &Path) -> Option<String> {
    Journal::load(&backup.join(JOURNAL))
        .ok()
        .map(|journal| journal.state)
}

/// Puts back what an apply that stopped half-way (the process was killed) had moved.
fn recover_interrupted(home: &Path) -> Result<()> {
    let backups = backups_dir(home)?;
    for name in list_backups(&backups)? {
        let path = backups.join(&name).join(JOURNAL);
        let Ok(mut journal) = Journal::load(&path) else {
            continue;
        };
        if journal.state != "applying" {
            continue;
        }
        journal.roll_back()?;
        let _ = std::fs::remove_dir_all(backups.join(&name));
        write_last(
            home,
            LastResult {
                ok: false,
                at: now(),
                kind: "import".into(),
                backup: None,
                manifest: None,
                notes: Vec::new(),
                error: Some(
                    "the server stopped while it applied an import; the state before it was put \
                     back"
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

fn list_backups(backups: &Path) -> Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(backups)?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    // Names start with the time, so they sort oldest first.
    names.sort();
    Ok(names)
}

fn prune_backups(backups: &Path) -> Result<()> {
    let finished: Vec<String> = list_backups(backups)?
        .into_iter()
        .filter(|name| journal_state(&backups.join(name)).as_deref() != Some("applying"))
        .collect();
    let excess = finished.len().saturating_sub(BACKUPS_KEPT);
    for old in &finished[..excess] {
        std::fs::remove_dir_all(backups.join(old))?;
    }
    Ok(())
}

/// Renames `from` to `to`; a file on another disk (a database kept outside the home) is copied.
fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if from.is_file() && error.kind() == io::ErrorKind::CrossesDevices => {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        }
        Err(error) => Err(error),
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    let result = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn write_last(home: &Path, result: LastResult) -> Result<()> {
    write_json(&transfer_dir(home)?.join(LAST_RESULT), &result)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let raw =
        serde_json::to_vec_pretty(value).map_err(|error| AppError::Agent(error.to_string()))?;
    let tmp = suffixed(path, ".tmp");
    std::fs::write(&tmp, raw)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    serde_json::from_slice(&std::fs::read(path)?)
        .map_err(|error| AppError::Validation(format!("{}: {error}", path.display())))
}
