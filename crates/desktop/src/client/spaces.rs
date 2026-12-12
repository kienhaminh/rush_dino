//! Folder Space routes (`/api/spaces/*`): the Spaces, each one's tree, files, results and
//! presence, and the team thread of an opened file.

use super::{local_disk, local_spaces::local};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas_cursors::FileCursor;
use crate::models::spaces::{
    AddSpaceRequest, FileContent, FileDetail, FileMessageRequest, FolderSpace, HandoffSummary,
    ImportFilesRequest, KnowledgePage, KnowledgePromotion, NewFileKind, NewFileRequest,
    NewFolderRequest, ServerFolders, SpacePresence, SpaceResult, SpaceTree, TreeEntry,
    WriteFileRequest,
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
        let result = self
            .send_json(Method::DELETE, &format!("/api/spaces/{}", seg(id)), None)
            .await?;
        self.forget_local_space(id);
        Ok(result)
    }

    pub async fn space_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        let synced = self.has_link(id) && self.sync_local(id).await.is_ok();
        // A deferred disconnect can finish during sync.
        let owner = self.has_link(id);
        let available = owner && synced;
        let mut tree: SpaceTree = self.get(&format!("/api/spaces/{}/tree", seg(id))).await?;
        for entry in &mut tree.entries {
            entry.local_owner = owner && entry.device_name.is_some() && local(&entry.path);
            entry.local_available = available
                && local(&entry.path)
                && entry.device_name.is_some()
                && !entry.needs_relink;
        }
        Ok(tree)
    }

    pub async fn space_results(&self, id: &str) -> Result<Vec<SpaceResult>, ApiError> {
        Ok(self
            .get::<ListOf<SpaceResult>>(&format!("/api/spaces/{}/results", seg(id)))
            .await?
            .into_vec())
    }

    pub async fn space_knowledge(&self, id: &str) -> Result<Vec<KnowledgePage>, ApiError> {
        Ok(self
            .get::<ListOf<KnowledgePage>>(&format!("/api/spaces/{}/knowledge", seg(id)))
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

    pub async fn shared_knowledge(&self) -> Result<Vec<KnowledgePage>, ApiError> {
        Ok(self
            .get::<ListOf<KnowledgePage>>("/api/knowledge/shared")
            .await?
            .into_vec())
    }

    pub async fn verify_knowledge(
        &self,
        id: &str,
        path: &str,
        revision: &str,
    ) -> Result<KnowledgePage, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/knowledge/verify", seg(id)),
            Some(&json!({"path": path, "revision": revision})),
        )
        .await
    }

    pub async fn create_knowledge(
        &self,
        id: &str,
        path: &str,
        content: &str,
    ) -> Result<KnowledgePage, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/knowledge/save", seg(id)),
            Some(&json!({"path": path, "content": content, "expectedRevision": null})),
        )
        .await
    }

    pub async fn edit_knowledge(
        &self,
        id: &str,
        path: &str,
        content: &str,
        parent: &str,
    ) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/knowledge/save", seg(id)),
            Some(&json!({"path":path,"content":content,"expectedRevision":parent})),
        )
        .await
    }

    pub async fn share_knowledge(
        &self,
        id: &str,
        path: &str,
        revision: &str,
    ) -> Result<Value, ApiError> {
        self.post_json(
            "/api/knowledge/shared",
            Some(&json!({"spaceId": id, "path": path, "revision": revision})),
        )
        .await
    }

    pub async fn unshare_knowledge(&self, id: &str, path: &str) -> Result<Value, ApiError> {
        self.send_json(
            Method::DELETE,
            &format!(
                "/api/knowledge/shared?spaceId={}&path={}",
                seg(id),
                seg(path)
            ),
            None,
        )
        .await
    }

    pub async fn space_handoffs(&self, id: &str) -> Result<Vec<HandoffSummary>, ApiError> {
        Ok(self
            .get::<ListOf<HandoffSummary>>(&format!("/api/context-handoffs?spaceId={}", seg(id)))
            .await?
            .into_vec())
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

    pub async fn knowledge_release_history(
        &self,
        id: &str,
    ) -> Result<crate::models::spaces::ReleaseHistory, ApiError> {
        self.get(&format!("/api/spaces/{}/knowledge/releases", seg(id)))
            .await
    }

    pub async fn select_knowledge_release(
        &self,
        id: &str,
        expected: Option<String>,
        release: Option<String>,
    ) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/knowledge/releases/selection", seg(id)),
            Some(&json!({"expected":expected,"release":release})),
        )
        .await
    }

    pub async fn export_knowledge_bundle(
        &self,
        id: &str,
        target: &std::path::Path,
    ) -> Result<usize, ApiError> {
        let release: Value = self
            .post_json(
                &format!("/api/spaces/{}/knowledge/releases", seg(id)),
                Some(&json!({})),
            )
            .await?;
        let release_id = release
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::new("Invalid release response", None, None))?;
        let omitted = release.get("omitted").and_then(Value::as_u64).unwrap_or(0) as usize;
        let route = format!(
            "/api/spaces/{}/knowledge/releases/{}/download",
            seg(id),
            seg(release_id)
        );
        let temporary =
            target.with_file_name(format!(".rushdino-export-{}.tmp", uuid::Uuid::new_v4()));
        let result = async {
            self.download_to_file(
                &route,
                &temporary,
                std::time::Duration::from_secs(120),
                &|_| {},
            )
            .await?;
            tokio::fs::hard_link(&temporary, target)
                .await
                .map_err(|e| ApiError::new(format!("Could not save bundle: {e}"), None, None))?;
            Ok(omitted)
        }
        .await;
        let _ = tokio::fs::remove_file(&temporary).await;
        result
    }

    pub async fn import_knowledge_bundle(&self, path: &std::path::Path) -> Result<Value, ApiError> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|e| ApiError::new(format!("Could not read bundle: {e}"), None, None))?;
        if metadata.len() > 32 * 1024 * 1024 {
            return Err(ApiError::new("Bundle exceeds 32 MiB", None, None));
        }
        use tokio::io::AsyncReadExt as _;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| ApiError::new(format!("Could not read bundle: {e}"), None, None))?;
        let mut bytes = Vec::new();
        file.take(32 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| ApiError::new(format!("Could not read bundle: {e}"), None, None))?;
        if bytes.len() > 32 * 1024 * 1024 {
            return Err(ApiError::new("Bundle exceeds 32 MiB", None, None));
        }
        self.post_zip("/api/knowledge/import", bytes).await
    }

    pub async fn handoff_history(&self, id: &str) -> Result<Value, ApiError> {
        self.get(&format!("/api/context-handoffs/{}", seg(id)))
            .await
    }

    pub async fn knowledge_promotions(&self) -> Result<Vec<KnowledgePromotion>, ApiError> {
        #[derive(Deserialize)]
        struct Promotions {
            promotions: Vec<KnowledgePromotion>,
        }
        Ok(self
            .get::<Promotions>("/api/knowledge/promotions")
            .await?
            .promotions)
    }

    pub async fn knowledge_promotion_action(
        &self,
        id: &str,
        action: &str,
        reason: &str,
    ) -> Result<Value, ApiError> {
        let body = if action == "apply" {
            json!({})
        } else {
            json!({"reason": reason})
        };
        self.post_json(
            &format!("/api/knowledge/promotions/{}/{}", seg(id), action),
            Some(&body),
        )
        .await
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
        if local(path) && self.has_link(id) {
            let path = path.to_owned();
            return self
                .disk(id, false, move |root| local_disk::read(root, &path))
                .await;
        }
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
        if self.desktop_target(id, path).await? {
            return self
                .save_local(id, path, content, expected_modified_at)
                .await;
        }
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
        if self.desktop_target(id, parent).await? {
            let path = format!("{parent}/{name}");
            return self
                .disk(id, true, move |root| {
                    local_disk::create_folder(root, &path).map(|entry| json!(entry))
                })
                .await;
        }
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
        if self.desktop_target(id, parent).await? {
            let path = format!("{parent}/{name}");
            return self
                .disk(id, true, move |root| {
                    local_disk::create_file(root, &path, kind).map(|entry| json!(entry))
                })
                .await;
        }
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
        if self.desktop_target(id, parent).await? {
            let files = sources
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect::<Vec<_>>();
            return Ok(json!({"items":self.import_local_space(id,parent,&files).await?}));
        }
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
        if self.desktop_target(id, path).await? {
            let path = path.to_owned();
            return self
                .disk(id, true, move |root| {
                    local_disk::trash(root, &path).map(|_| json!({"ok":true}))
                })
                .await;
        }
        let route = format!("/api/spaces/{}/entries?path={}", seg(id), seg(path));
        self.send_json(Method::DELETE, &route, None).await
    }

    pub async fn space_open_file(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
        if local(path) && self.has_link(id) {
            self.sync_local(id).await?;
        }
        let request = json!({ "path": path });
        self.post_json(
            &format!("/api/spaces/{}/files/open", seg(id)),
            Some(&request),
        )
        .await
    }

    pub async fn space_markdown_copy(&self, id: &str, path: &str) -> Result<TreeEntry, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/files/markdown-copy", seg(id)),
            Some(&json!({ "path": path })),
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
        if local(path) && self.has_link(id) {
            let path = path.to_owned();
            return self
                .disk(id, false, move |root| local_disk::canvas(root, &path))
                .await;
        }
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
