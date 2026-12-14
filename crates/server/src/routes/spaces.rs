//! Routes for Spaces: a Space holds files in managed storage or a linked folder; each opened file has one
//! team chat with Main and the bots, fenced to the Space folder. Domain logic lives in
//! `crate::spaces`.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
use crate::spaces::kinds::NewFileKind;
use crate::spaces::{
    FileDetail, FileMessageRequest, Presence, Space, SpaceResult, SpaceStore, TreeEntry,
    OPERATOR_EDITOR,
};
use crate::state::AppState;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddSpaceRequest {
    /// An existing folder to link. Omit to create a named Space with its own storage. With
    /// `gitUrl`, the folder the clone goes into (the user's home when omitted).
    pub path: Option<String>,
    pub name: Option<String>,
    /// A git repository (`https://`, `ssh://` or `user@host:path`) to clone and link.
    pub git_url: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameSpaceRequest {
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PathRequest {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct PathQuery {
    pub path: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseQuery {
    pub path: Option<String>,
    #[serde(default)]
    pub show_hidden: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WriteFileRequest {
    pub path: String,
    pub content: String,
    /// The `modifiedAt` the editor last read; the write is refused when the file changed since.
    pub expected_modified_at: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateFolderRequest {
    #[serde(default)]
    pub parent_path: String,
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateFileRequest {
    #[serde(default)]
    pub parent_path: String,
    pub name: String,
    pub kind: NewFileKind,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    #[serde(default)]
    pub parent_path: String,
    /// Absolute paths of the operator's local files or folders to copy in.
    pub sources: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoveRequest {
    pub from: String,
    pub to: String,
}

fn store(state: &AppState) -> SpaceStore {
    state.space_store()
}

pub async fn list_spaces(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(json!({ "items": store(&state).list().await? })))
}

pub async fn personal_space(State(state): State<AppState>) -> Result<Json<Space>> {
    Ok(Json(store(&state).personal().await?))
}

pub async fn add_space(
    State(state): State<AppState>,
    Json(payload): Json<AddSpaceRequest>,
) -> Result<Json<Space>> {
    let store = store(&state);
    if let Some(url) = payload.git_url.as_deref() {
        let space = store
            .clone_repo(url, payload.path.as_deref(), payload.name.as_deref())
            .await?;
        return Ok(Json(space));
    }
    let space = match payload.path {
        Some(path) => store.add(&path, payload.name.as_deref()).await?,
        None => {
            store
                .create(payload.name.as_deref().unwrap_or_default())
                .await?
        }
    };
    Ok(Json(space))
}

pub async fn browse_folders(
    State(state): State<AppState>,
    Query(query): Query<BrowseQuery>,
) -> Result<Json<Value>> {
    let store = store(&state);
    let result =
        tokio::task::spawn_blocking(move || store.browse(query.path.as_deref(), query.show_hidden))
            .await
            .map_err(|err| rushdino_common::AppError::Agent(err.to_string()))??;
    Ok(Json(result))
}

pub async fn get_space(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Space>> {
    Ok(Json(store(&state).get(&id).await?))
}

pub async fn rename_space(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<RenameSpaceRequest>,
) -> Result<Json<Space>> {
    Ok(Json(store(&state).rename(&id, &payload.name).await?))
}

pub async fn remove_space(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    store(&state)
        .remove(state.runtime.background_processes().as_ref(), &id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(store(&state).tree(&id).await?))
}

pub async fn read_file(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let mut page = store(&state).read(&id, &query.path).await?;
    if let Some(revision) =
        crate::knowledge::retain_editor_revision(&state.pool(), &id, &page["file"]).await?
    {
        page["file"]["knowledgeRevision"] = serde_json::json!(revision);
    }
    Ok(Json(page))
}

/// One file of a Space as it is, for a desktop on another machine to open in its own viewer.
pub async fn download_file(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<axum::response::Response> {
    use axum::{
        body::Body,
        http::{header, HeaderValue},
    };
    let (file, size) = store(&state).open_raw(&id, &query.path).await?;
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    let mut response = axum::response::Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    Ok(response)
}

pub async fn write_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<WriteFileRequest>,
) -> Result<Json<TreeEntry>> {
    Ok(Json(
        store(&state)
            .write(
                &id,
                &payload.path,
                payload.content,
                payload.expected_modified_at,
                OPERATOR_EDITOR,
            )
            .await?,
    ))
}

pub async fn markdown_copy(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PathRequest>,
) -> Result<Json<TreeEntry>> {
    Ok(Json(
        store(&state)
            .markdown_copy(&id, &payload.path, OPERATOR_EDITOR)
            .await?,
    ))
}

pub async fn create_folder(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<CreateFolderRequest>,
) -> Result<Json<TreeEntry>> {
    Ok(Json(
        store(&state)
            .create_folder(&id, &payload.parent_path, &payload.name, OPERATOR_EDITOR)
            .await?,
    ))
}

pub async fn create_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<CreateFileRequest>,
) -> Result<Json<TreeEntry>> {
    Ok(Json(
        store(&state)
            .create_file(
                &id,
                &payload.parent_path,
                &payload.name,
                payload.kind,
                OPERATOR_EDITOR,
            )
            .await?,
    ))
}

pub async fn import_files(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<ImportRequest>,
) -> Result<Json<Value>> {
    let entries = store(&state)
        .import(&id, &payload.parent_path, payload.sources)
        .await?;
    Ok(Json(json!({ "items": entries })))
}

pub async fn move_entry(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<MoveRequest>,
) -> Result<Json<TreeEntry>> {
    Ok(Json(
        store(&state)
            .move_entry(&id, &payload.from, &payload.to)
            .await?,
    ))
}

pub async fn trash_entry(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(store(&state).trash(&id, &query.path).await?))
}

pub async fn canvas(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(store(&state).canvas(&id, &query.path).await?))
}

pub async fn open_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PathRequest>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state)
            .open(state.runtime.agent_runtime().as_ref(), &id, &payload.path)
            .await?,
    ))
}

pub async fn file_detail(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state)
            .detail(state.runtime.agent_runtime().as_ref(), &id, &query.path)
            .await?,
    ))
}

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<FileMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        store(&state)
            .send_message(&state.runtime, &state.operator.principal().id, &id, payload)
            .await?,
    ))
}

pub async fn results(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<SpaceResult>>> {
    Ok(Json(store(&state).results(&id).await?))
}

pub async fn presence(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<Presence>>> {
    Ok(Json(
        store(&state)
            .presence(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

/// Each bot's cursor in an opened file: where its latest tool calls there work, and what they do.
pub async fn cursors(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::spaces::cursors::FileCursor>>> {
    let engine = state.engine_opt();
    Ok(Json(
        store(&state)
            .cursors(
                state.runtime.agent_runtime().as_ref(),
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
    crate::spaces::hybrid::apply(&state.pool(), &id, payload).await?;
    Ok(Json(json!({"ok": true})))
}
