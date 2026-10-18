//! Operator API for Studios (ADR 0035). Studio documents are served with the
//! revision's own policy in `x-rushdino-studio-csp`; both web hosts apply it.
use std::{collections::BTreeMap, sync::LazyLock};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_agent::{
    runtime::RunSnapshot,
    studios::{
        actions::{ActionCall, LEGACY_HOST},
        project_files::{ProjectFile, ProjectFileListing, ProjectFileWritten},
        Bridge, Decision, Publish, RevisionView, StorageEntry, StudioDetail, StudioSession,
        StudioStore, StudioSummary,
    },
};
use rushdino_common::AppError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

// Studio bridge (ADR 0035). The page hosting a Studio frame relays the app's
// bridge calls here, naming the revision the frame runs; the permission is
// checked against that revision, never trusted from the page.

const MAX_MESSAGE_CHARS: usize = 8_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevisionQuery {
    revision: i64,
}

#[derive(Serialize)]
pub struct StorageList {
    entries: Vec<StorageEntry>,
}

#[derive(Serialize)]
pub struct StorageValue {
    value: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StorageWrite {
    revision: i64,
    value: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenSession {
    #[serde(default)]
    project_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateWrite {
    revision: i64,
    summary: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionMessage {
    message: String,
    /// Set when the app sent it through `agent.send`; needs the `agent`
    /// permission on `revision`.
    #[serde(default)]
    from_app: bool,
    #[serde(default)]
    revision: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectFileWrite {
    revision: i64,
    #[serde(default)]
    base_digest: Option<String>,
}

#[derive(Serialize)]
pub struct PendingActions {
    calls: Vec<ActionCall>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionResult {
    ok: bool,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<String>,
}

async fn session_of(store: &StudioStore, id: &str, conversation: &str) -> ApiResult<StudioSession> {
    store
        .session_by_conversation(conversation)
        .await?
        .filter(|session| session.studio_id == id)
        .ok_or_else(|| AppError::NotFound(format!("studio {id} session {conversation}")).into())
}

pub async fn storage_list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Query(query): Query<RevisionQuery>,
) -> ApiResult<Json<StorageList>> {
    state.orchestration.owner(principal)?;
    Ok(Json(StorageList {
        entries: store(&state).storage_list(&id, query.revision).await?,
    }))
}

pub async fn storage_get(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, key)): Path<(String, String)>,
    Query(query): Query<RevisionQuery>,
) -> ApiResult<Json<StorageValue>> {
    state.orchestration.owner(principal)?;
    Ok(Json(StorageValue {
        value: store(&state).storage_get(&id, query.revision, &key).await?,
    }))
}

pub async fn storage_set(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, key)): Path<(String, String)>,
    Json(request): Json<StorageWrite>,
) -> ApiResult<StatusCode> {
    state.orchestration.owner(principal)?;
    store(&state)
        .storage_set(&id, request.revision, &key, request.value)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn open_session(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<OpenSession>,
) -> ApiResult<Json<StudioSession>> {
    state.orchestration.owner(principal)?;
    let project = request.project_id.filter(|p| !p.trim().is_empty());
    Ok(Json(
        store(&state).open_session(&id, project.as_deref()).await?,
    ))
}

pub async fn publish_state(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation)): Path<(String, String)>,
    Json(request): Json<StateWrite>,
) -> ApiResult<StatusCode> {
    state.orchestration.owner(principal)?;
    store(&state)
        .publish_state(&id, &conversation, request.revision, request.summary)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn send_message(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation)): Path<(String, String)>,
    Json(request): Json<SessionMessage>,
) -> ApiResult<Json<RunSnapshot>> {
    state.orchestration.owner(principal)?;
    let studios = store(&state);
    let session = session_of(&studios, &id, &conversation).await?;
    if request.from_app {
        let revision = request.revision.ok_or_else(|| {
            AppError::Validation("a message from the app names its revision".into())
        })?;
        studios
            .require_permission(&id, revision, Bridge::Agent)
            .await?;
    }
    let message = request.message.trim();
    if message.is_empty() || message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(AppError::Validation(format!(
            "a Studio message must be 1 to {MAX_MESSAGE_CHARS} characters"
        ))
        .into());
    }
    let engine = state.engine()?;
    let overrides = if session.project_id.is_some() {
        crate::ws::resolve_project_run_overrides(&state, None, None, None).await?
    } else {
        crate::ws::resolve_run_overrides(&state, None, None, None).await?
    };
    let (run, _result) = engine
        .submit_http_run_with_overrides(&conversation, &conversation, message, overrides)
        .await?;
    Ok(Json(run))
}

