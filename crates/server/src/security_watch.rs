//! Notices changes to what steers the bots (sandbox plan GĐ0): `config.toml`,
//! `credentials.toml`, the skills folder, the bots' definitions and the chat roles; and to the
//! remote port's certificate, which desktops pin. Each pass
//! fingerprints every entry of a source, compares with what the last pass stored in
//! `security_watch_state`, and appends one security log event per changed source naming the
//! entries that were added, removed or changed. Values never reach the log, and the stored
//! fingerprints are hashes, so neither holds a secret.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use rushdino_common::{
    digest::sha256_hex,
    security_log::{self, NewEvent},
    Result,
};
use sqlx::SqlitePool;

/// How often the watch looks.
pub(crate) const EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Entry names a change event lists per kind; the rest are counted.
const LISTED: usize = 50;
/// Files of a watched folder fingerprinted; a folder larger than this is cut at it.
const MAX_FOLDER_FILES: usize = 5_000;

/// The bot columns that change what a bot does or may reach. Name, look and counters are left
/// out.
const BOT_COLUMNS: &[&str] = &[
    "system_prompt",
    "rules",
    "tools",
    "skills",
    "model",
    "model_tier",
    "effort",
    "profile_id",
    "inbox_enabled",
    "reports_to",
    "slug",
    "is_main",
];

/// Entry name -> short hash of its value.
type Fingerprint = BTreeMap<String, String>;

/// Where the files the watch reads live.
#[derive(Clone)]
pub(crate) struct Watched {
    pub config: PathBuf,
    pub credentials: PathBuf,
    pub skills: PathBuf,
    /// The remote port's certificate folder (`<home>/tls`).
    pub tls: PathBuf,
}

/// One pass over every source.
pub(crate) async fn run_once(pool: &SqlitePool, watched: &Watched) {
    let paths = watched.clone();
    let Ok((config, credentials, skills, tls)) = tokio::task::spawn_blocking(move || {
        (
            toml_file(&paths.config),
            toml_file(&paths.credentials),
            folder_files(&paths.skills),
            folder_files(&paths.tls),
        )
    })
    .await
    else {
        return;
    };
    let sources: [(&str, &str, Result<Fingerprint>); 6] = [
        ("config", "config.toml", config),
        ("credentials", "credentials.toml", credentials),
        ("skills", "skills", skills),
        ("bots", "bots", bots(pool).await),
        ("channel_roles", "chat roles", channel_roles(pool).await),
        ("tls", "remote certificate", tls),
    ];
    for (source, subject, fingerprint) in sources {
        match fingerprint {
            Ok(fingerprint) => {
                if let Err(error) = compare_and_store(pool, source, subject, fingerprint).await {
                    tracing::warn!(%error, source, "security watch pass not stored");
                }
            }
            Err(error) => tracing::warn!(%error, source, "security watch could not read"),
        }
    }
}

async fn compare_and_store(
    pool: &SqlitePool,
    source: &str,
    subject: &str,
    now: Fingerprint,
) -> Result<()> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT fingerprint FROM security_watch_state WHERE source = ?1")
            .bind(source)
            .fetch_optional(pool)
            .await?;
    let before: Option<Fingerprint> = stored.and_then(|text| serde_json::from_str(&text).ok());
    let event = match &before {
        None => Some(NewEvent::system(
            "watch_baseline",
            subject,
            serde_json::json!({ "entries": now.len() }),
        )),
        Some(before) => changes(before, &now)
            .map(|detail| NewEvent::system(&format!("{source}_changed"), subject, detail)),
    };
    let Some(event) = event else {
        return Ok(());
    };
    // The event first: a pass that stops between the two notices the change again.
    security_log::record(pool, event).await?;
    sqlx::query(
        "INSERT INTO security_watch_state (source, fingerprint, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (source) DO UPDATE SET fingerprint = excluded.fingerprint,
             updated_at = excluded.updated_at",
    )
    .bind(source)
    .bind(
        serde_json::Value::from(serde_json::Map::from_iter(
            now.into_iter()
                .map(|(key, hash)| (key, serde_json::Value::String(hash))),
        ))
        .to_string(),
    )
    .bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    .execute(pool)
    .await?;
    Ok(())
}

