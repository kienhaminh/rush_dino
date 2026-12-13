//! Checking and staging a bundle, and applying it when the server starts. Applying moves the
//! state it replaces into `state-transfer/backups/<time>/` and journals every move, so a failure
//! (or a stop half-way) puts everything back, and `rushdino state undo` can bring it back later.
//! A bundle either replaces this server's state or is merged into it (`merge`, `merge_home`).

use std::{
    collections::HashSet,
    io::{self, BufReader},
    path::{Path, PathBuf},
};

use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use serde::{Deserialize, Serialize};
use sqlx::{ConnectOptions, Connection};

use super::{
    bundle::{self, BundleKey, Entry, EntryReader, OpeningReader, FORMAT},
    classify::{self, TableClass},
    export::{
        open_copy, parse_table, portable_config, tables, Meta, BROWSER_MACHINE_KEYS, CONFIG_PATH,
        CREDENTIALS_PATH, DATABASE_PATH, HOME_PREFIX, MACHINE_KEYS, META_PATH,
    },
    linked, merge,
    merge_home::{self, MoveLog},
    transfer_dir, Manifest, DIR,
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
/// In a backup a merge or the undo of one left: which carried files it stands for, listed in
/// [`FILES_LOG`]. A backup without it holds the carried folders whole.
const FILES_KEPT: &str = "files.json";
const FILES_LOG: &str = "files.log";
/// Where a merge builds the merged database, inside the staged bundle.
const MERGED_DATABASE: &str = "merged/data.db";

/// What an import does with the state this server has.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum ImportMode {
    /// The bundle's state takes the place of this server's.
    #[default]
    Replace,
    /// The bundle adds what this server lacks; nothing it has changes.
    Merge,
}

/// How a backup that a merge (or the undo of one) left relates to the carried files: they are
/// not swapped whole, only the logged paths moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum FilesKept {
    /// A merge added the logged paths to the live folders: the backup's state lacks them.
    Added,
    /// The backup holds the logged paths (under `home/`), which an undo took out.
    Held,
}

#[derive(Debug, Serialize, Deserialize)]
struct FilesMarker {
    kept: FilesKept,
}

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
    #[serde(default)]
    mode: ImportMode,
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

/// Where an import goes: the runtime home and the database the server runs on.
#[derive(Debug, Clone, Copy)]
pub struct ImportTarget<'a> {
    pub home: &'a Path,
    pub database: &'a Path,
    pub mode: ImportMode,
}

/// Opens, checks and unpacks the bundle at `bundle_path` into the target home's staging,
/// migrates its database to this version's schema and moves its paths to that home. The server
/// applies it (replacing its state, or merging the bundle into it) when it next starts; nothing
/// it runs on changes before then. A bundle staged earlier and not yet applied is replaced.
/// Linked Spaces the bundle copies or clones land in the user's home folder.
pub async fn stage_import(
    target: ImportTarget<'_>,
    bundle_path: &Path,
    key: BundleKey,
) -> Result<StagedImport> {
    let user_home = dirs::home_dir().and_then(|home| home.canonicalize().ok());
    stage_import_with(target, bundle_path, key, user_home.as_deref()).await
}

