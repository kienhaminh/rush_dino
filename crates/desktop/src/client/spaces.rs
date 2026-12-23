//! Local My Space files and their server-backed chats and references.

use std::collections::BTreeMap;

use super::{local_disk, local_versions, page_data};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas::deck::Slide;
use crate::models::canvas::index::Place;
use crate::models::cursors::FileCursor;
use crate::models::spaces::{
    FileContent, FileDetail, FileMessageRequest, FolderSpace, NewFileKind, SavedBy, SpacePresence,
    SpaceTree,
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

    /// Overwrites a file's text without checking its previous modification time.
    pub async fn space_write_file_force(
        &self,
        id: &str,
        path: &str,
        content: String,
    ) -> Result<Value, ApiError> {
        self.save_local_force(id, path, content).await
    }

    pub async fn space_new_folder(
        &self,
        id: &str,
        parent: &str,
        name: &str,
    ) -> Result<Value, ApiError> {
        let path = crate::models::spaces::join_path(parent, name);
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
        let path = crate::models::spaces::join_path(parent, name);
        self.disk(id, true, move |root| {
            local_disk::create_file(root, &path, kind).map(|entry| json!(entry))
        })
        .await
    }

    /// Makes a file that holds `content`. One that is there already stays as it is.
    pub async fn space_create_text(
        &self,
        id: &str,
        path: &str,
        content: String,
    ) -> Result<(), ApiError> {
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            local_versions::keeping(root, &path, &content, SavedBy::You, || {
                local_disk::create_bytes(root, &path, &content).map(drop)
            })
        })
        .await
    }

    pub async fn space_delete_entry(&self, id: &str, path: &str) -> Result<Value, ApiError> {
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            local_disk::trash(root, &path)?;
            local_versions::deleted(root, &path);
            page_data::deleted(root, &path);
            Ok(json!({"ok":true}))
        })
        .await
    }

    pub async fn space_open_file(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
        let (api, space, file_path) = (self.clone(), id.to_owned(), path.to_owned());
        tokio::task::spawn_blocking(move || api.local_space_path(&space, &file_path))
            .await
            .map_err(|e| ApiError::new(e.to_string(), None, None))??;
        self.sync_local(id).await?;
        let route = format!("/api/spaces/{}/files/open", seg(id));
        let request = json!({ "path": path });
        match self.post_json(&route, Some(&request)).await {
            Err(e) if e.status_code == Some(404) => {
                self.refresh_local(id);
                self.sync_local(id).await?;
                self.post_json(&route, Some(&request)).await
            }
            other => other,
        }
    }

    pub async fn space_file_detail(&self, id: &str, path: &str) -> Result<FileDetail, ApiError> {
        self.get(&format!(
            "/api/spaces/{}/files/detail?path={}",
            seg(id),
            seg(path)
        ))
        .await
    }

    /// Sends a message to the file's team. `request_id` names it, so a retry posts it once.
    pub async fn space_file_message(
        &self,
        id: &str,
        request: FileMessageRequest,
        request_id: &str,
    ) -> Result<Value, ApiError> {
        let mut value = body(&request)?;
        value["requestId"] = json!(request_id);
        self.post_json(
            &format!("/api/spaces/{}/files/messages", seg(id)),
            Some(&value),
        )
        .await
    }

    pub async fn space_canvas(&self, id: &str, path: &str) -> Result<CanvasDetail, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| local_disk::open(root, &path))
            .await
    }

    /// Puts frames of a canvas in new places, by their names in its index.
    pub async fn space_place_frames(
        &self,
        id: &str,
        canvas: &str,
        changes: BTreeMap<String, Option<Place>>,
    ) -> Result<(), ApiError> {
        let canvas = canvas.to_owned();
        self.disk(id, true, move |root| {
            local_disk::place_frames(root, &canvas, &changes)
        })
        .await
    }

    /// Writes into the list of a deck's slides what changed in it.
    pub async fn space_change_slides(
        &self,
        id: &str,
        deck: &str,
        (from, to): (Vec<Slide>, Vec<Slide>),
    ) -> Result<(), ApiError> {
        let deck = deck.to_owned();
        self.disk(id, true, move |root| {
            local_disk::change_slides(root, &deck, &from, &to)
        })
        .await
    }
    /// Ends a run.
    pub async fn abort_run(&self, run_id: &str) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/runs/{}/abort", seg(run_id)),
            Some(&json!({})),
        )
        .await
    }
}
