//! Local My Space files and their server-backed chats, results and references.

use super::{local_disk, local_spaces::local};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas_cursors::FileCursor;
use crate::models::spaces::{
    FileContent, FileDetail, FileMessageRequest, FolderSpace, KnowledgePage, NewFileKind,
    SpacePresence, SpaceResult, SpaceTree,
};

#[derive(Deserialize)]
struct Items<T> {
    items: Vec<T>,
}

/// A list route answers with a bare array or `{ items: [...] }`.
#[derive(Deserialize)]
#[serde(untagged)]
enum ListOf<T> {
    Bare(Vec<T>),
    Wrapped(Items<T>),
}

impl<T> ListOf<T> {
    fn into_vec(self) -> Vec<T> {
        match self {
            Self::Bare(items) | Self::Wrapped(Items { items }) => items,
        }
    }
}

fn seg(value: &str) -> String {
    ApiClient::path_segment(value)
}

fn body<T: serde::Serialize>(value: &T) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|e| ApiError::new(e.to_string(), None, None))
}

impl ApiClient {
    pub async fn list_spaces(&self) -> Result<Vec<FolderSpace>, ApiError> {
        Ok(vec![self.personal_space().await?])
    }

    pub async fn space_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        self.local_tree(id).await
    }

    pub async fn space_results(&self, id: &str) -> Result<Vec<SpaceResult>, ApiError> {
        Ok(self
            .get::<ListOf<SpaceResult>>(&format!("/api/spaces/{}/results", seg(id)))
            .await?
            .into_vec())
    }

    pub async fn open_knowledge(
        &self,
        id: &str,
        path: &str,
        revision: &str,
    ) -> Result<KnowledgePage, ApiError> {
        self.get(&format!(
            "/api/spaces/{}/knowledge/open?path={}&revision={}",
            seg(id),
            seg(path),
            seg(revision)
        ))
        .await
    }

    pub async fn knowledge_reference(
        &self,
        space: &str,
        path: &str,
        revision: &str,
        target: &str,
        release: Option<&str>,
    ) -> Result<Value, ApiError> {
        let mut route = format!(
            "/api/spaces/{}/knowledge/reference?path={}&revision={}&target={}",
            seg(space),
            seg(path),
            seg(revision),
            seg(target)
        );
        if let Some(id) = release {
            route.push_str("&release=");
            route.push_str(&seg(id));
        }
        self.get_json(&route).await
    }

    pub async fn space_presence(&self, id: &str) -> Result<Vec<SpacePresence>, ApiError> {
        Ok(self
            .get::<ListOf<SpacePresence>>(&format!("/api/spaces/{}/presence", seg(id)))
            .await?
            .into_vec())
    }

    /// Each bot's cursor in an opened file: where its latest tool calls work.
    pub async fn space_cursors(&self, id: &str, path: &str) -> Result<Vec<FileCursor>, ApiError> {
        Ok(self
            .get::<ListOf<FileCursor>>(&format!(
                "/api/spaces/{}/cursors?path={}",
                seg(id),
                seg(path)
            ))
            .await?
            .into_vec())
    }

    pub async fn space_read_file(&self, id: &str, path: &str) -> Result<FileContent, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| local_disk::read(root, &path))
            .await
    }

    /// Writes a file's text; refused when it changed on disk since `expected_modified_at`.
    pub async fn space_write_file(
        &self,
        id: &str,
        path: &str,
        content: String,
        expected_modified_at: Option<String>,
    ) -> Result<Value, ApiError> {
        self.save_local(id, path, content, expected_modified_at)
            .await
    }

    pub async fn space_new_folder(
        &self,
        id: &str,
        parent: &str,
        name: &str,
    ) -> Result<Value, ApiError> {
        let path = format!("{parent}/{name}");
        self.disk(id, true, move |root| {
            local_disk::create_folder(root, &path).map(|entry| json!(entry))
        })
        .await
    }

    pub async fn space_new_file(
        &self,
        id: &str,
        parent: &str,
        name: &str,
        kind: NewFileKind,
    ) -> Result<Value, ApiError> {
        let path = format!("{parent}/{name}");
        self.disk(id, true, move |root| {
            local_disk::create_file(root, &path, kind).map(|entry| json!(entry))
        })
        .await
    }

    pub async fn space_delete_entry(&self, id: &str, path: &str) -> Result<Value, ApiError> {
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            local_disk::trash(root, &path).map(|_| json!({"ok":true}))
        })
        .await
    }

    pub async fn space_open_file(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
        self.local_space_path(id, path)?;
        self.sync_local(id).await?;
        let request = json!({ "path": path });
        self.post_json(
            &format!("/api/spaces/{}/files/open", seg(id)),
            Some(&request),
        )
        .await
    }

    pub async fn space_file_detail(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
        self.get(&format!(
            "/api/spaces/{}/files/detail?path={}",
            seg(id),
            seg(path)
        ))
        .await
    }

    /// Sends a message to the file's team, or steers its running turn.
    pub async fn space_file_message(
        &self,
        id: &str,
        request: FileMessageRequest,
        run_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let mut value = body(&request)?;
        if local(&request.path) {
            value["selection"] = Value::Null;
        }
        if let Some(run_id) = run_id {
            value["steering"] =
                json!({ "runId": run_id, "requestId": uuid::Uuid::new_v4().to_string() });
        }
        self.post_json(
            &format!("/api/spaces/{}/files/messages", seg(id)),
            Some(&value),
        )
        .await
    }

    pub async fn space_file_message_with_id(
        &self,
        id: &str,
        request: FileMessageRequest,
        run_id: Option<&str>,
        request_id: &str,
    ) -> Result<Value, ApiError> {
        let mut value = body(&request)?;
        if local(&request.path) {
            value["selection"] = Value::Null;
        }
        value["requestId"] = json!(request_id);
        if let Some(run_id) = run_id {
            value["steering"] = json!({ "runId": run_id, "requestId": request_id });
        }
        self.post_json(
            &format!("/api/spaces/{}/files/messages", seg(id)),
            Some(&value),
        )
        .await
    }

    pub async fn space_canvas(&self, id: &str, path: &str) -> Result<CanvasDetail, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| local_disk::canvas(root, &path))
            .await
    }

    /// Ends a file team's turn (the chat box's Stop).
    pub async fn abort_run(&self, run_id: &str) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/runs/{}/abort", seg(run_id)),
            Some(&json!({})),
        )
        .await
    }
}
