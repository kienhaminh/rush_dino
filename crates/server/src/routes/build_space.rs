//! Routes for the Space Build (`builtin:build`) project folders and Main-led sessions.
//! Shared domain queries and types live in `crate::build_space_domain`.

use std::path::Path;
use std::process::Command;

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::header,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_agent::{
    conversation::ConversationManager, persist_teammate_async, PersistTeammateInput,
};
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use super::agents::offline_agent_manager;
use crate::build_space_domain::{
    get_session_detail, list_sessions_rows, load_repo_by_id, load_repos_with_meta,
    load_session_by_id, measure_repo_disk, measure_session_disk, now_iso, session_worktree_in,
    update_session_row, BuildRepo, BuildSession, BuildSessionStatus, UpdateSessionRequest,
};
use crate::state::AppState;

const BUILD_SPACE_ID: &str = "build";

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseFoldersQuery {
    pub path: Option<String>,
    pub show_hidden: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRepoRequest {
    /// An existing local folder; or
    pub path: Option<String>,
    /// a GitHub repository URL, cloned into `clone_into` (default `~/RushDino/<repo>`).
    pub url: Option<String>,
    pub clone_into: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRepoRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct PinRequest {
    pub pinned: bool,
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

/// GET /api/spaces/build/folders — browse directories on the operator's machine.
pub async fn browse_folders(
    State(state): State<AppState>,
    Query(query): Query<BrowseFoldersQuery>,
) -> Result<Json<crate::build_project_source::FolderBrowseResult>> {
    require_build_enabled(&state)?;
    let runtime_home = state.config().data_dir.clone();
    let user_home = dirs::home_dir();
    let path = query.path;
    let show_hidden = query.show_hidden.unwrap_or(false);
    let result = tokio::task::spawn_blocking(move || {
        crate::build_project_source::browse_folders(
            path.as_deref(),
            &runtime_home,
            user_home.as_deref(),
            show_hidden,
        )
    })
    .await
    .map_err(|err| AppError::Agent(format!("folder browse task failed: {err}")))??;
    Ok(Json(result))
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

/// `git -C <repo>` with the repository's own hooks, fsmonitor and lazy fetches turned off. A
/// project folder is writable to its session's turns, so its `.git/hooks` or `.git/config` may
/// hold code a bot planted; the server runs these commands outside the fence and must not run it.
fn git(repo: &Path) -> Command {
    crate::build_worktrees::git(repo)
}

fn git_stdout(repo: &Path, args: &[&str]) -> Option<String> {
    let output = git(repo).args(args).output().ok()?;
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
        let Some(worktree) = crate::build_worktrees::create(&project, &name, &branch)? else {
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
    let folder = crate::build_project_source::validate_folder(
        &repo.path,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )?;
    // A session with its own working copy is pinned to it; the project's `.git` is never part of
    // what its bots may write.
    let workspace = match session.worktree_path.as_deref() {
        Some(recorded) => crate::build_worktrees::locate(&folder, Path::new(recorded))?.path,
        None => folder,
    };
    rushdino_agent::mission_folders::pin(state.pool().as_ref(), &session.mission_id, &workspace)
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

async fn load_session_row(state: &AppState, id: &str) -> Result<BuildSession> {
    load_session_by_id(&state.pool(), state.runtime.agent_runtime().as_ref(), id).await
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
    let runtime_home = &state.config().data_dir;
    let user_home = dirs::home_dir();
    let path = payload
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let url = payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    let (canonical, source_url) = match (path, url) {
        (Some(path), None) => (
            crate::build_project_source::validate_folder(path, runtime_home, user_home.as_deref())?,
            None,
        ),
        (None, Some(url)) => {
            let repo = crate::build_project_source::parse_github_url(url)?;
            let dest = crate::build_project_source::clone_target(
                &repo,
                payload.clone_into.as_deref(),
                runtime_home,
                user_home.as_deref(),
            )?;
            crate::build_project_source::clone_into(&repo, &dest).await?;
            let folder = crate::build_project_source::validate_folder(
                &dest.to_string_lossy(),
                runtime_home,
                user_home.as_deref(),
            )?;
            (folder, Some(repo.url))
        }
        _ => {
            return Err(AppError::Validation(
                "give either a project folder `path` or a GitHub `url`".into(),
            ))
        }
    };
    let path = canonical.to_string_lossy();
    let default_branch = detect_default_branch(&canonical);
    let name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| canonical.file_name().and_then(|name| name.to_str()))
        .unwrap_or("repo");

    let id: String = sqlx::query_scalar(
        "INSERT INTO build_repos (id, name, path, default_branch, source_url, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, \
         default_branch = excluded.default_branch, \
         source_url = COALESCE(excluded.source_url, build_repos.source_url), \
         updated_at = excluded.updated_at RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(name)
    .bind(path.as_ref())
    .bind(default_branch)
    .bind(source_url)
    .bind(now_iso())
    .fetch_one(state.pool().as_ref())
    .await?;
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

pub async fn update_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateRepoRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("project name is required".into()));
    }
    let result = sqlx::query("UPDATE build_repos SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

/// Pins or unpins a project for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    set_pin(&state, "build_repos", &id, payload.pinned).await?;
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

/// Pins or unpins a session for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    set_pin(&state, "build_sessions", &id, payload.pinned).await?;
    Ok(Json(load_session_row(&state, &id).await?))
}

/// Keeps an existing pin's time, so re-pinning does not reorder the Pinned list.
async fn set_pin(state: &AppState, table: &'static str, id: &str, pinned: bool) -> Result<()> {
    let result = if pinned {
        let sql = format!("UPDATE {table} SET pinned_at = COALESCE(pinned_at, ?1) WHERE id = ?2");
        sqlx::query(&sql)
            .bind(now_iso())
            .bind(id)
            .execute(state.pool().as_ref())
            .await?
    } else {
        let sql = format!("UPDATE {table} SET pinned_at = NULL WHERE id = ?1");
        sqlx::query(&sql)
            .bind(id)
            .execute(state.pool().as_ref())
            .await?
    };
    if result.rows_affected() == 0 {
        let kind = if table == "build_repos" {
            "repo"
        } else {
            "session"
        };
        return Err(AppError::NotFound(format!("unknown build {kind}: {id}")));
    }
    Ok(())
}

pub async fn delete_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM build_sessions WHERE repo_id = ?1")
            .bind(&id)
            .fetch_all(state.pool().as_ref())
            .await?;
    for mission in missions {
        rushdino_agent::mission_folders::retire_and_stop(
            state.pool().as_ref(),
            state.runtime.background_processes(),
            &mission,
        )
        .await?;
    }
    let res = sqlx::query("DELETE FROM build_repos WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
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
            crate::build_project_source::validate_folder(
                &repo.path,
                runtime_home,
                user_home.as_deref(),
            )?,
        )
    } else if let Some(path) = payload.repo_path.as_deref() {
        let folder = crate::build_project_source::validate_folder(
            path.trim(),
            runtime_home,
            user_home.as_deref(),
        )?;
        let repo_id: String = sqlx::query_scalar("SELECT id FROM build_repos WHERE path = ?1")
            .bind(folder.to_string_lossy().as_ref())
            .fetch_optional(state.pool().as_ref())
            .await?
            .ok_or_else(|| {
                AppError::Validation("register the project folder before creating a session".into())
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
    if trust.is_some() && crate::build_worktrees::own_git_dir(Path::new(&repo_path)).is_some() {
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
    let now = now_iso();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, \
         conversation_id, mission_id, status, summary, created_at, updated_at, worktree_path) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '', ?10, ?10, ?11)",
    )
    .bind(&id)
    .bind(title)
    .bind(&repo_id)
    .bind(&repo_path)
    .bind(&base_branch)
    .bind(&branch_name)
    .bind(&conversation.id)
    .bind(&mission_id)
    .bind(initial_status.as_str())
    .bind(&now)
    .bind(&worktree_path)
    .execute(state.pool().as_ref())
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

/// The session branch's changes, pull request, checks and reviews, read from git and `gh`.
pub async fn get_session_git(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<crate::build_git_status::GitStatus>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    sync_session_branch(&state, &session).await?;
    let status = crate::build_git_status::read(
        session_folder(&session),
        &session.base_branch,
        session.branch_name.as_deref(),
    )
    .await;
    Ok(Json(status))
}

/// Brings a worktree session's branch into the project so git reads there see its commits; best
/// effort, since the inspector shows whatever the project then holds.
async fn sync_session_branch(state: &AppState, session: &BuildSession) -> Result<()> {
    let Some((project, worktree, Some(branch))) = session_worktree(state, &session.id).await?
    else {
        return Ok(());
    };
    let _ = tokio::task::spawn_blocking(move || {
        crate::build_worktrees::sync_branch(&project, &worktree, &branch)
    })
    .await;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct ProjectPathQuery {
    path: String,
}

/// The folder the inspector and side panel read for a session: today the project folder. When
/// sessions get their own work folder, this is the one place that picks it.
fn session_folder(session: &BuildSession) -> &Path {
    Path::new(&session.repo_path)
}

/// The project's files for the side panel's Files and Docs views.
pub async fn get_session_tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<crate::build_project_files::FileTree>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    Ok(Json(
        crate::build_project_files::list_files(session_folder(&session)).await?,
    ))
}

/// One file of the project, for the side panel's file viewer.
pub async fn get_session_file(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<crate::build_project_files::FileContent>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    Ok(Json(
        crate::build_project_files::read_file(session_folder(&session), &query.path).await?,
    ))
}

/// One raster image from the session folder, for the side panel's image viewer.
pub async fn get_session_raw(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<impl IntoResponse> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let image =
        crate::build_project_files::read_image(session_folder(&session), &query.path).await?;
    Ok((
        [
            (header::CONTENT_TYPE, image.content_type),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        image.bytes,
    ))
}

/// Background processes started by the session's turns.
pub async fn get_session_processes(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let items = state
        .runtime
        .background_processes()
        .list_mission(&session.mission_id);
    Ok(Json(json!({ "items": items })))
}

/// One file's diff on the session branch, for the side panel's diff view.
pub async fn get_session_diff(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<crate::build_project_files::FileDiff>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let branch = session
        .branch_name
        .as_deref()
        .ok_or_else(|| AppError::Validation("this session has no branch to compare".into()))?;
    sync_session_branch(&state, &session).await?;
    Ok(Json(
        crate::build_project_files::file_diff(
            session_folder(&session),
            &session.base_branch,
            branch,
            &query.path,
        )
        .await?,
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
        "run": run,
    })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionQuery {
    #[serde(default)]
    pub force: bool,
}

async fn session_worktree(
    state: &AppState,
    session_id: &str,
) -> Result<
    Option<(
        std::path::PathBuf,
        crate::build_worktrees::SessionWorktree,
        Option<String>,
    )>,
> {
    session_worktree_in(state.pool().as_ref(), session_id).await
}

pub async fn delete_session(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<DeleteSessionQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let mission: Option<String> =
        sqlx::query_scalar("SELECT mission_id FROM build_sessions WHERE id = ?1")
            .bind(&id)
            .fetch_optional(state.pool().as_ref())
            .await?;
    let Some(mission) = mission else {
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
            crate::build_worktrees::has_uncommitted_changes(&project, &worktree, &branch)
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
                let _ = crate::build_worktrees::sync_branch(&project, &worktree, branch);
            }
            crate::build_worktrees::remove(&worktree)
        })
        .await
        .map_err(|error| AppError::Agent(format!("worktree removal failed: {error}")))??;
    }
    sqlx::query("DELETE FROM build_sessions WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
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

/// The operator confirms they checked the project's `.git` after a session that worked in the
/// folder itself was removed, so worktree sessions may start there again.
pub async fn review_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let repo = load_repo_by_id(state.pool().as_ref(), &id).await?;
    let folder = Path::new(&repo.path);
    if folder.canonicalize().ok().as_deref() != Some(folder) {
        return Err(AppError::Validation(format!(
            "project folder `{}` is missing or now leads elsewhere",
            repo.path
        )));
    }
    rushdino_agent::mission_folders::mark_reviewed(state.pool().as_ref(), folder).await?;
    Ok(Json(json!({ "reviewed": true, "id": id })))
}

/// Bytes all of a project's session worktrees take on disk, measured now.
pub async fn repo_disk(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    Ok(Json(measure_repo_disk(state.pool().as_ref(), &id).await?))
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
            model_tier: None,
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