/// [`stage_import`], putting linked Spaces in `linked_parent`.
pub(super) async fn stage_import_with(
    target: ImportTarget<'_>,
    bundle_path: &Path,
    key: BundleKey,
    linked_parent: Option<&Path>,
) -> Result<StagedImport> {
    let home = target.home;
    let staging = staging_dir(home)?;
    let incoming = staging.join(format!("incoming-{}", uuid::Uuid::new_v4().simple()));
    let result = stage_into(target, bundle_path, key, &incoming, linked_parent).await;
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
    target: ImportTarget<'_>,
    bundle_path: &Path,
    key: BundleKey,
    incoming: &Path,
    linked_parent: Option<&Path>,
) -> Result<StagedImport> {
    let home = target.home;
    let merging = target.mode == ImportMode::Merge;
    let source = bundle_path.to_path_buf();
    let dest = incoming.to_path_buf();
    let check_home = home.to_path_buf();
    let (manifest, meta) = tokio::task::spawn_blocking(move || {
        let result = unpack(&source, key, &dest)?;
        super::inventory::verify(&check_home, &result.1.kept_files, merging)?;
        Ok::<_, AppError>(result)
    })
    .await
    .map_err(|error| AppError::Agent(error.to_string()))??;

    // The settings must load on this server, merged with its own.
    let live = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    let bundled = std::fs::read_to_string(incoming.join(CONFIG_PATH))?;
    let merged = if merging {
        merge_home::merge_config(&live, &bundled)?.0
    } else {
        merged_config(&bundled, &live)?
    };
    let check = incoming.join("config/check.toml");
    std::fs::write(&check, &merged)?;
    let loaded = AppConfig::load_from_path(&check);
    std::fs::remove_file(&check)?;
    loaded?;
    let credentials = incoming.join(CREDENTIALS_PATH);
    if credentials.exists() {
        CredentialsConfig::load_from_path(&credentials)?;
    }
    // Spaces this server already has keep their own row and folder in a merge.
    let kept_spaces = if merging {
        live_space_ids(target.database).await?
    } else {
        HashSet::new()
    };

    let database = incoming.join(DATABASE_PATH);
    rushdino_common::db::migrate_copy(&database).await?;
    migrate_staged_bot_files(incoming, &database).await?;
    let target_home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let mut conn = open_copy(&database).await?;
    if merging && target.database.is_file() {
        sqlx::query("ATTACH DATABASE ? AS src")
            .bind(target.database.to_string_lossy().as_ref())
            .execute(&mut conn)
            .await?;
        let identities = merge::reject_conflicting_bot_identities(&mut conn).await;
        sqlx::query("DETACH DATABASE src")
            .execute(&mut conn)
            .await?;
        identities?;
    }
    super::context::verify(&mut conn).await?;
    rewrite_paths(
        &mut conn,
        &meta.source_homes,
        &target_home.to_string_lossy(),
    )
    .await?;
    let mut notes = Vec::new();
    let placed: Vec<_> = meta
        .linked
        .iter()
        .filter(|record| {
            let kept = kept_spaces.contains(&record.id);
            if kept && record.mode != linked::LinkedMode::Leave {
                notes.push(format!(
                    "Space \"{}\" is already on this server; it keeps its own folder.",
                    record.name
                ));
            }
            !kept
        })
        .cloned()
        .collect();
    // Last, as it makes folders outside the staging: nothing after it refuses the bundle.
    let (linked_notes, _made) =
        linked::place(incoming, &placed, linked_parent, &target_home, &mut conn).await?;
    let missing: Vec<(String, String)> = missing_linked_folders(&mut conn)
        .await?
        .into_iter()
        .filter(|(id, _, _)| !kept_spaces.contains(id))
        .map(|(_, name, path)| (name, path))
        .collect();
    conn.close().await?;

    notes.extend(linked_notes);
    if merging {
        notes.extend(merge_staged_notes(&manifest));
    } else if !manifest.hand_over {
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
    if !manifest.secrets && !merging {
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
    notes.push("CLI sign-ins stay on each computer.".to_owned());
    let pending = Pending {
        manifest: manifest.clone(),
        notes: notes.clone(),
        staged_at: now(),
        staged_schema: rushdino_common::db::latest_schema_version(),
        mode: target.mode,
    };
    write_json(&incoming.join(PENDING), &pending)?;
    Ok(StagedImport { manifest, notes })
}

/// What a merge of `manifest`'s bundle will do with the work only one server may run.
fn merge_staged_notes(manifest: &Manifest) -> Vec<String> {
    let mut notes = Vec::new();
    if manifest.hand_over {
        notes.push(format!(
            "{} handed its work over: its Telegram connections, routines and event triggers run \
             here, except where this server has its own.",
            manifest.server_name
        ));
    } else {
        notes.push(format!(
            "Telegram connections and routines that come from {} start turned off here; this \
             server's own stay as they are.",
            manifest.server_name
        ));
        notes.push(format!(
            "OpenAI and Anthropic sign-ins stay with {}.",
            manifest.server_name
        ));
    }
    notes
}

/// The Spaces the database at `database` has, read without disturbing the server running on it.
async fn live_space_ids(database: &Path) -> Result<HashSet<String>> {
    if !database.is_file() {
        return Ok(HashSet::new());
    }
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .read_only(true)
        .connect()
        .await?;
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM spaces")
        .fetch_all(&mut conn)
        .await
        .unwrap_or_default();
    conn.close().await?;
    Ok(ids.into_iter().collect())
}

/// Decrypts the bundle into `dest`, refusing paths outside what a bundle may carry.
fn unpack(bundle_path: &Path, key: BundleKey, dest: &Path) -> Result<(Manifest, Meta)> {
    let mut file = BufReader::new(std::fs::File::open(bundle_path)?);
    let (header, raw) = bundle::read_header(&mut file).map_err(invalid)?;
    if !matches!(header.format, FORMAT | bundle::COMPRESSED_FORMAT) {
        return Err(AppError::Validation(format!(
            "this bundle has format {}; this server reads formats 1 and 2",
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

/// Linked Spaces whose folder this machine does not have: id, name and path.
async fn missing_linked_folders(
    conn: &mut sqlx::SqliteConnection,
) -> Result<Vec<(String, String, String)>> {
    if !tables(conn).await?.iter().any(|name| name == "spaces") {
        return Ok(Vec::new());
    }
    let spaces: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, path FROM spaces WHERE managed = 0 ORDER BY name")
            .fetch_all(&mut *conn)
            .await?;
    Ok(spaces
        .into_iter()
        .filter(|(_, _, path)| !Path::new(path).is_dir())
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
    let (source, kind, manifest, mut notes) = if ready.join(PENDING).is_file() {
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
        let kind = match pending.mode {
            ImportMode::Replace => "import",
            ImportMode::Merge => "merge",
        };
        (ready.clone(), kind, Some(pending.manifest), pending.notes)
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
    let applied = match kind {
        "merge" => {
            merge_state(home, db_path, &source, &backup, &mut journal)
                .await
                .map(|merged| {
                    // What the merge did leads; what staging found follows.
                    notes.splice(0..0, merged);
                    true
                })
        }
        _ => replace_state(home, db_path, &source, &backup, &mut journal).await,
    };
    let outcome = match applied {
        Ok(emptied) => {
            journal.state = "done".into();
            journal.save()?;
            write_json(
                &backup.join(ABOUT),
                &serde_json::json!({ "kind": kind, "at": now(), "manifest": manifest }),
            )?;
            match kind {
                "undo" => {
                    std::fs::remove_file(staging.join(UNDO))?;
                    // Everything it held moved back into place, unless a path it held was taken
                    // here meanwhile: then it stays until it is pruned.
                    if emptied {
                        let _ = std::fs::remove_dir_all(&source);
                    }
                }
                _ => remove_if_present(&ready)?,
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
            if kind != "undo" {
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
            if kind == "undo" {
                std::fs::remove_file(staging.join(UNDO))?;
            } else {
                remove_if_present(&ready)?;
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
/// `source`, moving what they replace into `backup`. Returns whether everything `source` held
/// moved into place.
async fn replace_state(
    home: &Path,
    db_path: &Path,
    source: &Path,
    backup: &Path,
    journal: &mut Journal,
) -> Result<bool> {
    let incoming_db = source.join(DATABASE_PATH);
    if !incoming_db.is_file() {
        return Err(AppError::Validation(
            "the staged state has no database".into(),
        ));
    }
    keep_server_identity(&incoming_db, db_path).await?;

    swap_database(db_path, &incoming_db, backup, journal)?;
    let emptied = match read_json::<FilesMarker>(&source.join(FILES_KEPT)).ok() {
        None => {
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
            true
        }
        // Undoing a merge takes out the files it added; the backup holds them.
        Some(FilesMarker {
            kept: FilesKept::Added,
        }) => {
            let mut log = journal.moved_paths(home, &backup.join(HOME_PREFIX), backup)?;
            for rel in merge_home::logged(&source.join(FILES_LOG))? {
                if std::fs::symlink_metadata(home.join(&rel)).is_ok() {
                    log.move_rel(&rel)?;
                }
            }
            write_json(
                &backup.join(FILES_KEPT),
                &FilesMarker {
                    kept: FilesKept::Held,
                },
            )?;
            true
        }
        // Undoing that undo puts them back.
        Some(FilesMarker {
            kept: FilesKept::Held,
        }) => {
            let held = source.join(HOME_PREFIX);
            let mut log = journal.moved_paths(&held, home, backup)?;
            let mut emptied = true;
            for rel in merge_home::logged(&source.join(FILES_LOG))? {
                if std::fs::symlink_metadata(held.join(&rel)).is_err() {
                    continue;
                }
                if std::fs::symlink_metadata(home.join(&rel)).is_ok() {
                    emptied = false;
                    continue;
                }
                log.move_rel(&rel)?;
            }
            write_json(
                &backup.join(FILES_KEPT),
                &FilesMarker {
                    kept: FilesKept::Added,
                },
            )?;
            emptied
        }
    };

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
    Ok(emptied)
}

/// Database upgrades record pending legacy bot file rekeys. Apply them inside
/// the isolated staged home before either a restore or merge can move its files.
pub(super) async fn migrate_staged_bot_files(source: &Path, database: &Path) -> Result<()> {
    let home = source.join(HOME_PREFIX);
    std::fs::create_dir_all(&home)?;
    let credentials = source.join(CREDENTIALS_PATH);
    let staged_credentials = home.join("credentials.toml");
    let has_credentials = credentials.is_file();
    if has_credentials {
        std::fs::rename(&credentials, &staged_credentials)?;
    }
    let result = async {
        let pool = rushdino_common::db::init_pool(database).await?;
        let result = rushdino_common::bot_files::migrate(&home, &pool).await;
        pool.close().await;
        result
    }
    .await;
    if has_credentials {
        std::fs::rename(&staged_credentials, &credentials)?;
    }
    result
}

/// Moves the live database at `db_path` into `backup` and `incoming` into its place.
fn swap_database(
    db_path: &Path,
    incoming: &Path,
    backup: &Path,
    journal: &mut Journal,
) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let live = suffixed(db_path, suffix);
        if live.exists() {
            journal.move_path(&live, &suffixed(&backup.join(DATABASE_PATH), suffix))?;
        }
    }
    for suffix in ["", "-wal", "-shm"] {
        let staged = suffixed(incoming, suffix);
        if staged.exists() {
            journal.move_path(&staged, &suffixed(db_path, suffix))?;
        }
    }
    Ok(())
}

/// Merges the staged bundle in `source` into the state in `home`: the database gets the rows it
/// lacks, the carried folders the files they lack, the settings and secrets what they lack.
/// What it changes is moved into `backup` first (the database, settings and secrets whole; the
/// files it adds are listed), so an undo brings this server's state back as it was. Returns
/// what the merge did, for the operator.
async fn merge_state(
    home: &Path,
    db_path: &Path,
    source: &Path,
    backup: &Path,
    journal: &mut Journal,
) -> Result<Vec<String>> {
    let incoming_db = source.join(DATABASE_PATH);
    if !incoming_db.is_file() {
        return Err(AppError::Validation(
            "the staged state has no database".into(),
        ));
    }
    // Built from a copy of the live database, which nothing has open yet: the bundle's rows go
    // into the copy, and the copy takes the live one's place.
    let merged_db = source.join(MERGED_DATABASE);
    if let Some(parent) = merged_db.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let database = if db_path.is_file() {
        for suffix in ["", "-wal"] {
            let live = suffixed(db_path, suffix);
            if live.exists() {
                std::fs::copy(&live, suffixed(&merged_db, suffix))?;
            }
        }
        // Both at this version's schema before their rows meet.
        rushdino_common::db::migrate_copy(&merged_db).await?;
        rushdino_common::db::migrate_copy(&incoming_db).await?;
        let mut conn = open_copy(&merged_db).await?;
        sqlx::query("ATTACH DATABASE ?1 AS src")
            .bind(incoming_db.to_string_lossy().into_owned())
            .execute(&mut conn)
            .await?;
        let merged = merge::merge_database(&mut conn).await;
        sqlx::query("DETACH DATABASE src")
            .execute(&mut conn)
            .await?;
        let merged = merged?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&mut conn)
            .await?;
        sqlx::query("PRAGMA journal_mode = DELETE")
            .execute(&mut conn)
            .await?;
        conn.close().await?;
        merged
    } else {
        std::fs::rename(&incoming_db, &merged_db)?;
        merge::DatabaseMerge::default()
    };
    let meta: Meta = read_json(&source.join(META_PATH))?;
    super::inventory::verify(home, &meta.kept_files, true)?;
    swap_database(db_path, &merged_db, backup, journal)?;
    let mut files = {
        let mut log = journal.moved_paths(&source.join(HOME_PREFIX), home, backup)?;
        merge_home::merge_files(&source.join(HOME_PREFIX), home, &mut log)?
    };
    files.kept += meta.kept_files.len() as u64;
    write_json(
        &backup.join(FILES_KEPT),
        &FilesMarker {
            kept: FilesKept::Added,
        },
    )?;

    let config_path = home.join("config.toml");
    let staged_config = source.join(CONFIG_PATH);
    let mut settings = Vec::new();
    if staged_config.is_file() {
        let live = std::fs::read_to_string(&config_path).unwrap_or_default();
        let (merged, filled) =
            merge_home::merge_config(&live, &std::fs::read_to_string(&staged_config)?)?;
        settings = filled;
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
    let mut secrets = Vec::new();
    if staged_credentials.is_file() {
        let live = std::fs::read_to_string(&credentials_path).unwrap_or_default();
        let (merged, filled) =
            merge_home::merge_credentials(&live, &std::fs::read_to_string(&staged_credentials)?)?;
        let merged: CredentialsConfig = toml::from_str(&merged)
            .map_err(|error| AppError::Validation(format!("cannot read the secrets: {error}")))?;
        secrets = filled;
        if credentials_path.exists() {
            journal.move_path(&credentials_path, &backup.join(CREDENTIALS_PATH))?;
        }
        journal.create(&credentials_path)?;
        merged.save_to_path(&credentials_path)?;
    }

    // This server keeps its own hand-over record; the backup holds a copy, so an undo, which
    // swaps records, leaves it as it is.
    let record = super::hand_over::record_path(home);
    if record.is_file() {
        let kept = backup.join(HAND_OVER_PATH);
        if let Some(parent) = kept.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&record, &kept)?;
    }
    Ok(merge::notes(&database, files, &settings, &secrets))
}

/// Copies this server's identity rows (paired desktops, connect codes) from the live database
/// into the incoming one, which carries none of its own, and leaves it as one file.
async fn keep_server_identity(incoming: &Path, live: &Path) -> Result<()> {
    let mut conn = open_copy(incoming).await?;
    // A grant is bound to this server's previous catalog. Never attach it to a
    // replacement catalog, even when both happen to use the same Space ID.
    let present = tables(&mut conn).await?;
    if present.iter().any(|name| name == "space_local_grants") {
        sqlx::query("DELETE FROM space_local_grants")
            .execute(&mut conn)
            .await?;
    }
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
        if *class != TableClass::ServerIdentity
            || *table == "space_local_grants"
            || !present.iter().any(|name| name == table)
        {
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
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    Create {
        path: PathBuf,
    },
    /// Paths moved one by one from `from` to `to`, as listed in `log`.
    MovedPaths {
        from: PathBuf,
        to: PathBuf,
        log: PathBuf,
    },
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

    /// Starts moving paths one by one from `from` to `to`, listed in `backup`'s files log.
    fn moved_paths(&mut self, from: &Path, to: &Path, backup: &Path) -> Result<MoveLog> {
        let log = backup.join(FILES_LOG);
        self.steps.push(Step::MovedPaths {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            log: log.clone(),
        });
        self.save()?;
        Ok(MoveLog::create(&log, from, to)?)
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
                Step::MovedPaths { from, to, log } => {
                    for rel in merge_home::logged(log)?.iter().rev() {
                        let (moved, back) = (to.join(rel), from.join(rel));
                        if std::fs::symlink_metadata(&moved).is_ok()
                            && std::fs::symlink_metadata(&back).is_err()
                        {
                            if let Some(parent) = back.parent() {
                                std::fs::create_dir_all(parent)?;
                            }
                            move_path(&moved, &back)?;
                        }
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
pub(super) fn move_path(from: &Path, to: &Path) -> io::Result<()> {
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
