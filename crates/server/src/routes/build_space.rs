//! Routes for the Space Build (`builtin:build`) project-first multi-bot workspace.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::{
    conversation::ConversationManager,
    persist_teammate_async, team_ops::normalize_agent_name,
    AgentMessage, AgentMessageStore, BotTask, BotTaskStore, BuildBotDispatchItem,
    BuildBotDispatchRequest, BuildBotDispatchTarget, PersistTeammateInput, RunListFilter,
};
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use super::agents::offline_agent_manager;
use crate::state::AppState;

const BUILD_SPACE_ID: &str = "build";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BuildSessionMode {
    #[default]
    AutoRun,
    ConfirmPlan,
}

impl BuildSessionMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::AutoRun => "auto_run",
            Self::ConfirmPlan => "confirm_plan",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_run" | "autorun" | "auto-run" => Ok(Self::AutoRun),
            "confirm_plan" | "confirmplan" | "confirm-plan" => Ok(Self::ConfirmPlan),
            other => Err(AppError::Validation(format!(
                "invalid build session mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BuildDispatchMode {
    #[default]
    MainCoordinator,
    AssignedBots,
}

impl BuildDispatchMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::MainCoordinator => "main_coordinator",
            Self::AssignedBots => "assigned_bots",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "main_coordinator" | "main-coordinator" | "main" => Ok(Self::MainCoordinator),
            "assigned_bots" | "assigned-bots" | "assigned" => Ok(Self::AssignedBots),
            other => Err(AppError::Validation(format!(
                "invalid build dispatch mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BuildSessionStatus {
    #[default]
    Intake,
    Analyzing,
    Planning,
    Building,
    Reviewing,
    WaitingUser,
    Done,
    Blocked,
}

impl BuildSessionStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Analyzing => "analyzing",
            Self::Planning => "planning",
            Self::Building => "building",
            Self::Reviewing => "reviewing",
            Self::WaitingUser => "waiting_user",
            Self::Done => "done",
            Self::Blocked => "blocked",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "intake" => Ok(Self::Intake),
            "analyzing" => Ok(Self::Analyzing),
            "planning" => Ok(Self::Planning),
            "building" => Ok(Self::Building),
            "reviewing" => Ok(Self::Reviewing),
            "waiting_user" | "waiting-user" => Ok(Self::WaitingUser),
            "done" => Ok(Self::Done),
            "blocked" => Ok(Self::Blocked),
            other => Err(AppError::Validation(format!(
                "invalid build session status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildProjectAssignment {
    pub id: String,
    pub repo_id: String,
    pub agent_id: String,
    pub role_label: String,
    pub responsibilities: String,
    pub file_scope: String,
    pub auto_read: bool,
    pub priority: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub description: String,
    pub instructions: String,
    pub default_dispatch_mode: BuildDispatchMode,
    pub default_execution_mode: BuildSessionMode,
    pub assignments: Vec<BuildProjectAssignment>,
    pub session_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildTaskCounts {
    pub total: usize,
    pub backlog: usize,
    pub in_progress: usize,
    pub review: usize,
    pub blocked: usize,
    pub done: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSession {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub repo_path: String,
    pub base_branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub mode: BuildSessionMode,
    pub dispatch_mode: BuildDispatchMode,
    pub status: BuildSessionStatus,
    pub summary: String,
    pub task_counts: BuildTaskCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRepoRequest {
    pub path: String,
    pub name: Option<String>,
    #[serde(default)]
    pub description: String,
    pub instructions: Option<String>,
    pub default_dispatch_mode: Option<String>,
    pub default_execution_mode: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRepoRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub instructions: Option<String>,
    pub default_dispatch_mode: Option<String>,
    pub default_execution_mode: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAssignmentInput {
    pub agent_id: String,
    #[serde(default)]
    pub role_label: String,
    #[serde(default)]
    pub responsibilities: String,
    #[serde(default)]
    pub file_scope: String,
    #[serde(default = "default_auto_read")]
    pub auto_read: bool,
    #[serde(default)]
    pub priority: i64,
}

fn default_auto_read() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceProjectAssignmentsRequest {
    pub assignments: Vec<ProjectAssignmentInput>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSessionsQuery {
    pub status: Option<String>,
    pub repo_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    pub title: String,
    pub repo_id: Option<String>,
    pub repo_path: Option<String>,
    pub mode: Option<String>,
    pub dispatch_mode: Option<String>,
    pub initial_message: Option<String>,
    pub target_agents: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
    pub mode: Option<String>,
    pub dispatch_mode: Option<String>,
    pub status: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringInput {
    pub run_id: String,
    pub request_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendSessionMessageRequest {
    pub message: String,
    pub mode: Option<String>,
    pub dispatch_mode: Option<String>,
    pub target_agents: Option<Vec<String>>,
    pub steering: Option<SteeringInput>,
}

fn require_build_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(BUILD_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `build` is off".into(),
        });
    }
    Ok(())
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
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
        "session".to_owned()
    } else {
        trimmed
    }
}

fn git_stdout(repo: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(repo).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn detect_default_branch(repo: &Path) -> String {
    git_stdout(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|b| b != "HEAD")
        .unwrap_or_else(|| "main".to_owned())
}

fn prepare_session_branch(repo_path: &str, title: &str, session_id: &str) -> (String, Option<String>) {
    let path = Path::new(repo_path);
    if repo_path.trim().is_empty() || !path.is_dir() {
        return ("main".to_owned(), None);
    }
    if git_stdout(path, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
        return ("main".to_owned(), None);
    }
    let base_branch = detect_default_branch(path);
    let short_id = &session_id[..session_id.len().min(6)];
    let branch_name = format!("build/{}-{short_id}", slugify(title));

    let created = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["checkout", "-b", &branch_name])
        .output();
    match created {
        Ok(out) if out.status.success() => (base_branch, Some(branch_name)),
        _ => {
            let switched = Command::new("git")
                .arg("-C")
                .arg(path)
                .args(["checkout", &branch_name])
                .output();
            if switched.is_ok_and(|out| out.status.success()) {
                (base_branch, Some(branch_name))
            } else {
                tracing::warn!(repo = %path.display(), branch = %branch_name, "could not create build session branch; continuing on current HEAD");
                (base_branch, None)
            }
        }
    }
}

fn map_assignment(row: sqlx::sqlite::SqliteRow) -> BuildProjectAssignment {
    let auto_read_int: i64 = row.get("auto_read");
    BuildProjectAssignment {
        id: row.get("id"),
        repo_id: row.get("repo_id"),
        agent_id: row.get("agent_id"),
        role_label: row.get("role_label"),
        responsibilities: row.get("responsibilities"),
        file_scope: row.get("file_scope"),
        auto_read: auto_read_int != 0,
        priority: row.get("priority"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

async fn load_repos_with_meta(
    pool: &sqlx::SqlitePool,
    repo_id: Option<&str>,
) -> Result<Vec<BuildRepo>> {
    let repo_rows = sqlx::query(
        "SELECT id, name, path, default_branch, description, instructions, \
         default_dispatch_mode, default_execution_mode, created_at, updated_at \
         FROM build_repos \
         WHERE (?1 IS NULL OR id = ?1) \
         ORDER BY updated_at DESC, id ASC",
    )
    .bind(repo_id)
    .fetch_all(pool)
    .await?;

    if repo_rows.is_empty() {
        return Ok(Vec::new());
    }

    let assign_rows = sqlx::query(
        "SELECT id, repo_id, agent_id, role_label, responsibilities, file_scope, \
         auto_read, priority, created_at, updated_at \
         FROM build_project_assignments \
         WHERE (?1 IS NULL OR repo_id = ?1) \
         ORDER BY priority ASC, agent_id ASC",
    )
    .bind(repo_id)
    .fetch_all(pool)
    .await?;

    let mut assignments_by_repo: HashMap<String, Vec<BuildProjectAssignment>> = HashMap::new();
    for row in assign_rows {
        let item = map_assignment(row);
        assignments_by_repo
            .entry(item.repo_id.clone())
            .or_default()
            .push(item);
    }

    let count_rows = sqlx::query(
        "SELECT repo_id, COUNT(*) AS cnt FROM build_sessions \
         WHERE repo_id IS NOT NULL AND (?1 IS NULL OR repo_id = ?1) \
         GROUP BY repo_id",
    )
    .bind(repo_id)
    .fetch_all(pool)
    .await?;
    let mut counts_by_repo: HashMap<String, usize> = HashMap::new();
    for row in count_rows {
        let rid: String = row.get("repo_id");
        let cnt: i64 = row.get("cnt");
        counts_by_repo.insert(rid, cnt.max(0) as usize);
    }

    let mut out = Vec::with_capacity(repo_rows.len());
    for row in repo_rows {
        let id: String = row.get("id");
        let dispatch_raw: String = row.get("default_dispatch_mode");
        let exec_raw: String = row.get("default_execution_mode");
        out.push(BuildRepo {
            assignments: assignments_by_repo.remove(&id).unwrap_or_default(),
            session_count: counts_by_repo.get(&id).copied().unwrap_or(0),
            id,
            name: row.get("name"),
            path: row.get("path"),
            default_branch: row.get("default_branch"),
            description: row.get("description"),
            instructions: row.get("instructions"),
            default_dispatch_mode: BuildDispatchMode::parse(&dispatch_raw)?,
            default_execution_mode: BuildSessionMode::parse(&exec_raw)?,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        });
    }
    Ok(out)
}

async fn load_repo_by_id(pool: &sqlx::SqlitePool, id: &str) -> Result<BuildRepo> {
    load_repos_with_meta(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown build repo: {id}")))
}

fn counts_for_session(tasks: &[BotTask], session_id: &str) -> BuildTaskCounts {
    let tag = format!("build:{session_id}");
    let mut counts = BuildTaskCounts::default();
    for task in tasks {
        if !task.labels.iter().any(|l| l == &tag) {
            continue;
        }
        counts.total += 1;
        match task.status {
            rushdino_agent::BotTaskStatus::Backlog => counts.backlog += 1,
            rushdino_agent::BotTaskStatus::InProgress => counts.in_progress += 1,
            rushdino_agent::BotTaskStatus::Review => counts.review += 1,
            rushdino_agent::BotTaskStatus::Blocked => counts.blocked += 1,
            rushdino_agent::BotTaskStatus::Done => counts.done += 1,
        }
    }
    counts
}

fn map_session(
    row: sqlx::sqlite::SqliteRow,
    tasks: &[BotTask],
    runs_by_conv: &HashMap<String, (String, String)>,
    project_names: &HashMap<String, String>,
) -> Result<BuildSession> {
    let id: String = row.get("id");
    let conversation_id: String = row.get("conversation_id");
    let repo_id: Option<String> = row.get("repo_id");
    let mode_raw: String = row.get("mode");
    let dispatch_raw: String = row.get("dispatch_mode");
    let status_raw: String = row.get("status");
    let active = runs_by_conv.get(&conversation_id);
    Ok(BuildSession {
        task_counts: counts_for_session(tasks, &id),
        active_run_id: active.map(|(rid, _)| rid.clone()),
        active_run_state: active.map(|(_, st)| st.clone()),
        project_name: repo_id.as_ref().and_then(|rid| project_names.get(rid).cloned()),
        id,
        title: row.get("title"),
        repo_id,
        repo_path: row.get("repo_path"),
        base_branch: row.get("base_branch"),
        branch_name: row.get("branch_name"),
        conversation_id,
        mission_id: row.get("mission_id"),
        mode: BuildSessionMode::parse(&mode_raw)?,
        dispatch_mode: BuildDispatchMode::parse(&dispatch_raw)?,
        status: BuildSessionStatus::parse(&status_raw)?,
        summary: row.get("summary"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

async fn project_name_map(pool: &sqlx::SqlitePool) -> Result<HashMap<String, String>> {
    let rows = sqlx::query("SELECT id, name FROM build_repos")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get::<String, _>("id"), row.get::<String, _>("name")))
        .collect())
}

async fn active_runs_map(state: &AppState) -> HashMap<String, (String, String)> {
    let Ok(runs) = state
        .runtime
        .agent_runtime()
        .list_runs(RunListFilter {
            limit: 100,
            ..Default::default()
        })
        .await
    else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for run in runs {
        if matches!(
            run.state,
            rushdino_agent::RunState::Queued
                | rushdino_agent::RunState::Running
                | rushdino_agent::RunState::AwaitingApproval
                | rushdino_agent::RunState::AwaitingInput
        ) {
            if let Some(conv_id) = run.conversation_id {
                map.entry(conv_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}

fn build_session_prompt(
    session: &BuildSession,
    project: Option<&BuildRepo>,
    user_message: &str,
) -> String {
    let repo_label = if session.repo_path.trim().is_empty() {
        "(workspace default)".to_owned()
    } else {
        session.repo_path.clone()
    };
    let project_label = project
        .map(|p| p.name.as_str())
        .or(session.project_name.as_deref())
        .unwrap_or("Workspace default");
    let branch_label = session
        .branch_name
        .clone()
        .unwrap_or_else(|| session.base_branch.clone());

    let mut sections = vec![format!(
        "[Build Session: {id} | Project: {project} | Repo: {repo} | Branch: {branch} | Mode: {mode} | Dispatch: {dispatch} | Mission: {mission} | Board label: build:{id}]",
        id = session.id,
        project = project_label,
        repo = repo_label,
        branch = branch_label,
        mode = session.mode.as_str(),
        dispatch = session.dispatch_mode.as_str(),
        mission = session.mission_id,
    )];

    if let Some(project) = project {
        if !project.instructions.trim().is_empty() {
            sections.push(format!(
                "Project Instructions:\n{}",
                project.instructions.trim()
            ));
        }
        if !project.assignments.is_empty() {
            let mut roster_lines = Vec::with_capacity(project.assignments.len());
            for item in &project.assignments {
                let role = if item.role_label.trim().is_empty() {
                    item.agent_id.as_str()
                } else {
                    item.role_label.as_str()
                };
                let scope = if item.file_scope.trim().is_empty() {
                    "general"
                } else {
                    item.file_scope.trim()
                };
                let resp = if item.responsibilities.trim().is_empty() {
                    "No extra details"
                } else {
                    item.responsibilities.trim()
                };
                roster_lines.push(format!(
                    "- {} ({role}): {resp} | scope: {scope} | auto_read: {}",
                    item.agent_id, item.auto_read
                ));
            }
            sections.push(format!("Assigned Project Bots:\n{}", roster_lines.join("\n")));
        }
    }

    sections.push(user_message.trim().to_owned());
    sections.join("\n\n")
}

async fn start_build_run(
    state: &AppState,
    session: &BuildSession,
    project: Option<&BuildRepo>,
    raw_message: &str,
) -> Result<Value> {
    let engine = state.engine()?;
    let skill_names = if engine.skill_manager().snapshot("build-workflow").is_ok() {
        vec!["build-workflow".to_owned()]
    } else {
        Vec::new()
    };
    let prompt = build_session_prompt(session, project, raw_message);
    let owner = state.operator.principal().id;
    let logical_owner = rushdino_common::digest::sha256_hex(json!([owner, Value::Null]).to_string());
    let request_id = Uuid::new_v4().to_string();
    let admission = crate::run_operations::start_with_mission(
        state.runtime.as_ref(),
        &logical_owner,
        None,
        &request_id,
        crate::run_operations::StartRunInput {
            message: prompt,
            conversation_id: Some(session.conversation_id.clone()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names,
        },
        Some(session.mission_id.clone()),
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (CommandStatus::Accepted | CommandStatus::Succeeded, Some(data)) => data,
        _ => {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_admission_unknown",
                message: format!("Run admission outcome is unknown for request {request_id}."),
            });
        }
    };
    let run = state.runtime.agent_runtime().get_run(&data.run.id).await?;
    Ok(serde_json::to_value(run).unwrap_or(json!({ "id": data.run.id })))
}

struct DispatchOutcome {
    run: Option<Value>,
    dispatched: Vec<BuildBotDispatchItem>,
    effective_dispatch_mode: BuildDispatchMode,
    fallback_reason: Option<&'static str>,
}

async fn dispatch_session_turn(
    state: &AppState,
    session: &BuildSession,
    raw_message: &str,
    target_agents: Option<&[String]>,
) -> Result<DispatchOutcome> {
    let project = match session.repo_id.as_deref() {
        Some(rid) => load_repos_with_meta(state.pool().as_ref(), Some(rid))
            .await?
            .into_iter()
            .next(),
        None => None,
    };

    if session.dispatch_mode == BuildDispatchMode::AssignedBots {
        let engine = state.engine()?;
        let targets = resolve_dispatch_targets(project.as_ref(), target_agents);
        if !targets.is_empty() {
            let project_name = project
                .as_ref()
                .map(|p| p.name.clone())
                .or_else(|| session.project_name.clone())
                .unwrap_or_else(|| "Workspace default".to_owned());
            let branch_label = session
                .branch_name
                .clone()
                .unwrap_or_else(|| session.base_branch.clone());
            let project_instructions = project
                .as_ref()
                .map(|p| p.instructions.clone())
                .unwrap_or_default();
            let dispatched = engine
                .dispatch_build_to_assigned_bots(BuildBotDispatchRequest {
                    session_id: session.id.clone(),
                    session_title: session.title.clone(),
                    conversation_id: session.conversation_id.clone(),
                    mission_id: session.mission_id.clone(),
                    project_id: session.repo_id.clone(),
                    project_name,
                    repo_path: session.repo_path.clone(),
                    branch_label,
                    execution_mode: session.mode.as_str().to_owned(),
                    project_instructions,
                    operator_message: raw_message.to_owned(),
                    targets,
                })
                .await?;
            if !dispatched.is_empty() {
                return Ok(DispatchOutcome {
                    run: None,
                    dispatched,
                    effective_dispatch_mode: BuildDispatchMode::AssignedBots,
                    fallback_reason: None,
                });
            }
        }
        // Safe fallback: never silently drop the prompt when no eligible auto_read bots exist.
        let run = start_build_run(state, session, project.as_ref(), raw_message).await?;
        return Ok(DispatchOutcome {
            run: Some(run),
            dispatched: Vec::new(),
            effective_dispatch_mode: BuildDispatchMode::MainCoordinator,
            fallback_reason: Some("no_assigned_bots"),
        });
    }

    let run = start_build_run(state, session, project.as_ref(), raw_message).await?;
    Ok(DispatchOutcome {
        run: Some(run),
        dispatched: Vec::new(),
        effective_dispatch_mode: BuildDispatchMode::MainCoordinator,
        fallback_reason: None,
    })
}

fn resolve_dispatch_targets(
    project: Option<&BuildRepo>,
    explicit_targets: Option<&[String]>,
) -> Vec<BuildBotDispatchTarget> {
    let assignments = project.map(|p| p.assignments.as_slice()).unwrap_or(&[]);
    if let Some(explicit) = explicit_targets {
        let mut requested = Vec::new();
        let mut seen = HashSet::new();
        for raw in explicit {
            let norm = normalize_agent_name(raw);
            if norm.is_empty() || !seen.insert(norm.clone()) {
                continue;
            }
            if let Some(existing) = assignments.iter().find(|a| a.agent_id == norm) {
                requested.push(BuildBotDispatchTarget {
                    agent_id: existing.agent_id.clone(),
                    role_label: existing.role_label.clone(),
                    responsibilities: existing.responsibilities.clone(),
                    file_scope: existing.file_scope.clone(),
                });
            } else {
                requested.push(BuildBotDispatchTarget {
                    agent_id: norm,
                    role_label: String::new(),
                    responsibilities: String::new(),
                    file_scope: String::new(),
                });
            }
        }
        if !requested.is_empty() {
            return requested;
        }
    }

    assignments
        .iter()
        .filter(|item| item.auto_read)
        .map(|item| BuildBotDispatchTarget {
            agent_id: item.agent_id.clone(),
            role_label: item.role_label.clone(),
            responsibilities: item.responsibilities.clone(),
            file_scope: item.file_scope.clone(),
        })
        .collect()
}

async fn load_session_row(state: &AppState, id: &str) -> Result<BuildSession> {
    let row = sqlx::query(
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, mode, dispatch_mode, status, summary, created_at, updated_at \
         FROM build_sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(state.pool().as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown build session: {id}")))?;
    let tasks = BotTaskStore::new(state.pool()).list(None, None, None).await?;
    let runs = active_runs_map(state).await;
    let names = project_name_map(state.pool().as_ref()).await?;
    map_session(row, &tasks, &runs, &names)
}

pub async fn list_repos(State(state): State<AppState>) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let items = load_repos_with_meta(state.pool().as_ref(), None).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn register_repo(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRepoRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    let raw_path = payload.path.trim();
    if raw_path.is_empty() {
        return Err(AppError::Validation("repository path is required".into()));
    }
    let canonical = PathBuf::from(raw_path).canonicalize().map_err(|err| {
        AppError::Validation(format!("repository path `{raw_path}` is invalid: {err}"))
    })?;
    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "repository path `{raw_path}` must be an existing directory"
        )));
    }
    let path_str = canonical.to_string_lossy().into_owned();
    let default_branch = detect_default_branch(&canonical);
    let name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            canonical
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "repo".to_owned());
    let dispatch_opt = payload
        .default_dispatch_mode
        .as_deref()
        .map(BuildDispatchMode::parse)
        .transpose()?;
    let exec_opt = payload
        .default_execution_mode
        .as_deref()
        .map(BuildSessionMode::parse)
        .transpose()?;

    let now = now_iso();
    let existing = sqlx::query(
        "SELECT id, instructions, default_dispatch_mode, default_execution_mode \
         FROM build_repos WHERE path = ?1",
    )
    .bind(&path_str)
    .fetch_optional(state.pool().as_ref())
    .await?;
    if let Some(row) = existing {
        let id: String = row.get("id");
        let next_instructions = payload
            .instructions
            .as_deref()
            .map(str::trim)
            .unwrap_or_else(|| row.get::<&str, _>("instructions"))
            .to_owned();
        let next_dispatch = dispatch_opt
            .map(|d| d.as_str().to_owned())
            .unwrap_or_else(|| row.get("default_dispatch_mode"));
        let next_exec = exec_opt
            .map(|m| m.as_str().to_owned())
            .unwrap_or_else(|| row.get("default_execution_mode"));
        sqlx::query(
            "UPDATE build_repos \
             SET name = ?1, default_branch = ?2, description = ?3, instructions = ?4, \
                 default_dispatch_mode = ?5, default_execution_mode = ?6, updated_at = ?7 \
             WHERE id = ?8",
        )
        .bind(&name)
        .bind(&default_branch)
        .bind(payload.description.trim())
        .bind(&next_instructions)
        .bind(&next_dispatch)
        .bind(&next_exec)
        .bind(&now)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
        return Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?));
    }

    let id = Uuid::new_v4().to_string();
    let instructions = payload.instructions.as_deref().map(str::trim).unwrap_or("");
    let default_dispatch = dispatch_opt.unwrap_or_default().as_str();
    let default_exec = exec_opt.unwrap_or_default().as_str();
    sqlx::query(
        "INSERT INTO build_repos (id, name, path, default_branch, description, instructions, \
         default_dispatch_mode, default_execution_mode, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&path_str)
    .bind(&default_branch)
    .bind(payload.description.trim())
    .bind(instructions)
    .bind(default_dispatch)
    .bind(default_exec)
    .bind(&now)
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

pub async fn update_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateRepoRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    let current = load_repo_by_id(state.pool().as_ref(), &id).await?;
    let next_name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&current.name)
        .to_owned();
    let next_description = payload
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or(&current.description)
        .to_owned();
    let next_instructions = payload
        .instructions
        .as_deref()
        .map(str::trim)
        .unwrap_or(&current.instructions)
        .to_owned();
    let next_dispatch = match payload.default_dispatch_mode.as_deref() {
        Some(raw) => BuildDispatchMode::parse(raw)?,
        None => current.default_dispatch_mode,
    };
    let next_exec = match payload.default_execution_mode.as_deref() {
        Some(raw) => BuildSessionMode::parse(raw)?,
        None => current.default_execution_mode,
    };
    let now = now_iso();
    sqlx::query(
        "UPDATE build_repos \
         SET name = ?1, description = ?2, instructions = ?3, \
             default_dispatch_mode = ?4, default_execution_mode = ?5, updated_at = ?6 \
         WHERE id = ?7",
    )
    .bind(&next_name)
    .bind(&next_description)
    .bind(&next_instructions)
    .bind(next_dispatch.as_str())
    .bind(next_exec.as_str())
    .bind(&now)
    .bind(&id)
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

pub async fn delete_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let res = sqlx::query("DELETE FROM build_repos WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn list_project_assignments(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let repo = load_repo_by_id(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({
        "repoId": repo.id,
        "items": repo.assignments,
    })))
}

pub async fn replace_project_assignments(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<ReplaceProjectAssignmentsRequest>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let _repo = load_repo_by_id(state.pool().as_ref(), &id).await?;

    let engine = state.engine_opt();
    let offline = if engine.is_none() {
        Some(offline_agent_manager(&state).await?)
    } else {
        None
    };

    let mut seen = HashSet::new();
    struct NormalizedAssignment {
        agent_id: String,
        role_label: String,
        responsibilities: String,
        file_scope: String,
        auto_read: bool,
        priority: i64,
    }
    let mut normalized = Vec::with_capacity(payload.assignments.len());
    for (idx, item) in payload.assignments.into_iter().enumerate() {
        let agent_id = normalize_agent_name(&item.agent_id);
        if agent_id.is_empty() || agent_id == "main" {
            return Err(AppError::Validation(
                "project bot assignment agentId must name a non-main bot".into(),
            ));
        }
        if !seen.insert(agent_id.clone()) {
            return Err(AppError::Validation(format!(
                "duplicate bot `{agent_id}` in project assignments"
            )));
        }
        let known = match engine.as_ref() {
            Some(eng) => eng.agent_manager().get(&agent_id).is_some(),
            None => offline
                .as_ref()
                .expect("offline manager")
                .get(&agent_id)
                .is_some(),
        };
        if !known {
            return Err(AppError::Validation(format!(
                "unknown bot `{agent_id}` in project assignments"
            )));
        }
        normalized.push(NormalizedAssignment {
            agent_id,
            role_label: item.role_label.trim().to_owned(),
            responsibilities: item.responsibilities.trim().to_owned(),
            file_scope: item.file_scope.trim().to_owned(),
            auto_read: item.auto_read,
            priority: if item.priority == 0 {
                idx as i64
            } else {
                item.priority
            },
        });
    }

    let now = now_iso();
    let mut tx = state.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM build_project_assignments WHERE repo_id = ?1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    for item in &normalized {
        let row_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO build_project_assignments \
             (id, repo_id, agent_id, role_label, responsibilities, file_scope, auto_read, priority, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )
        .bind(&row_id)
        .bind(&id)
        .bind(&item.agent_id)
        .bind(&item.role_label)
        .bind(&item.responsibilities)
        .bind(&item.file_scope)
        .bind(if item.auto_read { 1_i64 } else { 0_i64 })
        .bind(item.priority)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE build_repos SET updated_at = ?1 WHERE id = ?2")
        .bind(&now)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let updated = load_repo_by_id(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({
        "repoId": updated.id,
        "items": updated.assignments,
    })))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    Query(query): Query<ListSessionsQuery>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let status_filter = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(BuildSessionStatus::parse)
        .transpose()?;
    let rows = sqlx::query(
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, mode, dispatch_mode, status, summary, created_at, updated_at \
         FROM build_sessions \
         WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR repo_id = ?2) \
         ORDER BY updated_at DESC, id ASC",
    )
    .bind(status_filter.map(|s| s.as_str()))
    .bind(query.repo_id.as_deref().filter(|s| !s.trim().is_empty()))
    .fetch_all(state.pool().as_ref())
    .await?;
    let tasks = BotTaskStore::new(state.pool()).list(None, None, None).await?;
    let runs = active_runs_map(&state).await;
    let names = project_name_map(state.pool().as_ref()).await?;
    let items: Vec<BuildSession> = rows
        .into_iter()
        .map(|row| map_session(row, &tasks, &runs, &names))
        .collect::<Result<Vec<_>>>()?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_session(
    State(state): State<AppState>,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    let title = payload.title.trim();
    if title.is_empty() {
        return Err(AppError::Validation("build session title is required".into()));
    }

    let (repo_id, repo_path, default_mode, default_dispatch) = if let Some(rid) = payload
        .repo_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let repo = load_repo_by_id(state.pool().as_ref(), rid).await?;
        (
            Some(repo.id),
            repo.path,
            repo.default_execution_mode,
            repo.default_dispatch_mode,
        )
    } else if let Some(path) = payload
        .repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let canonical = PathBuf::from(path).canonicalize().map_err(|err| {
            AppError::Validation(format!("repository path `{path}` is invalid: {err}"))
        })?;
        if !canonical.is_dir() {
            return Err(AppError::Validation(format!(
                "repository path `{path}` must be an existing directory"
            )));
        }
        (
            None,
            canonical.to_string_lossy().into_owned(),
            BuildSessionMode::AutoRun,
            BuildDispatchMode::MainCoordinator,
        )
    } else {
        (
            None,
            state.config().data_dir.to_string_lossy().into_owned(),
            BuildSessionMode::AutoRun,
            BuildDispatchMode::MainCoordinator,
        )
    };

    let mode = match payload.mode.as_deref() {
        Some(raw) => BuildSessionMode::parse(raw)?,
        None => default_mode,
    };
    let dispatch_mode = match payload.dispatch_mode.as_deref() {
        Some(raw) => BuildDispatchMode::parse(raw)?,
        None => default_dispatch,
    };

    let id = Uuid::new_v4().to_string();
    let (base_branch, branch_name) = prepare_session_branch(&repo_path, title, &id);
    let conversation = ConversationManager::new(state.pool())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Build: {title}"),
        )
        .await?;
    let mission_id = format!("build-{}", &id[..8]);
    let has_initial = payload
        .initial_message
        .as_deref()
        .is_some_and(|m| !m.trim().is_empty());
    let initial_status = if has_initial && state.engine_opt().is_some() {
        if dispatch_mode == BuildDispatchMode::AssignedBots {
            BuildSessionStatus::Building
        } else {
            BuildSessionStatus::Analyzing
        }
    } else {
        BuildSessionStatus::Intake
    };
    let now = now_iso();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, \
         conversation_id, mission_id, mode, dispatch_mode, status, summary, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, '', ?12, ?13)",
    )
    .bind(&id)
    .bind(title)
    .bind(&repo_id)
    .bind(&repo_path)
    .bind(&base_branch)
    .bind(&branch_name)
    .bind(&conversation.id)
    .bind(&mission_id)
    .bind(mode.as_str())
    .bind(dispatch_mode.as_str())
    .bind(initial_status.as_str())
    .bind(&now)
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;

    let mut session = load_session_row(&state, &id).await?;
    if let Some(msg) = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if state.engine_opt().is_some() {
            let outcome =
                dispatch_session_turn(&state, &session, msg, payload.target_agents.as_deref())
                    .await?;
            if outcome.effective_dispatch_mode != session.dispatch_mode {
                let next = if outcome.effective_dispatch_mode == BuildDispatchMode::AssignedBots {
                    BuildSessionStatus::Building
                } else {
                    BuildSessionStatus::Analyzing
                };
                sqlx::query("UPDATE build_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
                    .bind(next.as_str())
                    .bind(now_iso())
                    .bind(&id)
                    .execute(state.pool().as_ref())
                    .await?;
            }
            session = load_session_row(&state, &id).await?;
        }
    }
    Ok(Json(session))
}

pub async fn get_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let project = match session.repo_id.as_deref() {
        Some(rid) => load_repos_with_meta(state.pool().as_ref(), Some(rid))
            .await?
            .into_iter()
            .next(),
        None => None,
    };
    let tag = format!("build:{}", session.id);
    let tasks: Vec<BotTask> = BotTaskStore::new(state.pool())
        .list(None, None, None)
        .await?
        .into_iter()
        .filter(|task| task.labels.iter().any(|l| l == &tag))
        .collect();
    let team_messages: Vec<AgentMessage> = AgentMessageStore::new(state.pool())
        .list_for_chat_or_mission(&session.conversation_id, &session.mission_id, 100)
        .await?;
    Ok(Json(json!({
        "session": session,
        "project": project,
        "tasks": tasks,
        "teamMessages": team_messages,
    })))
}

pub async fn update_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    let current = load_session_row(&state, &id).await?;
    let next_title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&current.title)
        .to_owned();
    let next_mode = match payload.mode.as_deref() {
        Some(raw) => BuildSessionMode::parse(raw)?,
        None => current.mode,
    };
    let next_dispatch = match payload.dispatch_mode.as_deref() {
        Some(raw) => BuildDispatchMode::parse(raw)?,
        None => current.dispatch_mode,
    };
    let next_status = match payload.status.as_deref() {
        Some(raw) => BuildSessionStatus::parse(raw)?,
        None => current.status,
    };
    let next_summary = payload
        .summary
        .as_deref()
        .map(str::trim)
        .unwrap_or(&current.summary)
        .to_owned();
    let now = now_iso();
    sqlx::query(
        "UPDATE build_sessions SET title = ?1, mode = ?2, dispatch_mode = ?3, status = ?4, summary = ?5, updated_at = ?6 WHERE id = ?7",
    )
    .bind(&next_title)
    .bind(next_mode.as_str())
    .bind(next_dispatch.as_str())
    .bind(next_status.as_str())
    .bind(&next_summary)
    .bind(&now)
    .bind(&id)
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_session_row(&state, &id).await?))
}

