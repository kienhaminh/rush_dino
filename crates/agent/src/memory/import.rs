//! The one-time import of the old Memory files into SQLite (docs/features/memory.md, One store).
//!
//! `MEMORY.md` and `memory/**/*.md` become General records, one per paragraph, with the file and
//! line as evidence; `agents/<id>/MEMORY.md` becomes that bot's first seat notes version and
//! `memory/agents/<id>/tasks.md` its task log rows. Each file is then renamed to
//! `<name>.imported`. The import runs once: its rows and a marker commit together, so a failure
//! leaves no row and every file as it was and the next start tries again, and after the marker no
//! file is read again, whoever writes one later. Files are renamed after the commit; one that
//! cannot be renamed stays where it is and is never read again either. Record ids and task keys
//! are derived from the source, so a retry never adds a row twice.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rushdino_common::{AppError, Result};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, SqlitePool, Transaction};
use walkdir::WalkDir;

use rushdino_common::text::truncate_chars;

const IMPORTED_SUFFIX: &str = "imported";

const TASK_ENTRY_MAX_CHARS: usize = 200;

/// Rejects an empty bot id or one with a path or control character.
fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.starts_with('.')
        || name.chars().any(char::is_control)
    {
        return Err(AppError::Validation(format!(
            "invalid agent name for memory import: {name:?}"
        )));
    }
    Ok(())
}

/// What one import moved into SQLite.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub files: usize,
    pub records: usize,
    pub seat_notes: usize,
    pub tasks: usize,
}

enum Source {
    General,
    SeatNotes(String),
    TaskLog(String),
}

struct Found {
    path: PathBuf,
    source: Source,
}

/// Imports every old Memory file under `home`, once; later calls do nothing.
pub async fn import_memory_files(pool: &SqlitePool, home: &Path) -> Result<ImportReport> {
    import_with(pool, home, |from, to| fs::rename(from, to)).await
}

