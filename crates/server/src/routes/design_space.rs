//! Routes for the Design Space (`builtin:design`): design files and Main's chat on each file
//! fenced to its folder (docs/features/space-design.md).
//! Shared domain logic lives in `crate::design_space_domain`.

use std::path::{Path, PathBuf};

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

use crate::design_space_domain::{
    get_file_detail, get_frame_detail, list_files_rows, load_file, now_iso, DesignFile,
};
use crate::state::AppState;

const DESIGN_SPACE_ID: &str = "design";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterFileRequest {
    pub path: String,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFileRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct FrameQuery {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringInput {
    pub run_id: String,
    /// The idempotency key for the steer; a fresh one when the caller sends none.
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageRequest {
    pub message: String,
    pub page: Option<String>,
    pub frame: Option<String>,
    pub steering: Option<SteeringInput>,
}

fn require_design_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(DESIGN_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `design` is off".into(),
        });
    }
    Ok(())
}

/// The design file's folder, re-checked against the folder rules every time it is used.
fn checked_folder(state: &AppState, file: &DesignFile) -> Result<PathBuf> {
    crate::build_project_source::validate_folder(
        &file.path,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )
}

pub async fn list_files(State(state): State<AppState>) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let items = list_files_rows(state.pool().as_ref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn register_file(
    State(state): State<AppState>,
    Json(payload): Json<RegisterFileRequest>,
) -> Result<Json<DesignFile>> {
    require_design_enabled(&state)?;
    let folder = crate::build_project_source::validate_folder(
        payload.path.trim(),
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )?;
    let path = folder.to_string_lossy().into_owned();
    let given = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let name = given
        .or_else(|| folder.file_name().and_then(|name| name.to_str()))
        .unwrap_or("Design file")
        .to_owned();
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM design_files WHERE path = ?1")
            .bind(&path)
            .fetch_optional(state.pool().as_ref())
            .await?;
    if let Some(id) = existing {
        // Registering a folder again renames it only when a name is given.
        sqlx::query(
            "UPDATE design_files SET name = COALESCE(?1, name), updated_at = ?2 WHERE id = ?3",
        )
        .bind(given)
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
        return Ok(Json(load_file(state.pool().as_ref(), &id).await?));
    }
    let id = Uuid::new_v4().to_string();
    let conversation = ConversationManager::new(state.pool())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Design: {name}"),
        )
        .await?;
    sqlx::query(
        "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&path)
    .bind(&conversation.id)
    .bind(format!("design-{id}"))
    .bind(now_iso())
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_file(state.pool().as_ref(), &id).await?))
}

pub async fn update_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateFileRequest>,
) -> Result<Json<DesignFile>> {
    require_design_enabled(&state)?;
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("design file name is required".into()));
    }
    let result = sqlx::query("UPDATE design_files SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown design file: {id}")));
    }
    Ok(Json(load_file(state.pool().as_ref(), &id).await?))
}

pub async fn delete_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let file = load_file(state.pool().as_ref(), &id).await?;
    rushdino_agent::mission_folders::retire(state.pool().as_ref(), &file.mission_id).await?;
    sqlx::query("DELETE FROM design_files WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn get_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    Ok(Json(
        get_file_detail(state.pool().as_ref(), &state.config().data_dir, &id).await?,
    ))
}

pub async fn get_frame(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<FrameQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    Ok(Json(
        get_frame_detail(
            state.pool().as_ref(),
            &state.config().data_dir,
            &id,
            &query.path,
        )
        .await?,
    ))
}

fn design_prompt(
    file: &DesignFile,
    folder: &Path,
    page: Option<&str>,
    frame: Option<&str>,
    message: &str,
) -> String {
    // Every value stays on the header line and inside its own field.
    let clean = |value: &str| value.replace(['|', ']', '\n', '\r'], " ");
    let selection = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(clean)
            .unwrap_or_else(|| "(none)".to_owned())
    };
    format!(
        "[Design file: {name} | Folder: {folder} | Page: {page} | Frame: {frame} | Mission: {mission}]\n\n{message}",
        name = clean(&file.name),
        folder = clean(&folder.to_string_lossy()),
        page = selection(page),
        frame = selection(frame),
        mission = file.mission_id,
    )
}

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendMessageRequest>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let message = payload.message.trim();
    if message.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    let file = load_file(state.pool().as_ref(), &id).await?;
    if let Some(steering) = payload.steering {
        let request_id = steering
            .request_id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &request_id, message)
            .await?;
        return Ok(Json(json!({ "file": file, "run": snapshot })));
    }

    // Every turn on this mission works in, and writes only to, the design file's folder;
    // re-checked here so a folder removed or moved since registration never runs unfenced.
    let folder = checked_folder(&state, &file)?;
    rushdino_agent::mission_folders::pin(state.pool().as_ref(), &file.mission_id, &folder).await?;
    let prompt = design_prompt(
        &file,
        &folder,
        payload.page.as_deref(),
        payload.frame.as_deref(),
        message,
    );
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
            conversation_id: Some(file.conversation_id.clone()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names: vec!["design-workflow".to_owned()],
        },
        Some(file.mission_id.clone()),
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
    sqlx::query("UPDATE design_files SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    Ok(Json(json!({
        "file": load_file(state.pool().as_ref(), &id).await?,
        "run": serde_json::to_value(run).unwrap_or(json!({ "id": data.run.id })),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_names_selection_without_breaking_the_header() {
        let file = DesignFile {
            id: "f1".into(),
            name: "Landing | x]".into(),
            path: "/d".into(),
            conversation_id: "c".into(),
            mission_id: "design-f1".into(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let prompt = design_prompt(
            &file,
            Path::new("/d"),
            Some("Landing"),
            Some("Hero ]B\n"),
            "Make it darker",
        );
        let header = prompt.lines().next().unwrap();
        assert_eq!(
            header,
            "[Design file: Landing   x  | Folder: /d | Page: Landing | Frame: Hero  B | Mission: design-f1]"
        );
        assert!(prompt.ends_with("\n\nMake it darker"));
        let none = design_prompt(&file, Path::new("/d"), None, Some("  "), "hi");
        assert!(none.contains("Page: (none) | Frame: (none)"));
    }
}