pub async fn send_session_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendSessionMessageRequest>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let msg = payload.message.trim();
    if msg.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    let mut session = load_session_row(&state, &id).await?;
    let next_mode = payload
        .mode
        .as_deref()
        .map(BuildSessionMode::parse)
        .transpose()?;
    let next_dispatch = payload
        .dispatch_mode
        .as_deref()
        .map(BuildDispatchMode::parse)
        .transpose()?;

    if next_mode.is_some() || next_dispatch.is_some() {
        let mode = next_mode.unwrap_or(session.mode);
        let dispatch_mode = next_dispatch.unwrap_or(session.dispatch_mode);
        let now = now_iso();
        sqlx::query(
            "UPDATE build_sessions SET mode = ?1, dispatch_mode = ?2, updated_at = ?3 WHERE id = ?4",
        )
        .bind(mode.as_str())
        .bind(dispatch_mode.as_str())
        .bind(&now)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
        session.mode = mode;
        session.dispatch_mode = dispatch_mode;
    }

    if let Some(steering) = payload.steering {
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &steering.request_id, msg)
            .await?;
        let now = now_iso();
        sqlx::query("UPDATE build_sessions SET updated_at = ?1 WHERE id = ?2")
            .bind(&now)
            .bind(&id)
            .execute(state.pool().as_ref())
            .await?;
        let refreshed = load_session_row(&state, &id).await?;
        return Ok(Json(json!({
            "session": refreshed,
            "run": snapshot,
            "dispatched": [],
            "effectiveDispatchMode": "main_coordinator",
        })));
    }

    let outcome = dispatch_session_turn(&state, &session, msg, payload.target_agents.as_deref()).await?;
    let next_status = if matches!(
        session.status,
        BuildSessionStatus::Intake | BuildSessionStatus::Done | BuildSessionStatus::WaitingUser
    ) {
        if outcome.effective_dispatch_mode == BuildDispatchMode::AssignedBots {
            BuildSessionStatus::Building
        } else {
            BuildSessionStatus::Analyzing
        }
    } else {
        session.status
    };
    let now = now_iso();
    sqlx::query("UPDATE build_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(next_status.as_str())
        .bind(&now)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    let refreshed = load_session_row(&state, &id).await?;
    Ok(Json(json!({
        "session": refreshed,
        "run": outcome.run,
        "dispatched": outcome.dispatched,
        "effectiveDispatchMode": outcome.effective_dispatch_mode,
        "fallbackReason": outcome.fallback_reason,
    })))
}

