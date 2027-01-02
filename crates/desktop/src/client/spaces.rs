//! Local Space file operations directly on `~/.rushdino/space`.

use std::collections::BTreeMap;

use super::local::{disk, document, spaces, versions};
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas::deck::Slide;
use crate::models::canvas::index::Place;
use crate::models::spaces::{FileBody, FileContent, FolderSpace, NewFileKind, SavedBy, SpaceTree};

impl ApiClient {
    pub async fn list_spaces(&self) -> Result<Vec<FolderSpace>, ApiError> {
        Ok(vec![self.personal_space().await?])
    }

    pub async fn space_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        self.local_tree(id).await
    }

    /// Read a still thumbnail without loading the full animation into the transcript.
    pub(crate) async fn artifact_image(
        &self,
        id: &str,
        path: &str,
        svg: gpui::SvgRenderer,
    ) -> Result<std::sync::Arc<gpui::RenderImage>, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| {
            use std::io::Read as _;
            const LIMIT: u64 = 32 * 1024 * 1024;
            let mut data = Vec::new();
            disk::file(root, &path)?
                .take(LIMIT + 1)
                .read_to_end(&mut data)
                .map_err(|e| e.to_string())?;
            if data.len() as u64 > LIMIT {
                return Err("Image too large for a chat preview".into());
            }
            crate::models::media::picture::thumbnail(
                &data,
                path.to_ascii_lowercase().ends_with(".svg"),
                &svg,
            )
        })
        .await
    }

    /// Run slow document converters separately from the Space's queue of file edits.
    pub(crate) async fn artifact_cover(
        &self,
        id: &str,
        path: &str,
    ) -> Option<(std::sync::Arc<gpui::RenderImage>, String)> {
        static CONVERTERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let permit = CONVERTERS.acquire().await.ok()?;
        let (api, space, path) = (self.clone(), id.to_owned(), path.to_owned());
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let root = api.local_space_root(&space).ok()?;
            document::cover(&root, &path).ok()
        })
        .await
        .ok()
        .flatten()
    }

    /// A chat preview uses the same local-folder boundary as the editor.
    pub(crate) async fn artifact_text(&self, id: &str, path: &str) -> Result<FileBody, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| {
            if document::is_document(&path) {
                let (_, size, revision) = disk::inspect(root, &path)?;
                let text = document::text(root, &path)?;
                return Ok(FileBody {
                    path,
                    size,
                    modified_at: Some(revision),
                    content: Some(text.chars().take(4096).collect()),
                    ..Default::default()
                });
            }
            Ok(disk::read(root, &path)?.file)
        })
        .await
    }

    pub async fn space_read_file(&self, id: &str, path: &str) -> Result<FileContent, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| disk::read(root, &path))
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
            disk::create_folder(root, &path).map(|entry| json!(entry))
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
            disk::create_file(root, &path, kind).map(|entry| json!(entry))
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
            versions::keeping(root, &path, content.as_bytes(), SavedBy::You, || {
                disk::create_bytes(root, &path, &content).map(drop)
            })
        })
        .await
    }

    pub async fn space_delete_entry(&self, id: &str, path: &str) -> Result<Value, ApiError> {
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            spaces::trash_entry(root, &path)?;
            Ok(json!({"ok":true}))
        })
        .await
    }

    pub async fn space_canvas(&self, id: &str, path: &str) -> Result<CanvasDetail, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| disk::open(root, &path))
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
            disk::place_frames(root, &canvas, &changes)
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
            disk::change_slides(root, &deck, &from, &to)
        })
        .await
    }
}
