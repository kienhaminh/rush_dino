use std::path::Path;

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{persist_teammate_async, PersistTeammateInput};
use rushdino_common::{AppError, Result};

use crate::agent_workspace_service::offline_agent_manager;
use crate::spaces::build::{
    delete_repo_row, detect_default_branch, load_repo_by_id, load_repos_with_meta,
    measure_repo_disk, project_source, register_repo_row, set_pin_row, update_repo_row, BuildRepo,
};
use crate::state::AppState;

use super::{require_build_enabled, PinRequest};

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

/// GET /api/spaces/build/folders — browse directories on the operator's machine.
pub async fn browse_folders(
    State(state): State<AppState>,
    Query(query): Query<BrowseFoldersQuery>,
) -> Result<Json<project_source::FolderBrowseResult>> {
    require_build_enabled(&state)?;
    let runtime_home = state.config().data_dir.clone();
    let user_home = dirs::home_dir();
    let path = query.path;
    let show_hidden = query.show_hidden.unwrap_or(false);
    let result = tokio::task::spawn_blocking(move || {
        project_source::browse_folders(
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
            project_source::validate_folder(path, runtime_home, user_home.as_deref())?,
            None,
        ),
        (None, Some(url)) => {
            let repo = project_source::parse_github_url(url)?;
            let dest = project_source::clone_target(
                &repo,
                payload.clone_into.as_deref(),
                runtime_home,
                user_home.as_deref(),
            )?;
            project_source::clone_into(&repo, &dest).await?;
            let folder = project_source::validate_folder(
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

    Ok(Json(
        register_repo_row(
            state.pool().as_ref(),
            name,
            path.as_ref(),
            &default_branch,
            source_url.as_deref(),
        )
        .await?,
    ))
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
    Ok(Json(
        update_repo_row(state.pool().as_ref(), &id, name).await?,
    ))
}

/// Pins or unpins a project for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    set_pin_row(state.pool().as_ref(), "build_repos", &id, payload.pinned).await?;
    Ok(Json(load_repo_by_id(state.pool().as_ref(), &id).await?))
}

pub async fn delete_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    delete_repo_row(
        state.pool().as_ref(),
        state.runtime.background_processes(),
        &id,
    )
    .await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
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
            space_id: Some("build".into()),
            space_lead: None,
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
            space_id: Some("build".into()),
            space_lead: None,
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
            space_id: Some("build".into()),
            space_lead: None,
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
