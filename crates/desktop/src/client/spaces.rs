//! Folder Space routes (`/api/spaces/*`): the Spaces, each one's tree, files, results and
//! presence, and the team thread of an opened file.

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas_cursors::FileCursor;
use crate::models::spaces::{
    AddSpaceRequest, FileContent, FileDetail, FileMessageRequest, FolderSpace, ImportFilesRequest,
    NewFileKind, NewFileRequest, NewFolderRequest, ServerFolders, SpacePresence, SpaceResult,
    SpaceTree, WriteFileRequest,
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
        Ok(self
            .get::<ListOf<FolderSpace>>("/api/spaces")
            .await?
            .into_vec())
    }

    pub async fn add_space(&self, path: &str, name: Option<&str>) -> Result<FolderSpace, ApiError> {
        let request = AddSpaceRequest {
            path: Some(path.to_owned()),
            name: name.map(str::to_owned),
            git_url: None,
        };
        self.post_json("/api/spaces", Some(&body(&request)?)).await
    }

    pub async fn create_space(&self, name: &str) -> Result<FolderSpace, ApiError> {
        let request = AddSpaceRequest {
            path: None,
            name: Some(name.to_owned()),
            git_url: None,
        };
        self.post_json("/api/spaces", Some(&body(&request)?)).await
    }

    /// The folders in `path` on the server's disk (its user's home when `None`).
    pub async fn browse_server_folders(
        &self,
        path: Option<&str>,
    ) -> Result<ServerFolders, ApiError> {
        let route = match path {
            Some(path) => format!("/api/spaces/browse?path={}", seg(path)),
            None => "/api/spaces/browse".to_owned(),
        };
        self.get(&route).await
    }

    /// Has the server clone the git repository at `url` into a new folder of `parent` and add it
    /// as a Space; a clone may take minutes.
    pub async fn clone_space(&self, url: &str, parent: &str) -> Result<FolderSpace, ApiError> {
        let request = AddSpaceRequest {
            path: Some(parent.to_owned()),
            name: None,
            git_url: Some(url.to_owned()),
        };
        self.post_json_waiting(
            "/api/spaces",
            &body(&request)?,
            std::time::Duration::from_secs(11 * 60),
        )
        .await
    }

    /// Removes the Space from RushDino; its folder stays on disk.
    pub async fn remove_space(&self, id: &str) -> Result<Value, ApiError> {
        self.send_json(Method::DELETE, &format!("/api/spaces/{}", seg(id)), None)
            .await
    }

    pub async fn space_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        self.get(&format!("/api/spaces/{}/tree", seg(id))).await
    }

    pub async fn space_results(&self, id: &str) -> Result<Vec<SpaceResult>, ApiError> {
        Ok(self
            .get::<ListOf<SpaceResult>>(&format!("/api/spaces/{}/results", seg(id)))
            .await?
            .into_vec())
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
        self.get(&format!("/api/spaces/{}/file?path={}", seg(id), seg(path)))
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
        let request = WriteFileRequest {
            path: path.to_owned(),
            content,
            expected_modified_at,
        };
        self.send_json(
            Method::PUT,
            &format!("/api/spaces/{}/file", seg(id)),
            Some(&body(&request)?),
        )
        .await
    }

    pub async fn space_new_folder(
        &self,
        id: &str,
        parent: &str,
        name: &str,
    ) -> Result<Value, ApiError> {
        let request = NewFolderRequest {
            parent_path: parent.to_owned(),
            name: name.to_owned(),
        };
        self.post_json(
            &format!("/api/spaces/{}/folders", seg(id)),
            Some(&body(&request)?),
        )
        .await
    }

    pub async fn space_new_file(
        &self,
        id: &str,
        parent: &str,
        name: &str,
        kind: NewFileKind,
    ) -> Result<Value, ApiError> {
        let request = NewFileRequest {
            parent_path: parent.to_owned(),
            name: name.to_owned(),
            kind,
        };
        self.post_json(
            &format!("/api/spaces/{}/files", seg(id)),
            Some(&body(&request)?),
        )
        .await
    }

    /// Copies local files or folders into the Space.
    pub async fn space_import(
        &self,
        id: &str,
        parent: &str,
        sources: Vec<String>,
    ) -> Result<Value, ApiError> {
        let request = ImportFilesRequest {
            parent_path: parent.to_owned(),
            sources,
        };
        self.post_json(
            &format!("/api/spaces/{}/import", seg(id)),
            Some(&body(&request)?),
        )
        .await
    }

    /// Moves an entry into the Space's trash.
    pub async fn space_delete_entry(&self, id: &str, path: &str) -> Result<Value, ApiError> {
        let route = format!("/api/spaces/{}/entries?path={}", seg(id), seg(path));
        self.send_json(Method::DELETE, &route, None).await
    }

    pub async fn space_open_file(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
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

    pub async fn space_canvas(&self, id: &str, path: &str) -> Result<CanvasDetail, ApiError> {
        self.get(&format!(
            "/api/spaces/{}/canvas?path={}",
            seg(id),
            seg(path)
        ))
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
