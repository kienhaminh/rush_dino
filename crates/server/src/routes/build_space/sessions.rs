use std::path::Path;

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use crate::spaces::build::{
    advance_session_status_row, delete_session_row, detect_default_branch, find_repo_id_by_path,
    get_session_detail, insert_session_row, list_sessions_rows, load_repo_by_id,
    measure_session_disk, project_source, session_mission_id, set_pin_row, touch_session_row,
    update_session_row, worktrees, BuildSession, BuildSessionStatus, UpdateSessionRequest,
};
use crate::state::AppState;

use super::{load_session_row, require_build_enabled, session_worktree, PinRequest};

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
    pub initial_message: Option<String>,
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
    pub steering: Option<SteeringInput>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionQuery {
    #[serde(default)]
    pub force: bool,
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

/// Starts the session's own worktree on a new `build/<slug>-<id>` branch when the project is a
/// repository's top level with its own `.git`; any other folder works in place with no branch.
/// Returns `(base_branch, branch_name, worktree_path)`.
async fn prepare_session_worktree(
    repo_path: &str,
    title: &str,
    session_id: &str,
) -> Result<(String, Option<String>, Option<String>)> {
    let project = Path::new(repo_path).to_path_buf();
    let short_id = session_id[..session_id.len().min(6)].to_owned();
    let name = format!("{}-{short_id}", slugify(title));
    let branch = format!("build/{name}");
    tokio::task::spawn_blocking(move || {
        let Some(worktree) = worktrees::create(&project, &name, &branch)? else {
            return Ok(("main".to_owned(), None, None));
        };
        Ok((
            detect_default_branch(&project),
            Some(branch),
            Some(worktree.path.to_string_lossy().into_owned()),
        ))
    })
    .await
    .map_err(|error| AppError::Agent(format!("worktree setup failed: {error}")))?
}

fn build_session_prompt(session: &BuildSession, user_message: &str) -> String {
    let project = session
        .project_name
        .as_deref()
        .unwrap_or("Workspace default");
    let repo = session
        .worktree_path
        .as_deref()
        .or(Some(session.repo_path.as_str()))
        .filter(|path| !path.trim().is_empty())
        .unwrap_or("(workspace default)");
    let branch = session
        .branch_name
        .as_deref()
        .unwrap_or(&session.base_branch);
    format!(
        "[Build Session: {id} | Project: {project} | Repo: {repo} | Branch: {branch} | Mission: {mission} | Board label: build:{id}]\n\n{user_message}",
        id = session.id,
        mission = session.mission_id,
    )
}

async fn start_build_run(
    state: &AppState,
    session: &BuildSession,
    raw_message: &str,
) -> Result<Value> {
    // Every turn on this mission works in, and writes only to, the project folder; re-checked
    // here so a project removed or moved since the session started never runs unfenced.
    let repo_id = session.repo_id.as_deref().ok_or_else(|| {
        AppError::Validation("this session has no project; start a new session in a project".into())
    })?;
    let repo = load_repo_by_id(state.pool().as_ref(), repo_id).await?;
    let folder = project_source::validate_folder(
        &repo.path,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )?;
    // A session with its own working copy is pinned to it; the project's `.git` is never part of
    // what its bots may write.
    let workspace = match session.worktree_path.as_deref() {
        Some(recorded) => worktrees::locate(&folder, Path::new(recorded))?.path,
        None => folder,
    };
    rushdino_agent::mission_folders::pin(state.pool().as_ref(), &session.mission_id, &workspace)
        .await?;
    // Turns on this mission recall the project's Memory (docs/features/memory.md, One store).
    rushdino_agent::memory_scope::set_project(
        state.pool().as_ref(),
        &session.mission_id,
        Some(repo_id),
    )
    .await?;
    let prompt = build_session_prompt(session, raw_message);
    let owner = state.operator.principal().id;
    let logical_owner =
        rushdino_common::digest::sha256_hex(json!([owner, Value::Null]).to_string());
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
            skill_names: vec!["build-workflow".to_owned()],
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

/// Pins or unpins a session for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    set_pin_row(state.pool().as_ref(), "build_sessions", &id, payload.pinned).await?;
    Ok(Json(load_session_row(&state, &id).await?))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    Query(query): Query<ListSessionsQuery>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let items = list_sessions_rows(
        &state.pool(),
        state.runtime.agent_runtime().as_ref(),
        query.status.as_deref(),
        query.repo_id.as_deref(),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_session(
    State(state): State<AppState>,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    let title = payload.title.trim();
    if title.is_empty() {
        return Err(AppError::Validation(
            "build session title is required".into(),
        ));
    }

    let runtime_home = &state.config().data_dir;
    let user_home = dirs::home_dir();
    let (repo_id, repo_path) = if let Some(repo_id) = payload
        .repo_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        let repo = load_repo_by_id(state.pool().as_ref(), repo_id).await?;
        (
            repo.id,
            project_source::validate_folder(&repo.path, runtime_home, user_home.as_deref())?,
        )
    } else if let Some(path) = payload.repo_path.as_deref() {
        let folder =
            project_source::validate_folder(path.trim(), runtime_home, user_home.as_deref())?;
        let repo_id =
            find_repo_id_by_path(state.pool().as_ref(), folder.to_string_lossy().as_ref())
                .await?
                .ok_or_else(|| {
                    AppError::Validation(
                        "register the project folder before creating a session".into(),
                    )
                })?;
        (repo_id, folder)
    } else {
        return Err(AppError::Validation(
            "a registered project is required".into(),
        ));
    };
    let repo_path = repo_path.to_string_lossy().into_owned();
    let initial_message = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty());
    if initial_message.is_some() {
        state.engine()?;
    }

    let id = Uuid::new_v4().to_string();
    // Read from the database first; git (hardened, read-only) runs only to tell whether the
    // refusal applies, since a folder without its own `.git` works in place anyway.
    use rushdino_agent::mission_folders::{untrusted, Untrusted};
    let trust = untrusted(state.pool().as_ref(), Path::new(&repo_path)).await?;
    if trust.is_some() && worktrees::own_git_dir(Path::new(&repo_path)).is_some() {
        match trust {
            Some(Untrusted::PinnedInPlace) => return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "project_pinned_in_place",
                message: "a session working in this project's folder itself (or a folder above it) can write its .git; delete that session before starting one with its own worktree".into(),
            }),
            Some(Untrusted::NeedsReview) => return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "project_needs_review",
                message: "a removed session worked in this project's folder itself and could have changed its .git; check .git/config, .git/hooks and .git/info/attributes, then confirm the review".into(),
            }),
            None => {}
        }
    }
    let (base_branch, branch_name, worktree_path) =
        prepare_session_worktree(&repo_path, title, &id).await?;
    let conversation = ConversationManager::new(state.pool())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Build: {title}"),
        )
        .await?;
    let mission_id = format!("build-{id}");
    let initial_status = if initial_message.is_some() {
        BuildSessionStatus::Analyzing
    } else {
        BuildSessionStatus::Intake
    };
    insert_session_row(
        state.pool().as_ref(),
        &id,
        title,
        &repo_id,
        &repo_path,
        &base_branch,
        branch_name.as_deref(),
        &conversation.id,
        &mission_id,
        initial_status,
        worktree_path.as_deref(),
    )
    .await?;

    let session = load_session_row(&state, &id).await?;
    if let Some(message) = initial_message {
        start_build_run(&state, &session, message).await?;
        return Ok(Json(load_session_row(&state, &id).await?));
    }
    Ok(Json(session))
}

