//! Writing a bundle: a consistent copy of the database with what stays behind taken out, the
//! carried folders, the portable part of `config.toml` and the secrets.

use std::{
    collections::BTreeMap,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, CredentialsConfig, Result};
use sqlx::{
    sqlite::SqliteConnectOptions, ConnectOptions, Connection, SqliteConnection, SqlitePool,
};

use super::{
    bundle::{self, BundleKey, EntryWriter, SealingWriter},
    classify::{self, TableClass},
    hand_over::{self, HandOver},
    transfer_dir, Manifest,
};

/// What an export leaves out, and whether the source hands its work over.
#[derive(Debug, Clone)]
pub struct ExportOptions {
    /// Set only after both ends negotiate compressed frames.
    pub compress: bool,
    pub merge_hints: Option<super::MergeHints>,
    /// Carry API keys, bot tokens and connector sign-ins.
    pub secrets: bool,
    /// Carry traces and logs.
    pub traces: bool,
    /// The pause this export hands over: the bundle carries the work it stopped switched on,
    /// and the OpenAI and Anthropic sign-ins. Without one the copy starts with that work off.
    pub hand_over: Option<HandOver>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            compress: false,
            merge_hints: None,
            secrets: true,
            traces: true,
            hand_over: None,
        }
    }
}

/// `config.toml` keys that describe this machine, not the operator's choices: the receiving
/// server keeps its own.
pub(super) const MACHINE_KEYS: &[&str] = &[
    "host",
    "port",
    "log_level",
    "data_dir",
    "db_path",
    "security",
    "local_clis",
    "coding_agents",
    "web",
];
/// `[browser]` keys that name a program or a Chrome on this machine.
pub(super) const BROWSER_MACHINE_KEYS: &[&str] = &["cdp", "binary"];

/// Inside the bundle.
pub(super) const META_PATH: &str = "meta.json";
pub(super) const DATABASE_PATH: &str = "database/data.db";
pub(super) const CONFIG_PATH: &str = "config/config.toml";
pub(super) const CREDENTIALS_PATH: &str = "config/credentials.toml";
pub(super) const HOME_PREFIX: &str = "home";

/// Encrypted with the data: where the source's runtime home was, so an import can move the
/// paths under it to its own home.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Meta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_files: Vec<String>,
    pub source_homes: Vec<String>,
    pub skipped_links: u64,
    /// Legacy linked Space records carried by older bundles; ignored on import.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked: Vec<serde_json::Value>,
}

/// Writes a bundle of the state in `home`, whose database `live` is open, to `out`, and
/// returns its manifest. `server_name` names the source in the manifest.
pub async fn export_bundle(
    home: &Path,
    live: &SqlitePool,
    out: &Path,
    key: BundleKey,
    options: ExportOptions,
    server_name: String,
) -> Result<Manifest> {
    let work = WorkDir::new(
        transfer_dir(home)?.join(format!("export-{}", uuid::Uuid::new_v4().simple())),
    )?;
    let snapshot = work.0.join("data.db");
    sqlx::query("VACUUM INTO ?1")
        .bind(snapshot.to_string_lossy().into_owned())
        .execute(live)
        .await?;
    let prepared = prepare_snapshot(&snapshot, &options).await?;

    let config = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    let mut config = portable_config(parse_table(&config)?);
    let scheduled = options
        .hand_over
        .as_ref()
        .is_some_and(|paused| paused.dreaming_scheduled);
    // On hand-over copies, restore the paused schedule; on non-hand-over copies, keep Dreaming off.
    let dreaming = config
        .entry("dreaming")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if let Some(dreaming) = dreaming.as_table_mut() {
        dreaming.insert("scheduled".into(), toml::Value::Boolean(scheduled));
    }
    let config = toml::to_string(&config)
        .map_err(|error| AppError::Validation(format!("cannot write the settings: {error}")))?;
    let credentials = if options.secrets {
        let mut credentials = CredentialsConfig::load_from_path(&home.join("credentials.toml"))?;
        strip_server_secrets(&mut credentials, options.hand_over.is_some());
        Some(
            toml::to_string(&credentials).map_err(|error| {
                AppError::Validation(format!("cannot write the secrets: {error}"))
            })?,
        )
    } else {
        None
    };

    let home = home.to_path_buf();
    let out = out.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || -> Result<Manifest> {
        let (mut files, skipped_links) = carried_files(&home, &prepared.external_plugins)?;
        let kept_files = match options.merge_hints {
            Some(hints) if options.compress => hints.omit_existing(&mut files)?,
            _ => Vec::new(),
        };
        let mut source_homes = vec![home.to_string_lossy().into_owned()];
        if let Ok(real) = home.canonicalize() {
            let real = real.to_string_lossy().into_owned();
            if !source_homes.contains(&real) {
                source_homes.push(real);
            }
        }
        let meta = serde_json::to_vec(&Meta {
            kept_files,
            source_homes,
            skipped_links,
            linked: Vec::new(),
        })
        .map_err(|error| AppError::Agent(error.to_string()))?;
        let database_bytes = std::fs::metadata(&snapshot)?.len();
        let manifest = Manifest {
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            schema_version: prepared.schema_version,
            server_name,
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            secrets: credentials.is_some(),
            traces: options.traces,
            hand_over: options.hand_over.is_some(),
            files: files.iter().filter(|item| item.source.is_some()).count() as u64,
            file_bytes: files.iter().map(|item| item.size).sum(),
            database_bytes,
            counts: prepared.counts,
        };
        write_bundle(&out, &manifest, &key, options.compress, |entries| {
            put_bytes(entries, META_PATH, 0o600, &meta)?;
            put_file(entries, DATABASE_PATH, 0o600, &snapshot)?;
            put_bytes(entries, CONFIG_PATH, 0o600, config.as_bytes())?;
            if let Some(credentials) = &credentials {
                entries.set_sensitive(options.compress)?;
                put_bytes(entries, CREDENTIALS_PATH, 0o600, credentials.as_bytes())?;
                entries.set_sensitive(false)?;
            }
            for item in &files {
                match &item.source {
                    None => entries.dir(&item.path)?,
                    Some(source) => put_file(entries, &item.path, item.mode, source)?,
                }
            }
            Ok(())
        })?;
        Ok(manifest)
    })
    .await
    .map_err(|error| AppError::Agent(error.to_string()))??;
    drop(work);
    Ok(manifest)
}

