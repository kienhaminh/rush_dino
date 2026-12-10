//! Moving this server's state to another one: export a bundle, import one sent through an
//! upload, ask what the last import did. Domain logic lives in `crate::state_transfer`.
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    routes::common::DeleteAck,
    state::AppState,
    state_transfer::{self, BundleKey, ExportOptions},
    uploads::Target,
};

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ExportRequest {
    /// The one-time key (base64 of 32 bytes) the bundle is encrypted with.
    pub key: String,
    /// Carry API keys, bot tokens and connector sign-ins.
    #[serde(default = "yes")]
    pub secrets: bool,
    /// Carry traces and logs.
    #[serde(default = "yes")]
    pub traces: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ImportRequest {
    /// A finished state-import upload holding the bundle.
    pub upload_id: String,
    /// The one-time key the bundle was encrypted with.
    pub key: String,
}

fn key(text: &str) -> Result<BundleKey> {
    BundleKey::from_base64(text).map_err(|error| AppError::Validation(error.to_string()))
}

/// Whether an import waits for a restart, and what the last one did.
pub async fn status(State(state): State<AppState>) -> Result<Json<Value>> {
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    Ok(Json(json!({
        "format": state_transfer::FORMAT,
        "schemaVersion": rushdino_common::db::latest_schema_version(),
        "pending": state_transfer::is_pending(&home),
        "lastResult": state_transfer::last_result(&home),
    })))
}

pub async fn start_export(
    State(state): State<AppState>,
    Json(request): Json<ExportRequest>,
) -> Result<Json<state_transfer::Job>> {
    let key = key(&request.key)?;
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    Ok(Json(state.transfers.start_export(
        home,
        state.pool(),
        key,
        ExportOptions {
            secrets: request.secrets,
            traces: request.traces,
        },
        state_transfer::server_name(),
    )?))
}

pub async fn get_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<state_transfer::Job>> {
    Ok(Json(state.transfers.get(&id)?))
}

pub async fn download_export(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<axum::response::Response> {
    use axum::{
        body::Body,
        http::{header, HeaderValue},
    };
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    let path = state.transfers.export_file(&home, &id)?;
    let file = tokio::fs::File::open(&path).await?;
    let size = file.metadata().await?.len();
    let mut response =
        axum::response::Response::new(Body::from_stream(tokio_util::io::ReaderStream::new(file)));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    Ok(response)
}

pub async fn delete_export(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteAck>> {
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    state.transfers.remove_export(&home, &id)?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn start_import(
    State(state): State<AppState>,
    Json(request): Json<ImportRequest>,
) -> Result<Json<state_transfer::Job>> {
    let key = key(&request.key)?;
    if !state.uploads.is_state_import(&request.upload_id).await? {
        return Err(AppError::Validation(
            "this upload does not carry a state bundle".into(),
        ));
    }
    let finished = state.uploads.finish(&request.upload_id).await?;
    let (Target::StateImport, Some(bundle)) = (finished.target, finished.staged.first().cloned())
    else {
        let _ = tokio::fs::remove_dir_all(&finished.dir).await;
        return Err(AppError::Validation(
            "this upload does not carry a state bundle".into(),
        ));
    };
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    Ok(Json(state.transfers.start_import(
        home,
        bundle,
        finished.dir,
        key,
    )?))
}

/// Restarts the server so it applies an import or undo the CLI staged.
pub async fn apply(
    State(state): State<AppState>,
    Json(_): Json<crate::routes::common::EmptyBody>,
) -> Result<Json<Value>> {
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    if !state_transfer::is_pending(&home) {
        return Err(AppError::Conflict(
            "no import or undo waits to be applied".into(),
        ));
    }
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        crate::request_restart();
    });
    Ok(Json(json!({ "restarting": true })))
}
