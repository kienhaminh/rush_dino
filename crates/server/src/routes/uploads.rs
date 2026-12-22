//! Files sent from a desktop on another machine: start an upload, send its pieces, finish it into
//! a chat's uploads folder. Domain logic lives in `crate::uploads`.
use std::path::{Path as FsPath, PathBuf};

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use rushdino_common::Result;
use serde_json::{json, Value};

use crate::{
    blob_store::{guess_content_type, SharedBlobStore},
    routes::common::DeleteAck,
    state::AppState,
    uploads::{self, StartUploadRequest, StartedUpload, Target},
};

const MAX_REMOTE_MIRROR_BYTES: u64 = 100 * 1024 * 1024;

pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartUploadRequest>,
) -> Result<Json<StartedUpload>> {
    let home = state.config().data_dir.clone();
    Ok(Json(state.uploads.start(&home, request).await?))
}

pub async fn write_piece(
    State(state): State<AppState>,
    Path((id, index, offset)): Path<(String, usize, u64)>,
    body: Bytes,
) -> Result<Json<Value>> {
    let written = state
        .uploads
        .write(&id, index, offset, body.to_vec())
        .await?;
    Ok(Json(json!({ "written": written })))
}

pub async fn finish(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    if state.uploads.is_state_import(&id).await? {
        return Err(rushdino_common::AppError::Validation(
            "a state bundle upload is finished by POST /api/state/imports".into(),
        ));
    }
    let finished = state.uploads.finish(&id).await?;
    let placed = match finished.target {
        Target::Chat => {
            let home = state.config().data_dir.clone();
            match uploads::place_in_chat_uploads(&home, finished.staged).await {
                Ok(paths) => {
                    if state.blob_store().is_remote() {
                        let uploads_root =
                            rushdino_common::init::work_dir(&home).join(uploads::CHAT_UPLOADS_DIR);
                        let blobs =
                            mirror_paths_to_blob_store(state.blob_store(), &uploads_root, &paths)
                                .await;
                        if blobs.is_empty() {
                            Ok(json!({ "paths": paths }))
                        } else {
                            Ok(json!({ "paths": paths, "blobs": blobs }))
                        }
                    } else {
                        Ok(json!({ "paths": paths }))
                    }
                }
                Err(err) => Err(err),
            }
        }
        Target::StateImport => Err(rushdino_common::AppError::Validation(
            "a state bundle upload is finished by POST /api/state/imports".into(),
        )),
    };
    let _ = tokio::fs::remove_dir_all(&finished.dir).await;
    Ok(Json(placed?))
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteAck>> {
    state.uploads.cancel(&id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub(crate) async fn mirror_paths_to_blob_store(
    blob_store: &SharedBlobStore,
    uploads_root: &FsPath,
    paths: &[String],
) -> Vec<String> {
    let entries: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let root = uploads_root.to_path_buf();
    let files = tokio::task::spawn_blocking(move || collect_regular_files(&root, &entries))
        .await
        .unwrap_or_default();

    let mut mirrored = Vec::new();
    for (full_path, rel_key) in files {
        let Ok(meta) = tokio::fs::metadata(&full_path).await else {
            continue;
        };
        if meta.len() > MAX_REMOTE_MIRROR_BYTES {
            tracing::warn!(
                path = %full_path.display(),
                bytes = meta.len(),
                "skipping object storage mirror for upload exceeding 100 MB limit"
            );
            continue;
        }
        let Ok(bytes) = tokio::fs::read(&full_path).await else {
            continue;
        };
        let key = format!("uploads/{rel_key}");
        let content_type = guess_content_type(&rel_key);
        match blob_store.put(&key, Bytes::from(bytes), content_type).await {
            Ok(saved) => mirrored.push(saved.key),
            Err(err) => {
                tracing::warn!(%key, %err, "failed to mirror chat upload to object storage");
            }
        }
    }
    mirrored
}

fn collect_regular_files(root: &FsPath, entries: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let Ok(canonical_root) = root.canonicalize() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = entries.to_vec();
    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if let Ok(read_dir) = std::fs::read_dir(&path) {
                for entry in read_dir.flatten() {
                    stack.push(entry.path());
                }
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Ok(canonical) = path.canonicalize() else {
            continue;
        };
        let Ok(rel) = canonical.strip_prefix(&canonical_root) else {
            continue;
        };
        let rel_key = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        if !rel_key.is_empty() {
            out.push((canonical, rel_key));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::blob_store::LocalBlobStore;

    #[tokio::test]
    async fn mirror_paths_to_blob_store_copies_files_and_skips_outside_paths() {
        let dir = tempfile::tempdir().unwrap();
        let uploads_root = dir.path().join("work/uploads");
        let nested = uploads_root.join("folder");
        std::fs::create_dir_all(&nested).unwrap();
        let f1 = uploads_root.join("brief.pdf");
        let f2 = nested.join("photo.png");
        let outside = dir.path().join("secret.txt");
        std::fs::write(&f1, b"pdf-data").unwrap();
        std::fs::write(&f2, b"png-data").unwrap();
        std::fs::write(&outside, b"no").unwrap();

        let store: SharedBlobStore = Arc::new(LocalBlobStore::new(dir.path().join("blobs")));
        let mirrored = mirror_paths_to_blob_store(
            &store,
            &uploads_root,
            &[
                f1.to_string_lossy().into_owned(),
                uploads_root.join("folder").to_string_lossy().into_owned(),
                outside.to_string_lossy().into_owned(),
            ],
        )
        .await;
        assert_eq!(
            mirrored,
            vec!["uploads/brief.pdf", "uploads/folder/photo.png"]
        );
        assert_eq!(
            store
                .get("uploads/brief.pdf")
                .await
                .unwrap()
                .unwrap()
                .bytes
                .as_ref(),
            b"pdf-data"
        );
        assert_eq!(
            store
                .get("uploads/folder/photo.png")
                .await
                .unwrap()
                .unwrap()
                .bytes
                .as_ref(),
            b"png-data"
        );
        assert!(store.get("uploads/secret.txt").await.unwrap().is_none());
    }
}