pub async fn delete_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let res = sqlx::query("DELETE FROM build_sessions WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build session: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn bootstrap_team(State(state): State<AppState>) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let presets = [
        PersistTeammateInput {
            name: "build-architect".into(),
            display_name: Some("Architect".into()),
            description: Some(
                "Analyzes codebase impact, designs module boundaries, and splits multi-file work cleanly."
                    .into(),
            ),
            system_prompt: "You are Architect, a senior systems planner. Inspect code read-only, map exact file boundaries, surface risks, and propose clean non-overlapping sub-tasks with verifiable proof criteria."
                .into(),
            rules: Some("Keep analysis concise, grounded in actual file paths, and avoid overlapping file ownership between bots.".into()),
            icon: Some("🧱".into()),
            tools: Some("read, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("architecture,planning,design".into()),
            temperament: Some("analytical".into()),
            profile_id: None,
            model: None,
            model_tier: Some("balanced".into()),
            effort: None,
            owns: Some("Impact analysis, file-scope partitioning, and technical specifications.".into()),
            anti_jobs: Some("Do not edit production files during read-only triage; do not assign overlapping files.".into()),
            oversight: Some("hand_over".into()),
            proof_requirements: Some("Cited file paths, dependency order, and verification criteria.".into()),
            create: false,
        },
        PersistTeammateInput {
            name: "build-engineer".into(),
            display_name: Some("Builder".into()),
            description: Some(
                "Implements scoped changes, writes focused unit/integration tests, and runs local lint/build checks."
                    .into(),
            ),
            system_prompt: "You are Builder, a pragmatic software engineer. Implement only the files and acceptance criteria assigned to your task, keep code minimal and clean, and run targeted tests before reporting completion."
                .into(),
            rules: Some("Stay strictly within assigned file boundaries and run lint/tests after your final edit.".into()),
            icon: Some("🛠️".into()),
            tools: Some("read, write, edit, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("implementation,coding,testing".into()),
            temperament: Some("pragmatic".into()),
            profile_id: None,
            model: None,
            model_tier: Some("fast".into()),
            effort: None,
            owns: Some("Scoped code implementation, unit tests, and local build verification.".into()),
            anti_jobs: Some("Do not edit files outside your task scope or skip post-edit checks.".into()),
            oversight: Some("review".into()),
            proof_requirements: Some("Modified file paths and exact test/lint command pass output.".into()),
            create: false,
        },
        PersistTeammateInput {
            name: "build-reviewer".into(),
            display_name: Some("Reviewer".into()),
            description: Some(
                "Reviews full diffs for bugs, contract drift, security regressions, and global check results."
                    .into(),
            ),
            system_prompt: "You are Reviewer, an exacting code and security auditor. Inspect diffs, check documentation and contracts, run verification commands, and either approve with proof or send exact actionable defects back to the author."
                .into(),
            rules: Some("Verify every claim against actual files and fresh command outputs; never hand-wave failures.".into()),
            icon: Some("🔍".into()),
            tools: Some("read, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("review,security,verification".into()),
            temperament: Some("thorough".into()),
            profile_id: None,
            model: None,
            model_tier: Some("balanced".into()),
            effort: None,
            owns: Some("Diff review, security/regression verification, and release readiness sign-off.".into()),
            anti_jobs: Some("Do not approve without verified check output; do not silently rewrite another bot's branch without noting it.".into()),
            oversight: Some("hand_over".into()),
            proof_requirements: Some("Verified diff review findings and passing check outputs.".into()),
            create: false,
        },
    ];

    let mut created = Vec::new();
    let mut existing = Vec::new();
    let engine = state.engine_opt();
    let offline = if engine.is_none() {
        Some(offline_agent_manager(&state).await?)
    } else {
        None
    };

    for preset in presets {
        let already = match engine.as_ref() {
            Some(eng) => eng.agent_manager().get(&preset.name).is_some(),
            None => offline
                .as_ref()
                .expect("offline manager")
                .get(&preset.name)
                .is_some(),
        };
        if already {
            existing.push(preset.name);
            continue;
        }
        let id = preset.name.clone();
        match engine.as_ref() {
            Some(eng) => {
                eng.persist_teammate(preset).await?;
            }
            None => {
                persist_teammate_async(offline.as_ref().expect("offline manager"), preset).await?;
            }
        }
        created.push(id);
    }

    Ok(Json(json!({
        "created": created,
        "existing": existing,
    })))
}
