//! One-time import of the old Space packages' data into folder Spaces (users' databases are
//! migrated, never reset). The package tables exist only where a package was installed, so this
//! runs in Rust at startup instead of in a SQL migration:
//!
//! - Build projects and Research projects become Spaces (one per folder); memory scoped to the old
//!   project id is rescoped to the Space.
//! - Build Sessions, Research experiments and papers become Results of their Space. Their
//!   conversations, missions, worktrees and branches stay as they are. A session whose project the
//!   operator removed gets no Space back: removing the project took the bots' access away.
//! - A Design file whose folder is named `*.canvas` inside a Space becomes a canvas of that Space,
//!   keeping its conversation and mission. Any other Design file is listed with its chat in the
//!   Results of the Space around it, or, outside every Space, its own folder (where its bots
//!   already worked) becomes a Space. Nothing on disk is renamed, and no folder above a design
//!   folder is opened to the bots.
//! - Office pages stay in `office_pages` untouched (the operator's decision).
//!
//! A copy of the database is saved first (under a temporary name, renamed once complete). The
//! old tables keep all their rows, read by nothing from now on, for a later version to drop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

use super::{folders, insert_space, kinds, now_iso};

/// The tables this import reads. They are kept as they are after the import.
const IMPORTED_TABLES: &[&str] = &[
    "build_runs",
    "build_threads",
    "build_sessions",
    "build_repos",
    "research_runs",
    "research_papers",
    "research_experiments",
    "research_projects",
    "design_files",
];

const SOURCE: &str = "packages";

const BACKUP_PREFIX: &str = "data-before-folder-spaces-";

/// Memory columns that hold `project:<id>` scopes, rescoped to the Space made from that project.
const SCOPE_COLUMNS: &[(&str, &str)] = &[
    ("derived_records", "memory_scope"),
    ("dream_sim_entries", "target_scope"),
    ("dream_learning_agenda", "target_scope"),
    ("dream_research_briefs", "target_scope"),
];

/// Longest copy of a run's log or metric series kept in a Result's summary.
const MAX_DETAIL_CHARS: usize = 2000;

/// The column `name` as text, or `None` when it is null or the table never had it.
fn text(row: &sqlx::sqlite::SqliteRow, name: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(name)
        .ok()
        .flatten()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn clipped(value: &str) -> String {
    match value.char_indices().nth(MAX_DETAIL_CHARS) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    }
}

/// `path` resolved, so a folder registered twice, or through a link, makes one Space; the path
/// as stored when it no longer resolves.
fn canonical_or_stored(path: &str) -> String {
    Path::new(path)
        .canonicalize()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned())
}

/// The database copy an earlier, failed start already made, if any.
fn earlier_backup(data_dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(data_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(BACKUP_PREFIX) && name.ends_with(".db"))
        })
}

async fn table_exists(pool: &SqlitePool, name: &str) -> Result<bool> {
    let found: Option<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(name)
            .fetch_optional(pool)
            .await?;
    Ok(found.is_some())
}