async fn import_with(
    pool: &SqlitePool,
    home: &Path,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<ImportReport> {
    let mut report = ImportReport::default();
    let done: Option<i64> = sqlx::query_scalar("SELECT id FROM memory_file_import")
        .fetch_optional(pool)
        .await?;
    if done.is_some() {
        return Ok(report);
    }
    let found = find_files(home);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let done: Option<i64> = sqlx::query_scalar("SELECT id FROM memory_file_import")
        .fetch_optional(&mut *tx)
        .await?;
    if done.is_some() {
        return Ok(report);
    }
    for file in &found {
        let content = read_no_follow(&file.path)?;
        let relative = file
            .path
            .strip_prefix(home)
            .unwrap_or(&file.path)
            .to_string_lossy()
            .replace('\\', "/");
        match &file.source {
            Source::General => {
                report.records += import_general(&mut tx, &relative, &content).await?
            }
            Source::SeatNotes(bot) => {
                report.seat_notes += import_seat_notes(&mut tx, bot, &content).await?
            }
            Source::TaskLog(bot) => report.tasks += import_task_log(&mut tx, bot, &content).await?,
        }
    }

    sqlx::query("INSERT INTO memory_file_import (id, imported_at) VALUES (1, ?1)")
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    for file in &found {
        let target = imported_name(&file.path);
        if let Err(error) = rename(&file.path, &target) {
            tracing::warn!(%error, file = %file.path.display(), "imported a Memory file but could not rename it; it is never read again");
        }
    }
    report.files = found.len();
    Ok(report)
}

/// The file's text, refusing a link swapped in since it was found; a file that is not UTF-8 is
/// read lossily rather than failing every start.
fn read_no_follow(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(AppError::Validation(format!(
            "`{}` is not a regular file",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `<name>.imported`, or `<name>.imported-N` when an earlier import left one.
fn imported_name(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut target = path.with_file_name(format!("{name}.{IMPORTED_SUFFIX}"));
    let mut n = 2;
    while target.symlink_metadata().is_ok() {
        target = path.with_file_name(format!("{name}.{IMPORTED_SUFFIX}-{n}"));
        n += 1;
    }
    target
}

/// A regular file at `path`; a link is never followed out of the runtime home.
fn regular_file(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false)
}

fn is_markdown(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("md")
}

fn find_files(home: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    let root_memory = home.join("MEMORY.md");
    if regular_file(&root_memory) {
        found.push(Found {
            path: root_memory,
            source: Source::General,
        });
    }
    let memory_dir = home.join("memory");
    let bot_logs = memory_dir.join("agents");
    let mut general: Vec<PathBuf> = WalkDir::new(&memory_dir)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|entry| entry.path() != bot_logs)
        .flatten()
        .filter(|entry| entry.file_type().is_file() && is_markdown(entry.path()))
        .map(|entry| entry.into_path())
        .collect();
    general.sort();
    found.extend(general.into_iter().map(|path| Found {
        path,
        source: Source::General,
    }));
    for (dir, file, seat) in [
        (home.join("agents"), "MEMORY.md", true),
        (bot_logs, "tasks.md", false),
    ] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut bots: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| {
                let bot = entry.file_name().to_str()?.to_owned();
                validate_name(&bot).ok()?;
                let path = entry.path().join(file);
                regular_file(&path).then_some((bot, path))
            })
            .collect();
        bots.sort();
        found.extend(bots.into_iter().map(|(bot, path)| Found {
            path,
            source: if seat {
                Source::SeatNotes(bot)
            } else {
                Source::TaskLog(bot)
            },
        }));
    }
    found
}

fn stable_id(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    let digest: String = hash.finalize()[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("import-{digest}")
}

/// Paragraphs of `content` with their first line, leaving out headings-only paragraphs.
fn paragraphs(content: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut line = 1;
    for paragraph in content.split("\n\n") {
        let leading = paragraph.len() - paragraph.trim_start_matches('\n').len();
        let trimmed = paragraph.trim();
        let headings_only = trimmed
            .lines()
            .all(|text| text.trim_start().starts_with('#'));
        if !trimmed.is_empty() && !headings_only {
            out.push((line + leading, trimmed.to_owned()));
        }
        line += paragraph.matches('\n').count() + 2;
    }
    out
}

async fn import_general(
    tx: &mut Transaction<'_, Sqlite>,
    relative: &str,
    content: &str,
) -> Result<usize> {
    let now = Utc::now().to_rfc3339();
    let mut added = 0;
    for (line, text) in paragraphs(content) {
        let id = stable_id(&[relative, &line.to_string(), &text]);
        let evidence = serde_json::to_string(&[format!("operator file {relative}#L{line}")])
            .map_err(|error| AppError::Agent(error.to_string()))?;
        let result = sqlx::query(
            "INSERT OR IGNORE INTO derived_records (id, kind, subject, attribute, \
             claim_scope, polarity, tier, text, evidence_json, status, version, created_at, \
             updated_at, memory_scope) \
             VALUES (?1, 'memory', ?2, ?3, 'global', 'positive', 'long_term', ?4, ?5, \
             'active', 1, ?6, ?6, 'general')",
        )
        .bind(&id)
        .bind(relative)
        .bind(format!("line {line}"))
        .bind(&text)
        .bind(&evidence)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if result.rows_affected() > 0 {
            rushdino_context::sync_derived_record_by_id_in(tx, &id, None).await?;
            added += result.rows_affected() as usize;
        }
    }
    Ok(added)
}

async fn import_seat_notes(
    tx: &mut Transaction<'_, Sqlite>,
    bot: &str,
    content: &str,
) -> Result<usize> {
    if content.trim().is_empty() {
        return Ok(0);
    }
    let result = sqlx::query(
        "INSERT INTO bot_notes (bot_id, version, text, source, created_at) \
         SELECT ?1, 1, ?2, 'import', ?3 \
         WHERE NOT EXISTS (SELECT 1 FROM bot_notes WHERE bot_id = ?1)",
    )
    .bind(bot)
    .bind(content.trim())
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected() as usize)
}

/// Entries of an old `tasks.md`: `## <time>`, then `**Task**: …` and `**Outcome**: …`.
fn task_entries(content: &str) -> Vec<(String, String, String)> {
    content
        .split("\n## ")
        .filter_map(|block| {
            let block = block.trim_start_matches("## ");
            let (time, rest) = block.split_once('\n')?;
            let field = |name: &str| {
                rest.lines()
                    .find_map(|line| line.strip_prefix(&format!("**{name}**: ")))
                    .map(str::to_owned)
            };
            Some((
                time.trim().to_owned(),
                field("Task")?,
                field("Outcome").unwrap_or_default(),
            ))
        })
        .collect()
}

async fn import_task_log(
    tx: &mut Transaction<'_, Sqlite>,
    bot: &str,
    content: &str,
) -> Result<usize> {
    let mut added = 0;
    for (index, (time, task, outcome)) in task_entries(content).into_iter().enumerate() {
        let key = stable_id(&[bot, &index.to_string(), &time, &task]);
        let result = sqlx::query(
            "INSERT OR IGNORE INTO bot_task_log (bot_id, task, outcome, created_at, import_key) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(bot)
        .bind(truncate_chars(&task, TASK_ENTRY_MAX_CHARS))
        .bind(truncate_chars(&outcome, TASK_ENTRY_MAX_CHARS))
        .bind(&time)
        .bind(&key)
        .execute(&mut **tx)
        .await?;
        added += result.rows_affected() as usize;
    }
    Ok(added)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