/// A scratch folder removed when dropped.
struct WorkDir(PathBuf);

impl WorkDir {
    fn new(path: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_bundle(
    out: &Path,
    manifest: &Manifest,
    key: &BundleKey,
    compress: bool,
    fill: impl FnOnce(&mut EntryWriter<SealingWriter<io::BufWriter<std::fs::File>>>) -> io::Result<()>,
) -> Result<()> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = {
        let mut name = out.as_os_str().to_os_string();
        name.push(".partial");
        PathBuf::from(name)
    };
    let result = (|| -> io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = io::BufWriter::new(options.open(&partial)?);
        let (mut header, secret) = bundle::new_header(manifest.clone(), key);
        if compress {
            header.enable_compression();
        }
        let mut entries = EntryWriter::new(SealingWriter::create(file, &header, &secret)?);
        fill(&mut entries)?;
        let mut file = entries.finish()?.finish()?;
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        std::fs::rename(&partial, out)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    Ok(result?)
}

fn put_bytes(
    entries: &mut EntryWriter<impl io::Write>,
    path: &str,
    mode: u32,
    content: &[u8],
) -> io::Result<()> {
    entries.file(path, mode, content.len() as u64, &mut &content[..])
}

fn put_file(
    entries: &mut EntryWriter<impl io::Write>,
    path: &str,
    mode: u32,
    source: &Path,
) -> io::Result<()> {
    let mut file = std::fs::File::open(source)?;
    let size = file.metadata()?.len();
    entries.file(path, mode, size, &mut file)
}

/// One entry of a carried folder: a folder (`source` is `None`) or a file.
pub(super) struct Item {
    pub(super) path: String,
    pub(super) source: Option<PathBuf>,
    mode: u32,
    pub size: u64,
}

/// Every folder and file under the carried folders of `home`, and how many symbolic links were
/// left out (a link could point anywhere on this machine).
pub(super) fn carried_files(
    home: &Path,
    external_plugins: &[String],
) -> io::Result<(Vec<Item>, u64)> {
    let mut items = Vec::new();
    let mut skipped = 0;
    for dir in classify::CARRIED_DIRS {
        let root = home.join(dir);
        match std::fs::symlink_metadata(&root) {
            Ok(meta) if meta.is_dir() => {}
            _ => continue,
        }
        if *dir == "plugins" {
            // Ignore obsolete catalog copies, staging areas and unregistered folders.
            for id in external_plugins {
                if rushdino_common::skill_format::validate_name(id).is_err() {
                    continue;
                }
                let package = root.join(id);
                if std::fs::symlink_metadata(&package).is_ok_and(|meta| meta.is_dir()) {
                    walk(
                        &package,
                        &format!("{HOME_PREFIX}/plugins/{id}"),
                        &mut items,
                        &mut skipped,
                    )?;
                }
            }
            continue;
        }
        walk(
            &root,
            &format!("{}/{dir}", super::export::HOME_PREFIX),
            &mut items,
            &mut skipped,
        )?;
    }
    Ok((items, skipped))
}

fn walk(dir: &Path, path: &str, items: &mut Vec<Item>, skipped: &mut u64) -> io::Result<()> {
    items.push(Item {
        path: path.to_owned(),
        source: None,
        mode: 0o700,
        size: 0,
    });
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            *skipped += 1;
            continue;
        };
        let child = format!("{path}/{name}");
        let meta = std::fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            walk(&entry.path(), &child, items, skipped)?;
        } else if meta.is_file() {
            items.push(Item {
                path: child,
                source: Some(entry.path()),
                mode: file_mode(&meta),
                size: meta.len(),
            });
        } else {
            *skipped += 1;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn file_mode(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn file_mode(_meta: &std::fs::Metadata) -> u32 {
    0o644
}

pub(super) fn parse_table(text: &str) -> Result<toml::Table> {
    text.parse::<toml::Table>()
        .map_err(|error| AppError::Validation(format!("cannot read the settings: {error}")))
}

/// `config` without the keys that describe this machine.
pub(super) fn portable_config(mut config: toml::Table) -> toml::Table {
    for key in MACHINE_KEYS {
        config.remove(*key);
    }
    if let Some(browser) = config
        .get_mut("browser")
        .and_then(toml::Value::as_table_mut)
    {
        for key in BROWSER_MACHINE_KEYS {
            browser.remove(*key);
        }
    }
    config
}

/// Drops what belongs to this server: its API secret, and (unless the source hands its work
/// over) the OpenAI and Anthropic sign-ins, whose refresh tokens turn over on each use, so two
/// servers sharing one would log each other out.
pub(super) fn strip_server_secrets(credentials: &mut CredentialsConfig, hand_over: bool) {
    credentials.api_secret = None;
    if !hand_over {
        hand_over::drop_sign_ins(credentials);
    }
}

pub(super) struct Prepared {
    external_plugins: Vec<String>,
    pub schema_version: i64,
    pub counts: BTreeMap<String, i64>,
}

/// The kinds of data counted in the manifest.
pub(super) const COUNTED: &[(&str, &str)] = &[
    ("bots", "bots"),
    ("conversations", "conversations"),
    ("messages", "messages"),
    ("memory", "derived_records"),
    ("spaces", "spaces"),
    ("channels", "channels"),
    ("routines", "routines"),
    ("contextSources", "context_sources"),
    ("knowledgeRevisions", "policy_revisions"),
];

pub(super) async fn open_copy(path: &Path) -> Result<SqliteConnection> {
    Ok(SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(false)
        .disable_statement_logging()
        .connect()
        .await?)
}

pub(super) async fn tables(conn: &mut SqliteConnection) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// Takes out of the copy what stays behind, turns off the work only one server may do (this
/// source keeps running), counts what is left and compacts it.
async fn prepare_snapshot(path: &Path, options: &ExportOptions) -> Result<Prepared> {
    let mut conn = open_copy(path).await?;
    // A failed export discards this copy, so durable commits only add I/O. Keep the
    // rollback journal on disk to avoid holding a potentially large copy in memory.
    // Never apply this setting to the live pool.
    sqlx::query("PRAGMA synchronous = OFF")
        .execute(&mut conn)
        .await?;
    let mut tx = conn.begin().await?;
    let present = tables(&mut tx).await?;
    for table in &present {
        let drop_rows = match classify::class_of(table) {
            Some(TableClass::ServerIdentity | TableClass::RuntimeOnly) => true,
            Some(TableClass::Trace) => !options.traces,
            _ => false,
        };
        if drop_rows {
            sqlx::query(&format!("DELETE FROM \"{table}\""))
                .execute(&mut *tx)
                .await?;
        }
    }
    if let Some(paused) = &options.hand_over {
        // The source stopped this work for the move; the target runs it.
        hand_over::restore_in_copy(&mut tx, paused).await?;
    } else {
        // Two servers polling one Telegram bot take each other's updates, and a routine would
        // run twice: a copy starts with both off.
        if present
            .iter()
            .any(|table| table == "bot_telegram_connections")
        {
            sqlx::query(
                "UPDATE bot_telegram_connections SET enabled = 0, state = 'disconnected', \
                 pairing_code = NULL, pairing_expires_at = NULL",
            )
            .execute(&mut *tx)
            .await?;
        }
        if present.iter().any(|table| table == "routines") {
            sqlx::query("UPDATE routines SET enabled = 0")
                .execute(&mut *tx)
                .await?;
        }
        if present.iter().any(|table| table == "heartbeat_settings") {
            sqlx::query("UPDATE heartbeat_settings SET enabled=0")
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut counts = BTreeMap::new();
    for (label, table) in COUNTED {
        if present.iter().any(|name| name == table) {
            let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM \"{table}\""))
                .fetch_one(&mut *tx)
                .await?;
            counts.insert((*label).to_owned(), count);
        }
    }
    let external_plugins = if present.iter().any(|table| table == "installed_plugins") {
        sqlx::query_scalar("SELECT id FROM installed_plugins WHERE source <> 'catalog' ORDER BY id")
            .fetch_all(&mut *tx)
            .await?
    } else {
        Vec::new()
    };
    let schema_version = schema_version(&mut tx).await?;
    tx.commit().await?;
    // Deletes and updates can leave their old content in free pages, so compact again
    // before the database leaves the scratch directory.
    sqlx::query("VACUUM").execute(&mut conn).await?;
    sqlx::query("PRAGMA journal_mode = DELETE")
        .execute(&mut conn)
        .await?;
    conn.close().await?;
    Ok(Prepared {
        external_plugins,
        schema_version,
        counts,
    })
}

pub(super) async fn schema_version(conn: &mut SqliteConnection) -> Result<i64> {
    let version: Option<i64> =
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1")
            .fetch_one(&mut *conn)
            .await
            .map_err(|_| AppError::Validation("the database has no migration history".into()))?;
    version.ok_or_else(|| AppError::Validation("the database has no migration history".into()))
}
