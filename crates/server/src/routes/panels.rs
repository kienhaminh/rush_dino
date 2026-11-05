//! Authenticated controls for immutable, message-owned presentation snapshots.
use axum::{
    extract::{Path, State},
    Extension, Json,
};
use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{
    models::{Role, LOCAL_CONVERSATION_OWNER_ID},
    panel::{PanelDocument, PanelEntityType},
    rich_content::RichContentBlock,
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Deserialize)]
pub struct PanelPath {
    conversation_id: String,
    message_id: String,
    panel_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PanelValues {
    filter: String,
    sort: PanelSort,
    reviewed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum PanelSort {
    Name,
    Status,
}

impl Default for PanelValues {
    fn default() -> Self {
        Self {
            filter: "all".into(),
            sort: PanelSort::Name,
            reviewed: false,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedState {
    source_hash: String,
    version: i64,
    values: PanelValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveState {
    source_hash: String,
    expected_version: i64,
    values: PanelValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PanelActionRequest {
    source_hash: String,
    action_id: String,
}

async fn document(state: &AppState, path: &PanelPath) -> Result<PanelDocument> {
    let conversations = ConversationManager::new(state.pool());
    let conversation = conversations
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &path.conversation_id)
        .await?;
    if !matches!(conversation.source.as_str(), "desktop" | "mobile") {
        return Err(AppError::NotFound("panel not found".into()));
    }
    let message = conversations
        .get_owned_message(
            LOCAL_CONVERSATION_OWNER_ID,
            &path.conversation_id,
            &path.message_id,
        )
        .await?;
    if message.role != Role::Assistant {
        return Err(AppError::NotFound("panel not found".into()));
    }
    let panel = message
        .rich_content
        .into_iter()
        .flat_map(|rich| rich.blocks)
        .find_map(|block| match block {
            RichContentBlock::Openui { panel } if panel.panel_id == path.panel_id => Some(panel),
            _ => None,
        })
        .ok_or_else(|| AppError::NotFound("panel not found".into()))?;
    if panel.version != 1 || panel.library_id != "rushdino" || panel.library_version != "1" {
        return Err(AppError::Validation(
            "This panel version is not supported.".into(),
        ));
    }
    if panel.scope_project_id != conversation.project_id {
        return Err(AppError::Conflict(
            "The conversation scope changed. Open a new report.".into(),
        ));
    }
    Ok(panel)
}

pub async fn get_state(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(path): Path<PanelPath>,
) -> std::result::Result<Json<SavedState>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(read_state(&state, &owner, &path).await?))
}

async fn read_state(state: &AppState, owner: &str, path: &PanelPath) -> Result<SavedState> {
    let panel = document(state, path).await?;
    let row = sqlx::query("SELECT source_hash, version, values_json FROM panel_states WHERE message_id=? AND panel_id=? AND owner_id=?")
        .bind(&path.message_id).bind(&path.panel_id).bind(owner)
        .fetch_optional(state.pool().as_ref()).await?;
    if let Some(row) = row {
        let hash: String = row.try_get("source_hash")?;
        require_hash(&panel, &hash)?;
        let raw: String = row.try_get("values_json")?;
        let values = serde_json::from_str(&raw)
            .map_err(|_| AppError::Validation("Saved panel controls could not be read.".into()))?;
        Ok(SavedState {
            source_hash: hash,
            version: row.try_get("version")?,
            values,
        })
    } else {
        Ok(SavedState {
            source_hash: panel.source_hash,
            version: 0,
            values: PanelValues::default(),
        })
    }
}

pub async fn save_state(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(path): Path<PanelPath>,
    Json(request): Json<SaveState>,
) -> std::result::Result<Json<SavedState>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(write_state(&state, &owner, &path, request).await?))
}

async fn write_state(
    state: &AppState,
    owner: &str,
    path: &PanelPath,
    request: SaveState,
) -> Result<SavedState> {
    let panel = document(state, path).await?;
    require_hash(&panel, &request.source_hash)?;
    if !(0..i64::MAX).contains(&request.expected_version)
        || (request.values.filter != "all"
            && !panel
                .data_bindings
                .values()
                .flat_map(|binding| &binding.rows)
                .any(|row| row.status == request.values.filter))
    {
        return Err(AppError::Validation("Invalid panel controls.".into()));
    }
    let values = serde_json::to_string(&request.values)
        .map_err(|_| AppError::Validation("Invalid panel controls.".into()))?;
    let pool = state.pool();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=? AND c.id=? AND c.owner_id=? AND c.project_id IS ?)")
        .bind(&path.message_id).bind(&path.conversation_id).bind(LOCAL_CONVERSATION_OWNER_ID)
        .bind(&panel.scope_project_id).fetch_one(&mut *tx).await?;
    if !exists {
        return Err(AppError::NotFound("panel not found".into()));
    }
    let changed = if request.expected_version == 0 {
        sqlx::query("INSERT INTO panel_states(message_id,panel_id,owner_id,source_hash,version,values_json,updated_at) VALUES(?,?,?,?,1,?,?) ON CONFLICT DO NOTHING")
            .bind(&path.message_id).bind(&path.panel_id).bind(owner).bind(&panel.source_hash)
            .bind(&values).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await?
    } else {
        sqlx::query("UPDATE panel_states SET version=version+1,values_json=?,updated_at=? WHERE message_id=? AND panel_id=? AND owner_id=? AND source_hash=? AND version=?")
            .bind(&values).bind(chrono::Utc::now().to_rfc3339()).bind(&path.message_id)
            .bind(&path.panel_id).bind(owner).bind(&panel.source_hash).bind(request.expected_version)
            .execute(&mut *tx).await?
    };
    if changed.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "Panel controls changed in another view. Reload them before saving.".into(),
        ));
    }
    tx.commit().await?;
    Ok(SavedState {
        source_hash: panel.source_hash,
        version: request.expected_version + 1,
        values: request.values,
    })
}

