use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use rushdino_agent::{
    conversation::ConversationManager, AgentEngine, AgentMessage, AgentMessageStore, AgentRuntime,
    RunListFilter,
};
use rushdino_common::{
    error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result,
};
use uuid::Uuid;

use super::{
    active_runs_map_from, current_branch, is_active_run, now_iso, parse_metrics,
    projects::{load_project, touch_project, ResearchProject},
    runs_papers::{list_papers, list_runs},
    short_label,
};
use crate::{
    run_operations::SteeringInput,
    runtime_state::RuntimeState,
    spaces::{
        project_source,
        shared::{
            mission_lifecycle::retire_mission,
            turns::{require_turn_message, submit_or_steer_turn, SpaceTurnInput},
        },
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResearchExperimentStatus {
    #[default]
    Planned,
    Running,
    Done,
    Failed,
    Frozen,
}

impl ResearchExperimentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Frozen => "frozen",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let value = raw.trim().to_ascii_lowercase();
        match value.as_str() {
            "planned" => Ok(Self::Planned),
            "running" => Ok(Self::Running),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "frozen" => Ok(Self::Frozen),
            _ => Err(AppError::Validation(format!(
                "invalid experiment status `{value}`; use one of planned, running, done, failed, frozen"
            ))),
        }
    }
}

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
    pub status: ResearchExperimentStatus,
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

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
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
) -> Result<ResearchExperiment> {
    let conversation_id: String = row.try_get("conversation_id")?;
    let run = active.get(&conversation_id);
    let metrics: Option<String> = row.try_get("latest_metrics")?;
    let status_raw: String = row.try_get("status")?;
    Ok(ResearchExperiment {
        id: row.try_get("id")?,
        project_id: row.try_get("project_id")?,
        parent_id: row.try_get("parent_id")?,
        title: row.try_get("title")?,
        hypothesis: row.try_get("hypothesis")?,
        command: row.try_get("command")?,
        base_branch: row.try_get("base_branch")?,
        branch_name: row.try_get("branch_name")?,
        mission_id: row.try_get("mission_id")?,
        status: ResearchExperimentStatus::parse(&status_raw)?,
        summary: row.try_get("summary")?,
        metrics: metrics.as_deref().map(parse_metrics).unwrap_or_default(),
        run_count: row.try_get("run_count")?,
        active_run_id: run.map(|(id, _)| id.clone()),
        active_run_state: run.map(|(_, st)| st.clone()),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        conversation_id,
    })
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
        .map(ResearchExperimentStatus::parse)
        .transpose()?;
    let rows = sqlx::query(&format!(
        "SELECT {EXPERIMENT_COLUMNS} FROM research_experiments e \
         WHERE (?1 IS NULL OR e.project_id = ?1) AND (?2 IS NULL OR e.status = ?2) \
         ORDER BY e.created_at ASC, e.id ASC"
    ))
    .bind(project_id.filter(|s| !s.trim().is_empty()))
    .bind(status.map(|s| s.as_str()))
    .fetch_all(pool)
    .await?;
    let active = active_runs_map_from(runtime).await;
    rows.into_iter()
        .map(|row| map_experiment(row, &active))
        .collect::<Result<Vec<_>>>()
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
    map_experiment(row, &active)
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
        Some(status) => ResearchExperimentStatus::parse(status)?,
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
    .bind(status.as_str())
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

pub(crate) async fn delete_experiment_row(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<()> {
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
    retire_mission(pool, background_processes, &mission).await?;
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
        let id: String = row.try_get("id")?;
        if except == Some(id.as_str()) {
            continue;
        }
        let mission_id: String = row.try_get("mission_id")?;
        let open: Vec<(String, String)> = sqlx::query_as(
            "SELECT to_agent, state FROM agent_messages \
             WHERE mission_id = ?1 AND state IN ('pending', 'processing')",
        )
        .bind(mission_id)
        .fetch_all(pool)
        .await?;
        let mut busy = open
            .iter()
            .any(|(to, st)| st == "processing" || takes_tasks(to));
        if !busy {
            let conversation_id: String = row.try_get("conversation_id")?;
            let runs = runtime
                .list_runs(RunListFilter {
                    conversation_id: Some(conversation_id),
                    limit: 20,
                    ..Default::default()
                })
                .await?;
            busy = runs.iter().any(|run| is_active_run(run.state));
        }
        if busy {
            let title: String = row.try_get("title")?;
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

pub(crate) async fn load_experiment_project_id(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<String> {
    let project_id: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM research_experiments WHERE id = ?1")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    project_id.ok_or_else(|| AppError::NotFound(format!("unknown research experiment: {id}")))
}

pub(crate) async fn mark_experiment_running_if_planned(
    pool: &sqlx::SqlitePool,
    id: &str,
    current_status: ResearchExperimentStatus,
) -> Result<()> {
    if current_status == ResearchExperimentStatus::Planned {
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

fn is_repo_top_level(folder: &Path) -> bool {
    let top = crate::spaces::git_repo_toplevel(folder);
    top.is_some() && top == folder.canonicalize().ok()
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
    let slug = crate::spaces::slugify(title, "experiment");
    let short_id = &id[..id.len().min(6)];
    for name in [format!("orx/{slug}"), format!("orx/{slug}-{short_id}")] {
        if !is_experiment_branch(&name) {
            continue;
        }
        let created = crate::spaces::safe_git_command(folder)
            .args(["branch", "--end-of-options", &name, &start])
            .output();
        if created.is_ok_and(|out| out.status.success()) {
            return Some(name);
        }
    }
    tracing::warn!(folder = %folder.display(), start, "could not create research experiment branch");
    None
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateExperimentRequest {
    pub project_id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub hypothesis: Option<String>,
    pub command: Option<String>,
    pub initial_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendExperimentMessageRequest {
    pub message: String,
    pub steering: Option<SteeringInput>,
}

fn validate_project_folder(runtime: &RuntimeState, raw: &str) -> Result<std::path::PathBuf> {
    project_source::validate_folder(raw, &runtime.config().data_dir, dirs::home_dir().as_deref())
}

fn experiment_prompt(
    experiment: &ResearchExperiment,
    project: &ResearchProject,
    message: &str,
) -> String {
    let branch = experiment
        .branch_name
        .as_deref()
        .unwrap_or("(none: work on the current branch)");
    let or_none = |value: &str| {
        if value.trim().is_empty() {
            "(not set)".to_owned()
        } else {
            value.trim().to_owned()
        }
    };
    format!(
        "[Research Experiment: {id} | Project: {project_name} ({project_id}) | Folder: {folder} | Branch: {branch} | From: {base} | Primary metric: {metric} | Mission: {mission}]\n\
         Hypothesis: {hypothesis}\nCommand: {command}\n\n{message}",
        id = experiment.id,
        project_name = project.name,
        project_id = project.id,
        folder = project.path,
        base = experiment.base_branch,
        metric = project.primary_metric,
        mission = experiment.mission_id,
        hypothesis = or_none(&experiment.hypothesis),
        command = or_none(&experiment.command),
    )
}

/// Starts Main on the experiment's conversation and mission, fenced to the project folder. Refuses
/// while another experiment in the project has an active run.
async fn send_experiment_to_main(
    runtime: &RuntimeState,
    operator_id: &str,
    id: &str,
    message: &str,
) -> Result<Value> {
    let pool = runtime.pool();
    let agent_runtime = runtime.agent_runtime();
    let experiment = load_experiment_in(pool.as_ref(), agent_runtime.as_ref(), id).await?;
    let project = load_project(pool.as_ref(), &experiment.project_id).await?;
    ensure_project_free(
        pool.as_ref(),
        agent_runtime.as_ref(),
        runtime.engine().ok().as_deref(),
        &project.id,
        Some(&experiment.id),
    )
    .await?;
    // Re-checked on every turn so a folder removed or moved since never runs unfenced.
    let folder = validate_project_folder(runtime, &project.path)?;
    let outcome = submit_or_steer_turn(
        runtime,
        operator_id,
        SpaceTurnInput {
            message: message.to_owned(),
            prompt: experiment_prompt(&experiment, &project, message),
            conversation_id: experiment.conversation_id.clone(),
            mission_id: Some(experiment.mission_id.clone()),
            skill_name: "research-workflow",
            fenced_folder: Some(folder),
            memory_project_id: None,
            steering: None,
        },
    )
    .await?;
    mark_experiment_running_if_planned(pool.as_ref(), id, experiment.status).await?;
    Ok(outcome.run)
}

pub(crate) async fn create_research_experiment(
    runtime: &RuntimeState,
    operator_id: &str,
    payload: CreateExperimentRequest,
) -> Result<ResearchExperiment> {
    let pool = runtime.pool();
    let agent_runtime = runtime.agent_runtime();
    let title = short_label(&payload.title, "experiment title", 160)?;
    let project = load_project(pool.as_ref(), payload.project_id.trim()).await?;
    let folder = validate_project_folder(runtime, &project.path)?;
    let parent = match payload
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(parent_id) => {
            let parent =
                load_experiment_in(pool.as_ref(), agent_runtime.as_ref(), parent_id).await?;
            if parent.project_id != project.id {
                return Err(AppError::Validation(
                    "the parent experiment belongs to another project".into(),
                ));
            }
            Some(parent)
        }
        None => None,
    };
    let initial_message = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    if initial_message.is_some() {
        // Checked before anything is made, so a refused first turn leaves no experiment behind.
        ensure_project_free(
            pool.as_ref(),
            agent_runtime.as_ref(),
            runtime.engine().ok().as_deref(),
            &project.id,
            None,
        )
        .await?;
        runtime.engine()?;
    }

    let id = Uuid::new_v4().to_string();
    let parent_branch = parent.as_ref().and_then(|p| p.branch_name.clone());
    let git_folder = folder.clone();
    let git_title = title.clone();
    let git_id = id.clone();
    let (base_branch, branch_name) = tokio::task::spawn_blocking(move || {
        let base = parent_branch
            .clone()
            .unwrap_or_else(|| current_branch(&git_folder));
        let branch =
            create_experiment_branch(&git_folder, &git_title, &git_id, parent_branch.as_deref());
        (base, branch)
    })
    .await
    .map_err(|err| AppError::Agent(format!("git branch setup failed: {err}")))?;
    let conversation = ConversationManager::new(pool.clone())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Research: {title}"),
        )
        .await?;
    create_experiment_row(
        pool.as_ref(),
        &id,
        &project.id,
        parent.as_ref().map(|p| p.id.as_str()),
        &title,
        payload.hypothesis.as_deref().map(str::trim).unwrap_or(""),
        payload.command.as_deref().map(str::trim).unwrap_or(""),
        &base_branch,
        branch_name.as_deref(),
        &conversation.id,
    )
    .await?;

    if let Some(message) = initial_message {
        send_experiment_to_main(runtime, operator_id, &id, &message).await?;
    }
    load_experiment_in(pool.as_ref(), agent_runtime.as_ref(), &id).await
}

pub(crate) async fn send_research_experiment_message(
    runtime: &RuntimeState,
    operator_id: &str,
    id: &str,
    payload: SendExperimentMessageRequest,
) -> Result<Value> {
    let message = require_turn_message(&payload.message)?;
    let pool = runtime.pool();
    let agent_runtime = runtime.agent_runtime();
    let run = if let Some(steering) = payload.steering {
        let experiment = load_experiment_in(pool.as_ref(), agent_runtime.as_ref(), id).await?;
        submit_or_steer_turn(
            runtime,
            operator_id,
            SpaceTurnInput {
                message: message.to_owned(),
                prompt: String::new(),
                conversation_id: experiment.conversation_id,
                mission_id: Some(experiment.mission_id),
                skill_name: "research-workflow",
                fenced_folder: None,
                memory_project_id: None,
                steering: Some(steering),
            },
        )
        .await?
        .run
    } else {
        send_experiment_to_main(runtime, operator_id, id, message).await?
    };
    touch_experiment(pool.as_ref(), id).await?;
    let experiment = load_experiment_in(pool.as_ref(), agent_runtime.as_ref(), id).await?;
    Ok(json!({
        "experiment": experiment,
        "run": run,
    }))
}
