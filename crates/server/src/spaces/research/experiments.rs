use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use rushdino_agent::{AgentEngine, AgentMessage, AgentMessageStore, AgentRuntime, RunListFilter};
use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::spaces::build::worktrees;

use super::{
    active_runs_map_from, checked_status, is_active_run, now_iso, parse_metrics,
    projects::{load_project, touch_project},
    runs_papers::{list_papers, list_runs},
    short_label,
};

pub(crate) const EXPERIMENT_STATUSES: &[&str] = &["planned", "running", "done", "failed", "frozen"];

const EXPERIMENT_COLUMNS: &str = "e.id, e.project_id, e.parent_id, e.title, e.hypothesis, \
    e.command, e.base_branch, e.branch_name, e.conversation_id, e.mission_id, e.status, e.summary, \
    e.created_at, e.updated_at, \
    (SELECT COUNT(*) FROM research_runs r WHERE r.experiment_id = e.id) AS run_count, \
    (SELECT r.metrics FROM research_runs r WHERE r.experiment_id = e.id AND r.metrics <> '{}' \
     ORDER BY r.created_at DESC, r.rowid DESC LIMIT 1) AS latest_metrics";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchExperiment {
    pub id: String,
    pub project_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub hypothesis: String,
    pub command: String,
    pub base_branch: String,
    pub branch_name: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub status: String,
    pub summary: String,
    /// Metrics of the latest run that has any.
    pub metrics: BTreeMap<String, f64>,
    pub run_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateExperimentRequest {
    pub title: Option<String>,
    pub status: Option<String>,
    pub hypothesis: Option<String>,
    pub command: Option<String>,
    pub summary: Option<String>,
}

fn map_experiment(
    row: sqlx::sqlite::SqliteRow,
    active: &HashMap<String, (String, String)>,
) -> ResearchExperiment {
    let conversation_id: String = row.get("conversation_id");
    let run = active.get(&conversation_id);
    let metrics: Option<String> = row.get("latest_metrics");
    ResearchExperiment {
        id: row.get("id"),
        project_id: row.get("project_id"),
        parent_id: row.get("parent_id"),
        title: row.get("title"),
        hypothesis: row.get("hypothesis"),
        command: row.get("command"),
        base_branch: row.get("base_branch"),
        branch_name: row.get("branch_name"),
        mission_id: row.get("mission_id"),
        status: row.get("status"),
        summary: row.get("summary"),
        metrics: metrics.as_deref().map(parse_metrics).unwrap_or_default(),
        run_count: row.get("run_count"),
        active_run_id: run.map(|(id, _)| id.clone()),
        active_run_state: run.map(|(_, st)| st.clone()),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        conversation_id,
    }
}

pub async fn list_experiment_rows_from(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    project_id: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<ResearchExperiment>> {
    let status = status
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| checked_status(s, EXPERIMENT_STATUSES, "experiment"))
        .transpose()?;
    let rows = sqlx::query(&format!(
        "SELECT {EXPERIMENT_COLUMNS} FROM research_experiments e \
         WHERE (?1 IS NULL OR e.project_id = ?1) AND (?2 IS NULL OR e.status = ?2) \
         ORDER BY e.created_at ASC, e.id ASC"
    ))
    .bind(project_id.filter(|s| !s.trim().is_empty()))
    .bind(status.as_deref())
    .fetch_all(pool)
    .await?;
    let active = active_runs_map_from(runtime).await;
    Ok(rows
        .into_iter()
        .map(|row| map_experiment(row, &active))
        .collect())
}

pub(crate) async fn load_experiment_in(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<ResearchExperiment> {
    let row = sqlx::query(&format!(
        "SELECT {EXPERIMENT_COLUMNS} FROM research_experiments e WHERE e.id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown research experiment: {id}")))?;
    let active = active_runs_map_from(runtime).await;
    Ok(map_experiment(row, &active))
}

pub async fn get_experiment_detail(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    let experiment = load_experiment_in(pool.as_ref(), runtime, id).await?;
    let project = load_project(pool.as_ref(), &experiment.project_id).await?;
    let parent = match experiment.parent_id.as_deref() {
        Some(parent_id) => Some(load_experiment_in(pool.as_ref(), runtime, parent_id).await?),
        None => None,
    };
    let runs = list_runs(pool.as_ref(), None, Some(id)).await?;
    let papers = list_papers(pool.as_ref(), None, Some(id)).await?;
    let team_messages: Vec<AgentMessage> = AgentMessageStore::new(pool.clone())
        .list_for_chat_or_mission(&experiment.conversation_id, &experiment.mission_id, 100)
        .await?;
    Ok(json!({
        "experiment": experiment,
        "project": project,
        "parent": parent,
        "runs": runs,
        "papers": papers,
        "teamMessages": team_messages,
    }))
}

pub async fn update_experiment_row(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    payload: UpdateExperimentRequest,
) -> Result<ResearchExperiment> {
    let current = load_experiment_in(pool, runtime, id).await?;
    let title = match payload.title.as_deref() {
        Some(title) => short_label(title, "experiment title", 160)?,
        None => current.title,
    };
    let status = match payload.status.as_deref() {
        Some(status) => checked_status(status, EXPERIMENT_STATUSES, "experiment")?,
        None => current.status,
    };
    let text = |value: Option<&str>, fallback: String| {
        value.map(|v| v.trim().to_owned()).unwrap_or(fallback)
    };
    sqlx::query(
        "UPDATE research_experiments SET title = ?1, status = ?2, hypothesis = ?3, command = ?4, \
         summary = ?5, updated_at = ?6 WHERE id = ?7",
    )
    .bind(title)
    .bind(status)
    .bind(text(payload.hypothesis.as_deref(), current.hypothesis))
    .bind(text(payload.command.as_deref(), current.command))
    .bind(text(payload.summary.as_deref(), current.summary))
    .bind(now_iso())
    .bind(id)
    .execute(pool)
    .await?;
    load_experiment_in(pool, runtime, id).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_experiment_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    parent_id: Option<&str>,
    title: &str,
    hypothesis: &str,
    command: &str,
    base_branch: &str,
    branch_name: Option<&str>,
    conversation_id: &str,
) -> Result<()> {
    let now = now_iso();
    sqlx::query(
        "INSERT INTO research_experiments (id, project_id, parent_id, title, hypothesis, command, \
         base_branch, branch_name, conversation_id, mission_id, status, summary, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'planned', '', ?11, ?11)",
    )
    .bind(id)
    .bind(project_id)
    .bind(parent_id)
    .bind(title)
    .bind(hypothesis)
    .bind(command)
    .bind(base_branch)
    .bind(branch_name)
    .bind(conversation_id)
    .bind(format!("research-{id}"))
    .bind(&now)
    .execute(pool)
    .await?;
    touch_project(pool, project_id).await
}

pub(crate) async fn delete_experiment_row(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    let mission: Option<String> =
        sqlx::query_scalar("SELECT mission_id FROM research_experiments WHERE id = ?1")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let Some(mission) = mission else {
        return Err(AppError::NotFound(format!(
            "unknown research experiment: {id}"
        )));
    };
    rushdino_agent::mission_folders::retire(pool, &mission).await?;
    sqlx::query("DELETE FROM research_experiments WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Refuses with `experiment_busy` while another experiment in the project is working.
pub(crate) async fn ensure_project_free(
    pool: &sqlx::SqlitePool,
    runtime: &AgentRuntime,
    engine: Option<&AgentEngine>,
    project_id: &str,
    except: Option<&str>,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT id, title, conversation_id, mission_id FROM research_experiments WHERE project_id = ?1",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let takes_tasks = |agent: &str| {
        agent == rushdino_agent::agent_manager::MAIN_BOT_ID
            || engine.is_some_and(|engine| {
                engine
                    .agent_manager()
                    .get(agent)
                    .is_some_and(|teammate| teammate.inbox_enabled)
            })
    };
    for row in rows {
        let id: String = row.get("id");
        if except == Some(id.as_str()) {
            continue;
        }
        let open: Vec<(String, String)> = sqlx::query_as(
            "SELECT to_agent, state FROM agent_messages \
             WHERE mission_id = ?1 AND state IN ('pending', 'processing')",
        )
        .bind(row.get::<String, _>("mission_id"))
        .fetch_all(pool)
        .await?;
        let mut busy = open
            .iter()
            .any(|(to, st)| st == "processing" || takes_tasks(to));
        if !busy {
            let runs = runtime
                .list_runs(RunListFilter {
                    conversation_id: Some(row.get("conversation_id")),
                    limit: 20,
                    ..Default::default()
                })
                .await?;
            busy = runs.iter().any(|run| is_active_run(run.state));
        }
        if busy {
            let title: String = row.get("title");
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "experiment_busy",
                message: format!(
                    "experiment `{title}` is still running in this project; wait for it or stop it first"
                ),
            });
        }
    }
    Ok(())
}

