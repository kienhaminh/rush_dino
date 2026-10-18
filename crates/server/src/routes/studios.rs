//! Operator API for Studios (ADR 0035). Studio documents are served with the
//! revision's own policy in `x-rushdino-studio-csp`; both web hosts apply it.
use std::{collections::BTreeMap, sync::LazyLock};

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_agent::studios::{
    Decision, Publish, RevisionView, StudioDetail, StudioStore, StudioSummary,
};
use serde::{Deserialize, Serialize};

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

pub const STUDIO_CSP_HEADER: &str = "x-rushdino-studio-csp";
/// Set by both web hosts from the frame path; the file route then requires it
/// to be the revision's [`frame_key`].
pub const STUDIO_FRAME_KEY_HEADER: &str = "x-rushdino-studio-frame-key";

static FRAME_SECRET: LazyLock<String> =
    LazyLock::new(|| format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()));

/// Capability for `/studio-frame/<id>/<n>/<key>/…`. Only the operator's shell
/// learns it, so another site cannot load a Studio's files. It changes when
/// the server restarts.
pub fn frame_key(id: &str, revision: i64) -> String {
    let mac = rushdino_security::auth_hmac::compute_hmac(
        FRAME_SECRET.as_bytes(),
        &format!("studio-frame:{id}:{revision}"),
    );
    mac[..32].to_owned()
}

type ApiResult<T> = std::result::Result<T, PilotApiError>;

fn store(state: &AppState) -> StudioStore {
    StudioStore::new((*state.pool()).clone(), state.config().data_dir.clone())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioDetailView {
    #[serde(flatten)]
    detail: StudioDetail,
    /// Frame key of the active revision.
    frame_key: Option<String>,
}

#[derive(Serialize)]
pub struct StudioList {
    studios: Vec<StudioSummary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublishRequest {
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    delete: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionRequest {
    decision: String,
}

pub async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> ApiResult<Json<StudioList>> {
    state.orchestration.owner(principal)?;
    Ok(Json(StudioList {
        studios: store(&state).list().await?,
    }))
}

pub async fn detail(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> ApiResult<Json<StudioDetailView>> {
    state.orchestration.owner(principal)?;
    let detail = store(&state).detail(&id).await?;
    let frame_key = detail
        .active_revision
        .map(|revision| frame_key(&detail.id, revision));
    Ok(Json(StudioDetailView { detail, frame_key }))
}

pub async fn delete(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.orchestration.owner(principal)?;
    store(&state).delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn publish(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<PublishRequest>,
) -> ApiResult<Json<RevisionView>> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        store(&state)
            .publish(Publish {
                studio: &id,
                files: request.files,
                delete: request.delete,
                author: "operator",
            })
            .await?,
    ))
}

pub async fn decide(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, revision)): Path<(String, i64)>,
    Json(request): Json<DecisionRequest>,
) -> ApiResult<Json<RevisionView>> {
    let owner = state.orchestration.owner(principal)?;
    let decision = Decision::parse(&request.decision)?;
    Ok(Json(
        store(&state)
            .decide(&id, revision, decision, &owner)
            .await?,
    ))
}

pub async fn activate(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, revision)): Path<(String, i64)>,
) -> ApiResult<Json<RevisionView>> {
    state.orchestration.owner(principal)?;
    Ok(Json(store(&state).activate(&id, revision).await?))
}

pub async fn file(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, revision, path)): Path<(String, i64, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    state.orchestration.owner(principal)?;
    if let Some(key) = headers.get(STUDIO_FRAME_KEY_HEADER) {
        if key.as_bytes() != frame_key(&id, revision).as_bytes() {
            return Err(PilotApiError::new(
                StatusCode::NOT_FOUND,
                "studio_frame_not_found",
                "This Studio frame address is not current. Reload the Studio page.",
            ));
        }
    }
    let file = store(&state).file(&id, revision, &path).await?;
    let mut response = file.bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(&path)),
    );
    headers.insert(
        STUDIO_CSP_HEADER,
        HeaderValue::from_str(&file.content_security_policy).map_err(|_| {
            PilotApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "studio_policy_invalid",
                "The Studio policy could not be encoded.",
            )
        })?,
    );
    Ok(response)
}

fn content_type(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match extension.as_deref() {
        Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
