//! My Space catalog and file chats. File contents stay on the desktop.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::spaces::{FileDetail, FileMessageRequest, Presence, Space, SpaceStore};
use crate::state::AppState;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PathRequest {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct PathQuery {
    pub path: String,
}

async fn store(state: &AppState, path: Option<&str>) -> Result<SpaceStore> {
    use crate::spaces::access;
    let path = path.map(crate::spaces::clean_path).transpose()?;
    // A direct link to plain text or media uses the built-in viewer.
    // Only browsing the whole catalog needs the Space plugin.
    let plugin = match path.as_deref() {
        None => "space",
        Some(path) => match access::file_plugin(path) {
            Some(id) => id,
            None => return Ok(state.space_store()),
        },
    };
    if let Some(engine) = state.engine_opt() {
        access::check(plugin, None, |id| engine.tool_registry().plugin_enabled(id))?;
    } else {
        access::require(&state.pool(), plugin, None).await?;
    }
    Ok(state.space_store())
}

pub async fn list_spaces(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(
        json!({ "items": store(&state, None).await?.list().await? }),
    ))
}

pub async fn personal_space(State(state): State<AppState>) -> Result<Json<Space>> {
    Ok(Json(state.space_store().personal().await?))
}

pub async fn get_space(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Space>> {
    Ok(Json(state.space_store().get(&id).await?))
}

pub async fn tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(store(&state, None).await?.tree(&id).await?))
}

pub async fn open_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PathRequest>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state, Some(&payload.path))
            .await?
            .open(&super::groups::groups(&state), &id, &payload.path)
            .await?,
    ))
}

pub async fn file_detail(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state, Some(&query.path))
            .await?
            .detail(&id, &query.path)
            .await?,
    ))
}

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<FileMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        store(&state, Some(&payload.path))
            .await?
            .send_message(&super::groups::groups(&state), &id, payload)
            .await?,
    ))
}

pub async fn presence(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<Presence>>> {
    Ok(Json(store(&state, None).await?.presence(&id).await?))
}

/// Each bot's cursor in an opened file: where its latest tool calls there work, and what they do.
pub async fn cursors(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::spaces::cursors::FileCursor>>> {
    let engine = state.engine_opt();
    Ok(Json(
        store(&state, Some(&query.path))
            .await?
            .cursors(
                engine
                    .as_ref()
                    .map(|e| e.tool_registry().activity().as_ref()),
                &id,
                &query.path,
            )
            .await?,
    ))
}

/// Link or refresh a desktop-owned subtree. The request contains metadata only.
pub async fn local(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<crate::spaces::hybrid::LocalRequest>,
) -> Result<Json<Value>> {
    // Linking and synchronizing a device are shared by all file products.
    let buffered = crate::spaces::hybrid::apply(&state.pool(), &id, payload).await?;
    Ok(Json(json!({"ok": true, "buffered": buffered})))
}