pub(crate) async fn mark_experiment_running_if_planned(
    pool: &sqlx::SqlitePool,
    id: &str,
    current_status: &str,
) -> Result<()> {
    if current_status == "planned" {
        sqlx::query(
            "UPDATE research_experiments SET status = 'running', updated_at = ?1 WHERE id = ?2",
        )
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub(crate) async fn touch_experiment(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE research_experiments SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "experiment".to_owned()
    } else {
        trimmed
    }
}

fn git_stdout(folder: &Path, args: &[&str]) -> Option<String> {
    let output = worktrees::git(folder).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn is_repo_top_level(folder: &Path) -> bool {
    let top = git_stdout(folder, &["rev-parse", "--show-toplevel"])
        .and_then(|top| Path::new(&top).canonicalize().ok());
    top.is_some() && top == folder.canonicalize().ok()
}

/// The branch the folder has checked out, for display only.
pub(crate) fn current_branch(folder: &Path) -> String {
    git_stdout(folder, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|branch| branch != "HEAD")
        .unwrap_or_else(|| "main".to_owned())
}

/// A branch name the server created, safe to name a ref: `orx/` plus a slug.
fn is_experiment_branch(name: &str) -> bool {
    name.strip_prefix("orx/").is_some_and(|slug| {
        !slug.is_empty()
            && !slug.starts_with('-')
            && slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// Creates `orx/<slug>` with `git branch` (never a checkout, so no file in the folder changes).
pub(crate) fn create_experiment_branch(
    folder: &Path,
    title: &str,
    id: &str,
    parent_branch: Option<&str>,
) -> Option<String> {
    if !is_repo_top_level(folder) {
        return None;
    }
    let start = match parent_branch {
        Some(branch) if is_experiment_branch(branch) => format!("refs/heads/{branch}"),
        Some(_) => return None,
        None => "HEAD".to_owned(),
    };
    let slug = slugify(title);
    let short_id = &id[..id.len().min(6)];
    for name in [format!("orx/{slug}"), format!("orx/{slug}-{short_id}")] {
        if !is_experiment_branch(&name) {
            continue;
        }
        let created = worktrees::git(folder)
            .args(["branch", "--end-of-options", &name, &start])
            .output();
        if created.is_ok_and(|out| out.status.success()) {
            return Some(name);
        }
    }
    tracing::warn!(folder = %folder.display(), start, "could not create research experiment branch");
    None
}