/// The entries added, removed and changed between two fingerprints; `None` when equal.
fn changes(before: &Fingerprint, now: &Fingerprint) -> Option<serde_json::Value> {
    let added: Vec<&String> = now
        .keys()
        .filter(|key| !before.contains_key(*key))
        .collect();
    let removed: Vec<&String> = before
        .keys()
        .filter(|key| !now.contains_key(*key))
        .collect();
    let changed: Vec<&String> = now
        .iter()
        .filter(|(key, value)| before.get(*key).is_some_and(|old| old != *value))
        .map(|(key, _)| key)
        .collect();
    if added.is_empty() && removed.is_empty() && changed.is_empty() {
        return None;
    }
    let mut detail = serde_json::Map::new();
    for (name, keys) in [("added", added), ("removed", removed), ("changed", changed)] {
        if keys.is_empty() {
            continue;
        }
        let total = keys.len();
        let listed: Vec<&String> = keys.into_iter().take(LISTED).collect();
        detail.insert(name.to_owned(), serde_json::json!(listed));
        if total > LISTED {
            detail.insert(format!("{name}More"), serde_json::json!(total - LISTED));
        }
    }
    Some(serde_json::Value::Object(detail))
}

fn short_hash(value: &str) -> String {
    sha256_hex(format!("rushdino-watch\0{value}"))[..16].to_owned()
}

/// Every leaf of a TOML file by its dotted key. A missing file has no entries; one that does not
/// parse is a single entry, so a change to it still shows.
fn toml_file(path: &Path) -> Result<Fingerprint> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Fingerprint::new()),
        Err(error) => return Err(error.into()),
    };
    let mut fingerprint = Fingerprint::new();
    match text.parse::<toml::Table>() {
        Ok(table) => flatten("", &toml::Value::Table(table), &mut fingerprint),
        Err(_) => {
            fingerprint.insert("(unparsed file)".to_owned(), short_hash(&text));
        }
    }
    Ok(fingerprint)
}

fn flatten(prefix: &str, value: &toml::Value, into: &mut Fingerprint) {
    match value {
        toml::Value::Table(table) if !table.is_empty() => {
            for (key, value) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, value, into);
            }
        }
        // An array is one entry: a reordered list is a change to that key.
        other => {
            into.insert(prefix.to_owned(), short_hash(&other.to_string()));
        }
    }
}

/// Every file under a folder by its relative path.
fn folder_files(root: &Path) -> Result<Fingerprint> {
    let mut fingerprint = Fingerprint::new();
    if !root.is_dir() {
        return Ok(fingerprint);
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let hash = if kind.is_symlink() {
                std::fs::read_link(&path)
                    .map(|target| short_hash(&format!("link:{}", target.display())))?
            } else {
                short_hash(&sha256_hex(std::fs::read(&path)?))
            };
            fingerprint.insert(relative, hash);
            if fingerprint.len() >= MAX_FOLDER_FILES {
                return Ok(fingerprint);
            }
        }
    }
    Ok(fingerprint)
}

/// Each bot's steering columns, as `<bot>.<column>`.
async fn bots(pool: &SqlitePool) -> Result<Fingerprint> {
    // One query per column keeps them plain; the bots table is small.
    let mut fingerprint = Fingerprint::new();
    for column in BOT_COLUMNS {
        let rows: Vec<(String, String)> = sqlx::query_as(&format!(
            "SELECT id, COALESCE(CAST({column} AS TEXT), '') FROM bots"
        ))
        .fetch_all(pool)
        .await?;
        for (bot, value) in rows {
            fingerprint.insert(format!("{bot}.{column}"), short_hash(&value));
        }
    }
    Ok(fingerprint)
}

/// Each bot's role in each chat, and each outside person's role.
async fn channel_roles(pool: &SqlitePool) -> Result<Fingerprint> {
    let mut fingerprint = Fingerprint::new();
    let seats: Vec<(String, String, String)> =
        sqlx::query_as("SELECT channel_id, bot_id, COALESCE(role, '') FROM channel_seats")
            .fetch_all(pool)
            .await?;
    for (channel, bot, role) in seats {
        fingerprint.insert(format!("seat:{channel}/{bot}"), short_hash(&role));
    }
    let people: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT platform, platform_user_id, COALESCE(role, '') FROM channel_participants",
    )
    .fetch_all(pool)
    .await?;
    for (platform, user, role) in people {
        fingerprint.insert(format!("person:{platform}/{user}"), short_hash(&role));
    }
    Ok(fingerprint)
}

#[cfg(test)]
#[path = "security_watch_tests.rs"]
mod tests;
