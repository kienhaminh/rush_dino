//! One-time import of the old Space packages' data into folder Spaces (users' databases are
//! migrated, never reset). The package tables exist only where a package was installed, so this
//! runs in Rust at startup instead of in a SQL migration:
//!
//! - Build projects and Research projects become Spaces (one per folder); memory scoped to the old
//!   project id is rescoped to the Space.
//! - Build Sessions, Research experiments and papers become Results of their Space. Their
//!   conversations, missions, worktrees and branches stay as they are.
//! - A Design file becomes a `*.canvas` file of the Space holding its parent folder, keeping its
//!   conversation and mission, so its chat history stays with the file.
//! - Office pages stay in `office_pages` untouched (the operator's decision).
//!
//! A copy of the database is saved before anything changes, then the imported tables are dropped.
//! A table keeps its rows when any of them found no Space (a Research experiment or paper whose
//! project is gone), so nothing is lost; the copy is made once and reused if a start fails.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

use super::{folders, insert_space, kinds, now_iso};

/// The tables this import reads, dropped once their rows are copied (children first).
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
                let backup = data_dir.join(format!(
                    "{BACKUP_PREFIX}{}-{}.db",
                    chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ"),
                    &Uuid::new_v4().simple().to_string()[..8]
                ));
                sqlx::query("VACUUM INTO ?1")
                    .bind(backup.to_string_lossy().into_owned())
                    .execute(pool)
                    .await?;
                backup
            }
        };
        tracing::info!(backup = %backup.display(), "importing old Space packages into folder Spaces");
    }
    let has = |table: &str| present.contains(&table);
    let canvases = if has("design_files") {
        prepare_design_files(pool, data_dir).await?
    } else {
        Vec::new()
    };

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
            let path: String = row.try_get("path")?;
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
    let mut kept: HashSet<&str> = HashSet::new();
    if has("research_experiments")
        && !import_experiments(&mut tx, &project_spaces, has("research_runs")).await?
    {
        kept.extend(["research_experiments", "research_runs", "research_projects"]);
    }
    if has("research_papers") && !import_papers(&mut tx, &project_spaces).await? {
        kept.extend(["research_papers", "research_projects"]);
    }
    if !kept.is_empty() {
        tracing::warn!(
            tables = ?kept,
            "some Research rows have no project left; their tables are kept"
        );
    }
    for canvas in canvases {
        import_canvas(&mut tx, canvas).await?;
    }

    for table in present.iter().filter(|table| !kept.contains(*table)) {
        sqlx::query(&format!("DROP TABLE {table}"))
            .execute(&mut *tx)
            .await?;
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
        let space = match space_for(tx, project_spaces, repo_id.as_deref(), Some(&repo_path)).await? {
            Some(space) => space,
            // The project was removed but the session kept its folder: that folder is the Space.
            None => {
                let name = Path::new(&repo_path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| repo_path.clone());
                insert_space(tx, &name, None, &repo_path).await?.id
            }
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

/// Imports every experiment that still has its project; false when any had none.
async fn import_experiments(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
    with_runs: bool,
) -> Result<bool> {
    let experiments =
        sqlx::query("SELECT * FROM research_experiments ORDER BY created_at ASC")
            .fetch_all(&mut **tx)
            .await?;
    let titles: HashMap<String, String> = experiments
        .iter()
        .filter_map(|row| Some((text(row, "id")?, text(row, "title")?)))
        .collect();
    let mut all = true;
    for row in experiments {
        let id: String = row.try_get("id")?;
        let project_id: String = row.try_get("project_id")?;
        let Some(space) = space_for(tx, project_spaces, Some(&project_id), None).await? else {
            all = false;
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
    Ok(all)
}

/// Imports every paper that still has its project; false when any had none.
async fn import_papers(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    project_spaces: &HashMap<String, String>,
) -> Result<bool> {
    let papers = sqlx::query(
        "SELECT project_id, title, source, url, quote, created_at FROM research_papers \
         ORDER BY created_at ASC",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut all = true;
    for row in papers {
        let project_id: String = row.try_get("project_id")?;
        let Some(space) = space_for(tx, project_spaces, Some(&project_id), None).await? else {
            all = false;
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
    Ok(all)
}

/// A Design file made ready to join a Space: `space_folder` is the Space's folder, `path` the
/// canvas inside it (empty when the design folder itself had to become the Space).
struct PreparedCanvas {
    name: String,
    space_folder: String,
    path: String,
    conversation_id: String,
    mission_id: String,
    created_at: String,
}

/// Renames each Design file folder to `<name>.canvas` (when that name is free) so it is a canvas
/// of the Space made from its parent folder. A design folder whose parent cannot be a Space
/// (a home folder, the runtime home) becomes a Space itself.
async fn prepare_design_files(pool: &SqlitePool, data_dir: &Path) -> Result<Vec<PreparedCanvas>> {
    let rows = sqlx::query(
        "SELECT name, path, conversation_id, mission_id, created_at FROM design_files \
         ORDER BY created_at ASC",
    )
    .fetch_all(pool)
    .await?;
    let home = dirs::home_dir();
    let mut prepared = Vec::new();
    for row in rows {
        let name: String = row.try_get("name")?;
        let path: String = row.try_get("path")?;
        let folder = Path::new(&path);
        let parent = folder.parent().and_then(|parent| {
            folders::validate_folder(&parent.to_string_lossy(), data_dir, home.as_deref()).ok()
        });
        let file_name = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let renamed_before = kinds::with_extension(&file_name, kinds::NewFileKind::Canvas);
        let (space_folder, canvas) = match parent {
            // An earlier start renamed the folder but stopped before the import was saved.
            Some(parent) if !folder.exists() && parent.join(&renamed_before).is_dir() => {
                (parent.to_string_lossy().into_owned(), renamed_before)
            }
            Some(parent) if folder.is_dir() && !file_name.is_empty() => {
                let canvas = if kinds::is_canvas_name(&file_name) {
                    Some(file_name.clone())
                } else {
                    let target = parent.join(&renamed_before);
                    (!target.exists() && std::fs::rename(folder, &target).is_ok())
                        .then_some(renamed_before)
                };
                match canvas {
                    Some(canvas) => (parent.to_string_lossy().into_owned(), canvas),
                    None => (path.clone(), String::new()),
                }
            }
            _ => (path.clone(), String::new()),
        };
        prepared.push(PreparedCanvas {
            name,
            space_folder,
            path: canvas,
            conversation_id: row.try_get("conversation_id")?,
            mission_id: row.try_get("mission_id")?,
            created_at: row.try_get("created_at")?,
        });
    }
    Ok(prepared)
}

async fn import_canvas(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    canvas: PreparedCanvas,
) -> Result<()> {
    let space_name = Path::new(&canvas.space_folder)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| canvas.name.clone());
    let space = insert_space(tx, &space_name, None, &canvas.space_folder).await?;
    if canvas.path.is_empty() {
        // The design folder is the Space; its chat stays reachable from Results.
        return insert_result(
            tx,
            &space.id,
            &canvas.name,
            None,
            "Design file chat",
            Some(&canvas.conversation_id),
            &canvas.created_at,
        )
        .await;
    }
    sqlx::query(
        "INSERT OR IGNORE INTO space_files \
         (id, space_id, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&space.id)
    .bind(&canvas.path)
    .bind(&canvas.conversation_id)
    .bind(&canvas.mission_id)
    .bind(&canvas.created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