/// What an app may return to an agent from one action call.
const MAX_ACTION_RESULT_BYTES: usize = 64 * 1024;
const MAX_ACTION_ERROR_CHARS: usize = 2_000;

/// The page polling or closing a Studio session's actions: 1-64 letters,
/// digits or dashes. Pages loaded before host ids existed send none and share
/// [`LEGACY_HOST`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostQuery {
    #[serde(default = "legacy_host")]
    host: String,
}

fn legacy_host() -> String {
    LEGACY_HOST.to_owned()
}

impl HostQuery {
    fn checked(self) -> std::result::Result<Self, AppError> {
        let valid = !self.host.is_empty()
            && self.host.len() <= 64
            && self
                .host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if valid {
            Ok(self)
        } else {
            Err(AppError::Validation(
                "host must be 1-64 letters, digits or dashes".into(),
            ))
        }
    }
}

pub async fn pending_actions(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation)): Path<(String, String)>,
    Query(host): Query<HostQuery>,
) -> ApiResult<Json<PendingActions>> {
    state.orchestration.owner(principal)?;
    let host = host.checked()?;
    session_of(&store(&state), &id, &conversation).await?;
    Ok(Json(PendingActions {
        calls: state
            .engine()?
            .studio_actions
            .poll(&conversation, &host.host),
    }))
}

pub async fn close_actions(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation)): Path<(String, String)>,
    Query(host): Query<HostQuery>,
) -> ApiResult<StatusCode> {
    state.orchestration.owner(principal)?;
    let host = host.checked()?;
    session_of(&store(&state), &id, &conversation).await?;
    state
        .engine()?
        .studio_actions
        .close(&conversation, &host.host);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn resolve_action(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation, call)): Path<(String, String, String)>,
    Json(request): Json<ActionResult>,
) -> ApiResult<StatusCode> {
    state.orchestration.owner(principal)?;
    session_of(&store(&state), &id, &conversation).await?;
    let outcome = if request.ok {
        Ok(request.result.unwrap_or(Value::Null))
    } else {
        Err(request
            .error
            .filter(|e| !e.trim().is_empty())
            .map(|e| e.chars().take(MAX_ACTION_ERROR_CHARS).collect())
            .unwrap_or_else(|| "the app reported an error".to_owned()))
    };
    if outcome
        .as_ref()
        .is_ok_and(|value| value.to_string().len() > MAX_ACTION_RESULT_BYTES)
    {
        return Err(AppError::Validation("an action result is larger than 64 KiB".into()).into());
    }
    state
        .engine()?
        .studio_actions
        .resolve(&conversation, &call, outcome)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn project_files_list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation)): Path<(String, String)>,
    Query(query): Query<RevisionQuery>,
) -> ApiResult<Json<ProjectFileListing>> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        store(&state)
            .project_files_list(&id, &conversation, query.revision)
            .await?,
    ))
}

pub async fn project_file_read(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation, path)): Path<(String, String, String)>,
    Query(query): Query<RevisionQuery>,
) -> ApiResult<Json<ProjectFile>> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        store(&state)
            .project_file_read(&id, &conversation, query.revision, &path)
            .await?,
    ))
}

pub async fn project_file_write(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((id, conversation, path)): Path<(String, String, String)>,
    Query(query): Query<ProjectFileWrite>,
    content: String,
) -> ApiResult<Json<ProjectFileWritten>> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        store(&state)
            .project_file_write(
                &id,
                &conversation,
                query.revision,
                &path,
                &content,
                query.base_digest.as_deref(),
            )
            .await?,
    ))
}
