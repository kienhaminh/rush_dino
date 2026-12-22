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
    #[serde(default)]
    pub compress: bool,
    pub merge_hints: Option<state_transfer::MergeHints>,
    /// The one-time key (base64 of 32 bytes) the bundle is encrypted with.
    pub key: String,
    /// Carry API keys, bot tokens and connector sign-ins.
    #[serde(default = "yes")]
    pub secrets: bool,
    /// Carry traces and logs.
    #[serde(default = "yes")]
    pub traces: bool,
    /// Hand this server's work over: it stops Telegram, routines, event triggers and scheduled
    /// Dreaming now, and the bundle carries them on with the OpenAI and Anthropic sign-ins.
    /// Finish with `POST /api/state/hand-over` (`complete` once the target took it, `resume`
    /// if it did not).
    #[serde(default)]
    pub hand_over: bool,
    /// Accepted and ignored for wire compatibility with older desktops and clients.
    #[serde(default)]
    pub linked_spaces: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum HandOverAction {
    /// The target took the state: give up the sign-ins it now holds.
    Complete,
    /// Turn the paused work back on here.
    Resume,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HandOverRequest {
    pub action: HandOverAction,
    /// The server that took the state, for `complete`.
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ImportRequest {
    /// A finished state-import upload holding the bundle.
    pub upload_id: String,
    /// The one-time key the bundle was encrypted with.
    pub key: String,
    /// `replace` (the default) puts the bundle's state in place of this server's; `merge` adds
    /// what this server lacks and changes nothing it has.
    #[serde(default)]
    pub mode: state_transfer::ImportMode,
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
        "handOver": state_transfer::current_hand_over(&home),
        "lastResult": state_transfer::last_result(&home),
    })))
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InventoryRequest {
    pub salt: String,
}

pub async fn inventory(
    State(state): State<AppState>,
    Json(request): Json<InventoryRequest>,
) -> Result<Json<Vec<String>>> {
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    Ok(Json(state_transfer::inventory(home, request.salt).await?))
}

pub async fn start_export(
    State(state): State<AppState>,
    Json(request): Json<ExportRequest>,
) -> Result<Json<state_transfer::Job>> {
    let key = key(&request.key)?;
    let _ = request.linked_spaces;
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    let hand_over = if request.hand_over {
        Some(state_transfer::pause_hand_over(&state, &home).await?)
    } else {
        None
    };
    let started = state.transfers.start_export(
        home.clone(),
        state.pool(),
        key,
        ExportOptions {
            compress: request.compress,
            merge_hints: request.merge_hints,
            secrets: request.secrets,
            traces: request.traces,
            hand_over,
        },
        state_transfer::server_name(),
    );
    let (job, done_rx) = match started {
        Ok(pair) => pair,
        Err(error) => {
            if request.hand_over {
                // Another transfer is running: nothing was exported, so nothing stays paused.
                let _ = state_transfer::resume_hand_over(&state, &home).await;
            }
            return Err(error);
        }
    };
    if request.hand_over {
        let state = state.clone();
        let home = home.clone();
        tokio::spawn(async move {
            if !matches!(done_rx.await, Ok(true))
                && state_transfer::current_hand_over(&home)
                    .is_some_and(|h| h.state == state_transfer::HandOverState::Paused)
            {
                if let Err(err) = state_transfer::resume_hand_over(&state, &home).await {
                    tracing::warn!(%err, "failed to resume hand-over after export error");
                }
            }
        });
    }
    Ok(Json(job))
}

/// Finishes a hand-over: `complete` once the target took the state, `resume` to run the work
/// here again (after a failed move, or to take it back later).
pub async fn hand_over(
    State(state): State<AppState>,
    Json(request): Json<HandOverRequest>,
) -> Result<Json<Value>> {
    let home = state_transfer::transfer_home(state.config_path(), &state.config().data_dir)?;
    let hand_over = match request.action {
        HandOverAction::Complete => {
            let target = request
                .target
                .map(|target| target.trim().to_owned())
                .filter(|target| !target.is_empty() && target.len() <= 200)
                .ok_or_else(|| {
                    AppError::Validation("name the server that took the state".into())
                })?;
            Some(state_transfer::complete_hand_over(&state, &home, target).await?)
        }
        HandOverAction::Resume => {
            state_transfer::resume_hand_over(&state, &home).await?;
            None
        }
    };
    Ok(Json(json!({ "handOver": hand_over })))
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
    let mut response = axum::response::Response::new(Body::from_stream(
        tokio_util::io::ReaderStream::with_capacity(file, 128 * 1024),
    ));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    // This stream is already encrypted. Keep the HTTP compression layer and
    // intermediaries from spending CPU trying to compress ciphertext.
    headers.insert(
        header::CONTENT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store, no-transform"),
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
    let database = state.config().db_path.clone();
    Ok(Json(state.transfers.start_import(
        (home, database),
        request.mode,
        bundle,
        finished.dir,
        key,
        finished.drain,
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
