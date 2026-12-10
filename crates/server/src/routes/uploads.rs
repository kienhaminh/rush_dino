//! Files sent from a desktop on another machine: start an upload, send its pieces, finish it into
//! a chat's uploads folder or a Space. Domain logic lives in `crate::uploads`.
use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use rushdino_common::Result;
use serde_json::{json, Value};

use crate::{
    routes::common::DeleteAck,
    state::AppState,
    uploads::{self, StartUploadRequest, StartedUpload, Target},
};

pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartUploadRequest>,
) -> Result<Json<StartedUpload>> {
    if let Some(space_id) = &request.space_id {
        // Refuses an unknown Space before any piece is sent.
        state.space_store().get(space_id).await?;
    }
    let home = state.config().data_dir.clone();
    Ok(Json(state.uploads.start(&home, request).await?))
}

pub async fn write_piece(
    State(state): State<AppState>,
    Path((id, index, offset)): Path<(String, usize, u64)>,
    body: Bytes,
) -> Result<Json<Value>> {
    let written = state
        .uploads
        .write(&id, index, offset, body.to_vec())
        .await?;
    Ok(Json(json!({ "written": written })))
}

pub async fn finish(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    if state.uploads.is_state_import(&id).await? {
        return Err(rushdino_common::AppError::Validation(
            "a state bundle upload is finished by POST /api/state/imports".into(),
        ));
    }
    let finished = state.uploads.finish(&id).await?;
    let placed = match finished.target {
        Target::Chat => {
            let home = state.config().data_dir.clone();
            uploads::place_in_chat_uploads(&home, finished.staged)
                .await
                .map(|paths| json!({ "paths": paths }))
        }
        Target::StateImport => Err(rushdino_common::AppError::Validation(
            "a state bundle upload is finished by POST /api/state/imports".into(),
        )),
        Target::Space { id, parent } => state
            .space_store()
            .import_staged(&id, &parent, finished.staged)
            .await
            .map(|items| {
                let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
                json!({ "paths": paths, "items": items })
            }),
    };
    let _ = tokio::fs::remove_dir_all(&finished.dir).await;
    Ok(Json(placed?))
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteAck>> {
    state.uploads.cancel(&id).await?;
    Ok(Json(DeleteAck::new(id)))
}