fn require_hash(panel: &PanelDocument, source_hash: &str) -> Result<()> {
    if panel.source_hash != source_hash {
        return Err(AppError::Conflict(
            "The panel changed. Reopen its interactive view.".into(),
        ));
    }
    Ok(())
}

pub async fn action(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(path): Path<PanelPath>,
    Json(request): Json<PanelActionRequest>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(admit_action(&state, &owner, &path, request).await?))
}

async fn admit_action(
    state: &AppState,
    owner: &str,
    path: &PanelPath,
    request: PanelActionRequest,
) -> Result<Value> {
    let panel = document(state, path).await?;
    require_hash(&panel, &request.source_hash)?;
    let action = panel
        .actions
        .iter()
        .find(|action| action.id == request.action_id)
        .ok_or_else(|| AppError::NotFound("This panel action is unavailable.".into()))?;
    let pool = state.pool();
    let scope = panel.scope_project_id.as_deref();
    let exists: bool = match action.entity_type {
        PanelEntityType::Project => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=? AND (? IS NULL OR id=?))")
            .bind(&action.entity_id).bind(scope).bind(scope).fetch_one(pool.as_ref()).await?,
        PanelEntityType::Task => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks t JOIN projects p ON p.id=t.project_id WHERE t.task_id=? AND t.owner_id=? AND t.deleted_at IS NULL AND COALESCE(t.reason,'')!='deleted' AND (? IS NULL OR t.project_id=?))")
            .bind(&action.entity_id).bind(owner).bind(scope).bind(scope).fetch_one(pool.as_ref()).await?,
        PanelEntityType::Workflow => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works w WHERE w.work_id=? AND w.owner_id=? AND w.reason!='deleted' AND (? IS NULL OR EXISTS(SELECT 1 FROM project_workflows pw JOIN projects p ON p.id=pw.project_id WHERE pw.work_id=w.work_id AND pw.project_id=?)))")
            .bind(&action.entity_id).bind(owner).bind(scope).bind(scope).fetch_one(pool.as_ref()).await?,
    };
    if !exists {
        return Err(AppError::NotFound(
            "The linked item is no longer available in this scope.".into(),
        ));
    }
    Ok(json!({"kind":"openEntity","entityType":action.entity_type,"entityId":action.entity_id}))
}