/// Imports the old package tables once. `data_dir` is the runtime home: the database copy goes
/// there, and no Space may be made inside it.
pub(crate) async fn import_legacy_spaces(pool: &SqlitePool, data_dir: &Path) -> Result<()> {
    let done: Option<String> =
        sqlx::query_scalar("SELECT source FROM space_legacy_imports WHERE source = ?1")
            .bind(SOURCE)
            .fetch_optional(pool)
            .await?;
    if done.is_some() {
        return Ok(());
    }
    let mut present = Vec::new();
    for table in IMPORTED_TABLES {
        if table_exists(pool, table).await? {
            present.push(*table);
        }
    }
    if !present.is_empty() {
        let backup = match earlier_backup(data_dir) {
            Some(backup) => backup,
            None => {
                let stem = format!(
                    "{BACKUP_PREFIX}{}-{}",
                    chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ"),
                    &Uuid::new_v4().simple().to_string()[..8]
                );
                // Written under a temporary name: a copy cut short by a crash is never taken
                // for a finished one by the next start.
                let partial = data_dir.join(format!("{stem}.db.partial"));
                let backup = data_dir.join(format!("{stem}.db"));
                sqlx::query("VACUUM INTO ?1")
                    .bind(partial.to_string_lossy().into_owned())
                    .execute(pool)
                    .await?;
                std::fs::rename(&partial, &backup)?;
                backup
            }
        };
        tracing::info!(backup = %backup.display(), "importing old Space packages into folder Spaces");
    }
    let has = |table: &str| present.contains(&table);

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut project_spaces: HashMap<String, String> = HashMap::new();
    for (table, enabled) in [
        ("build_repos", has("build_repos")),
        ("research_projects", has("research_projects")),
    ] {
        if !enabled {
            continue;
        }
        let rows = sqlx::query(&format!(
            "SELECT id, name, path FROM {table} ORDER BY created_at ASC"
        ))
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let old_id: String = row.try_get("id")?;
            let name: String = row.try_get("name")?;
            let path = canonical_or_stored(&row.try_get::<String, _>("path")?);
            let space = insert_space(&mut tx, &name, None, &path).await?;
            sqlx::query("UPDATE mission_folders SET space_id = ?1 WHERE space_id = ?2")
                .bind(&space.id)
                .bind(&old_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE bot_task_log SET space_id = ?1 WHERE space_id = ?2")
                .bind(&space.id)
                .bind(&old_id)
                .execute(&mut *tx)
                .await?;
            for (scoped, column) in SCOPE_COLUMNS {
                sqlx::query(&format!(
                    "UPDATE {scoped} SET {column} = ?1 WHERE {column} = ?2"
                ))
                .bind(format!("project:{}", space.id))
                .bind(format!("project:{old_id}"))
                .execute(&mut *tx)
                .await?;
            }
            project_spaces.insert(old_id, space.id);
        }
    }

    if has("build_sessions") {
        import_build_sessions(
            &mut tx,
            &project_spaces,
            has("build_threads"),
            has("build_runs"),
        )
        .await?;
    }
    if has("research_experiments") {
        import_experiments(&mut tx, &project_spaces, has("research_runs")).await?;
    }
    if has("research_papers") {
        import_papers(&mut tx, &project_spaces).await?;
    }
    if has("design_files") {
        import_design_files(&mut tx, data_dir).await?;
    }
    sqlx::query("INSERT INTO space_legacy_imports (source, imported_at) VALUES (?1, ?2)")
        .bind(SOURCE)
        .bind(now_iso())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn insert_result(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    space_id: &str,
    title: &str,
    url: Option<&str>,
    summary: &str,
    conversation_id: Option<&str>,
    created_at: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO space_results (id, space_id, title, url, summary, conversation_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(space_id)
    .bind(title)
    .bind(url)
    .bind(summary.trim())
    .bind(conversation_id)
    .bind(created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The Space for an old project id, or, for a session that lost its project, its folder.
async fn space_for(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
    project_id: Option<&str>,
    folder: Option<&str>,
) -> Result<Option<String>> {
    if let Some(space) = project_id.and_then(|id| project_spaces.get(id)) {
        return Ok(Some(space.clone()));
    }
    let Some(folder) = folder.filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    Ok(sqlx::query_scalar("SELECT id FROM spaces WHERE path = ?1")
        .bind(folder)
        .fetch_optional(&mut **tx)
        .await?)
}

async fn import_build_sessions(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
    with_threads: bool,
    with_runs: bool,
) -> Result<()> {
    let sessions = sqlx::query(
        "SELECT * FROM build_sessions ORDER BY created_at ASC",
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in sessions {
        let id: String = row.try_get("id")?;
        let repo_id: Option<String> = row.try_get("repo_id")?;
        let repo_path: String = row.try_get("repo_path")?;
        let folder = canonical_or_stored(&repo_path);
        let Some(space) = space_for(tx, project_spaces, repo_id.as_deref(), Some(&folder)).await?
        else {
            // The operator removed this session's project, which took the bots' access to its
            // folder away; it gets no Space back. Its row stays in build_sessions.
            continue;
        };
        let title: String = row.try_get("title")?;
        let branch: Option<String> = row.try_get("branch_name")?;
        let base: String = row.try_get("base_branch")?;
        let status: String = row.try_get("status")?;
        let mut summary: String = row.try_get("summary")?;
        summary.push_str(&format!("\n\nBuild Session ({status})"));
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            summary.push_str(&format!(", branch {branch} from {base}"));
        }
        if let Some(worktree) = text(&row, "worktree_path") {
            summary.push_str(&format!("\nWorktree: {worktree}"));
        }
        if with_threads {
            let threads: Vec<String> = sqlx::query_scalar(
                "SELECT name FROM build_threads WHERE session_id = ?1 ORDER BY position, created_at",
            )
            .bind(&id)
            .fetch_all(&mut **tx)
            .await?;
            if !threads.is_empty() {
                summary.push_str(&format!("\nThreads: {}", threads.join(", ")));
            }
        }
        if with_runs {
            let runs = sqlx::query(
                "SELECT * FROM build_runs WHERE session_id = ?1 ORDER BY started_at",
            )
            .bind(&id)
            .fetch_all(&mut **tx)
            .await?;
            for run in runs {
                let agent: String = run.try_get("agent_id")?;
                let status: String = run.try_get("status")?;
                let run_summary: String = run.try_get("summary")?;
                summary.push_str(&format!("\nRun by {agent} ({status}): {}", run_summary.trim()));
                if let Some(output) = text(&run, "verification_output") {
                    summary.push_str(&format!("\nVerification:\n{}", clipped(&output)));
                }
            }
        }
        let conversation: String = row.try_get("conversation_id")?;
        let created_at: String = row.try_get("created_at")?;
        insert_result(
            tx,
            &space,
            &title,
            None,
            &summary,
            Some(&conversation),
            &created_at,
        )
        .await?;
    }
    Ok(())
}

/// Imports every experiment that still has its project (the rest stay in their table).
async fn import_experiments(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
    with_runs: bool,
) -> Result<()> {
    let experiments =
        sqlx::query("SELECT * FROM research_experiments ORDER BY created_at ASC")
            .fetch_all(&mut **tx)
            .await?;
    let titles: HashMap<String, String> = experiments
        .iter()
        .filter_map(|row| Some((text(row, "id")?, text(row, "title")?)))
        .collect();
    for row in experiments {
        let id: String = row.try_get("id")?;
        let project_id: String = row.try_get("project_id")?;
        let Some(space) = space_for(tx, project_spaces, Some(&project_id), None).await? else {
            continue;
        };
        let title: String = row.try_get("title")?;
        let hypothesis: String = row.try_get("hypothesis")?;
        let command: String = row.try_get("command")?;
        let status: String = row.try_get("status")?;
        let branch: Option<String> = row.try_get("branch_name")?;
        let mut summary: String = row.try_get("summary")?;
        summary.push_str(&format!("\n\nResearch experiment ({status})"));
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            summary.push_str(&format!(", branch {branch}"));
        }
        if !hypothesis.trim().is_empty() {
            summary.push_str(&format!("\nHypothesis: {}", hypothesis.trim()));
        }
        if !command.trim().is_empty() {
            summary.push_str(&format!("\nCommand: {}", command.trim()));
        }
        if let Some(parent) = text(&row, "parent_id").and_then(|parent| titles.get(&parent)) {
            summary.push_str(&format!("\nFollows experiment: {parent}"));
        }
        if with_runs {
            let runs = sqlx::query(
                "SELECT * FROM research_runs WHERE experiment_id = ?1 ORDER BY created_at",
            )
            .bind(&id)
            .fetch_all(&mut **tx)
            .await?;
            for run in runs {
                let label: String = run.try_get("label")?;
                let status: String = run.try_get("status")?;
                let metrics: String = run.try_get("metrics")?;
                summary.push_str(&format!("\nRun {label} ({status}): {metrics}"));
                if let Some(series) = text(&run, "series").filter(|series| series != "[]") {
                    summary.push_str(&format!("\nSeries: {}", clipped(&series)));
                }
            }
        }
        let conversation: String = row.try_get("conversation_id")?;
        let created_at: String = row.try_get("created_at")?;
        insert_result(
            tx,
            &space,
            &title,
            None,
            &summary,
            Some(&conversation),
            &created_at,
        )
        .await?;
    }
    Ok(())
}

/// Imports every paper that still has its project (the rest stay in their table).
async fn import_papers(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
) -> Result<()> {
    let papers = sqlx::query(
        "SELECT project_id, title, source, url, quote, created_at FROM research_papers \
         ORDER BY created_at ASC",
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in papers {
        let project_id: String = row.try_get("project_id")?;
        let Some(space) = space_for(tx, project_spaces, Some(&project_id), None).await? else {
            continue;
        };
        let title: String = row.try_get("title")?;
        let source: String = row.try_get("source")?;
        let quote: String = row.try_get("quote")?;
        let url: Option<String> = row.try_get("url")?;
        let mut summary = format!("Paper. {}", source.trim());
        if !quote.trim().is_empty() {
            summary.push_str(&format!("\n\"{}\"", quote.trim()));
        }
        let created_at: String = row.try_get("created_at")?;
        insert_result(
            tx,
            &space,
            &title,
            url.as_deref(),
            &summary,
            None,
            &created_at,
        )
        .await?;
    }
    Ok(())
}

/// The folder of a Design file: where it is now, or, when an earlier version's import renamed it
/// to `<name>.canvas` and stopped before saving, that renamed folder.
fn design_folder(stored: &str) -> PathBuf {
    let folder = Path::new(stored);
    if !folder.exists() {
        if let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) {
            let renamed = parent.join(kinds::with_extension(
                &name.to_string_lossy(),
                kinds::NewFileKind::Canvas,
            ));
            if renamed.is_dir() {
                return PathBuf::from(canonical_or_stored(&renamed.to_string_lossy()));
            }
        }
    }
    PathBuf::from(canonical_or_stored(stored))
}

/// Design files: a `*.canvas` folder inside a Space becomes that Space's canvas; any other design
/// folder is listed with its chat in the Results of the innermost Space around it; a design folder
/// outside every Space becomes a Space itself. One the server cannot use (a home folder, the
/// runtime home, a folder gone missing) only stays in `design_files`.
async fn import_design_files(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    data_dir: &Path,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT name, path, conversation_id, mission_id, created_at FROM design_files \
         ORDER BY created_at ASC",
    )
    .fetch_all(&mut **tx)
    .await?;
    let home = dirs::home_dir();
    for row in rows {
        let name: String = row.try_get("name")?;
        let stored: String = row.try_get("path")?;
        let conversation: String = row.try_get("conversation_id")?;
        let mission: String = row.try_get("mission_id")?;
        let created_at: String = row.try_get("created_at")?;
        let folder = design_folder(&stored);
        let spaces: Vec<(String, String)> = sqlx::query_as("SELECT id, path FROM spaces")
            .fetch_all(&mut **tx)
            .await?;
        let around = spaces
            .iter()
            .filter(|(_, path)| folder.starts_with(path))
            .max_by_key(|(_, path)| path.len());
        let Some((space_id, space_path)) = around else {
            let Ok(valid) = folders::validate_folder(
                &folder.to_string_lossy(),
                data_dir,
                home.as_deref(),
            ) else {
                continue;
            };
            let space_name = valid
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.clone());
            let space =
                insert_space(tx, &space_name, None, &valid.to_string_lossy()).await?;
            insert_result(
                tx,
                &space.id,
                &name,
                None,
                "Design file chat",
                Some(&conversation),
                &created_at,
            )
            .await?;
            continue;
        };
        let rel = folder
            .strip_prefix(space_path)
            .map(|rel| {
                rel.components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        let canvas_name = rel.rsplit('/').next().is_some_and(kinds::is_canvas_name);
        if !rel.is_empty() && canvas_name && folder.is_dir() {
            sqlx::query(
                "INSERT OR IGNORE INTO space_files \
                 (id, space_id, path, conversation_id, mission_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(space_id)
            .bind(&rel)
            .bind(&conversation)
            .bind(&mission)
            .bind(&created_at)
            .execute(&mut **tx)
            .await?;
            continue;
        }
        let summary = if rel.is_empty() {
            "Design file chat".to_owned()
        } else {
            format!("Design file chat · folder {rel}")
        };
        insert_result(
            tx,
            space_id,
            &name,
            None,
            &summary,
            Some(&conversation),
            &created_at,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