pub async fn get_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    Ok(Json(
        get_session_detail(&state.pool(), state.runtime.agent_runtime().as_ref(), &id).await?,
    ))
}

pub async fn update_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    Ok(Json(
        update_session_row(
            &state.pool(),
            state.runtime.agent_runtime().as_ref(),
            &id,
            payload,
        )
        .await?,
    ))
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
    let session = load_session_row(&state, &id).await?;
    if let Some(steering) = payload.steering {
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &steering.request_id, msg)
            .await?;
        touch_session_row(state.pool().as_ref(), &id).await?;
        let refreshed = load_session_row(&state, &id).await?;
        return Ok(Json(json!({
            "session": refreshed,
            "run": snapshot,
        })));
    }

    let run = start_build_run(&state, &session, msg).await?;
    let next_status = if matches!(
        session.status,
        BuildSessionStatus::Intake | BuildSessionStatus::Done | BuildSessionStatus::WaitingUser
    ) {
        BuildSessionStatus::Analyzing
    } else {
        session.status
    };
    advance_session_status_row(state.pool().as_ref(), &id, next_status).await?;
    let refreshed = load_session_row(&state, &id).await?;
    Ok(Json(json!({
        "session": refreshed,
        "run": run,
    })))
}

pub async fn delete_session(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<DeleteSessionQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let Some(mission) = session_mission_id(state.pool().as_ref(), &id).await? else {
        return Err(AppError::NotFound(format!("unknown build session: {id}")));
    };
    let worktree = session_worktree(&state, &id).await?;
    if let (Some((project, worktree, branch)), false) = (worktree.as_ref(), query.force) {
        let (project, worktree, branch) = (
            project.clone(),
            worktree.clone(),
            branch.clone().unwrap_or_default(),
        );
        let dirty = tokio::task::spawn_blocking(move || {
            worktrees::has_uncommitted_changes(&project, &worktree, &branch)
        })
        .await
        .map_err(|error| AppError::Agent(format!("worktree check failed: {error}")))??;
        if dirty {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "worktree_has_changes",
                message: "this session's worktree has uncommitted changes; commit them or delete with force".into(),
            });
        }
    }
    rushdino_agent::mission_folders::retire_and_stop(
        state.pool().as_ref(),
        state.runtime.background_processes(),
        &mission,
    )
    .await?;
    if let Some((project, worktree, branch)) = worktree {
        tokio::task::spawn_blocking(move || {
            // Best effort: the branch reaches the project before its working copy goes.
            if let Some(branch) = branch.as_deref() {
                let _ = worktrees::sync_branch(&project, &worktree, branch);
            }
            worktrees::remove(&worktree)
        })
        .await
        .map_err(|error| AppError::Agent(format!("worktree removal failed: {error}")))??;
    }
    delete_session_row(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

/// Bytes a session's worktree takes on disk, measured now.
pub async fn session_disk(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    Ok(Json(
        measure_session_disk(&state.pool(), state.runtime.agent_runtime().as_ref(), &id).await?,
    ))
}
