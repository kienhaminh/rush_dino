//! Signed, chunked chat attachments. Space imports stay on disk.
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::io::AsyncReadExt as _;

use super::api::{ApiClient, ApiError};

/// Caps checked before anything is sent; the server checks them again.
const MAX_FILES: usize = 10_000;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_CHUNK: usize = 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Local file, its path at the target, its size.
    pub files: Vec<(PathBuf, String, u64)>,
    /// Folders with nothing to send in them, named like file paths.
    pub folders: Vec<String>,
}

fn file_name(path: &Path) -> Result<String, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no name this server can use", path.display()))
}

/// What `paths` (files and folders) send: a folder's files are named below the folder's own name;
/// links and `.git` folders are left out, as when a Space copies a folder.
pub fn manifest(paths: &[PathBuf]) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut total = 0u64;
    for path in paths {
        let name = file_name(path)?;
        walk(path, &name, 0, &mut out, &mut total)?;
    }
    if out.files.is_empty() && out.folders.is_empty() {
        return Err("there is nothing to send".into());
    }
    Ok(out)
}

fn walk(
    path: &Path,
    rel: &str,
    depth: usize,
    out: &mut Manifest,
    total: &mut u64,
) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_file() {
        *total += meta.len();
        out.files
            .push((path.to_path_buf(), rel.to_owned(), meta.len()));
    } else if meta.is_dir() {
        if depth >= MAX_DEPTH {
            return Err(format!(
                "{} is over {MAX_DEPTH} folders deep",
                path.display()
            ));
        }
        let before = out.files.len() + out.folders.len();
        let mut children: Vec<_> = std::fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .flatten()
            .collect();
        children.sort_by_key(std::fs::DirEntry::file_name);
        for child in children {
            let Some(name) = child.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            walk(
                &child.path(),
                &format!("{rel}/{name}"),
                depth + 1,
                out,
                total,
            )?;
        }
        if out.files.len() + out.folders.len() == before {
            out.folders.push(rel.to_owned());
        }
    }
    if out.files.len() + out.folders.len() > MAX_FILES {
        return Err(format!(
            "that is over {MAX_FILES} files; send them in parts"
        ));
    }
    if *total > MAX_TOTAL_BYTES {
        return Err("that is over 4 GB; send it in parts".into());
    }
    Ok(())
}

fn local_error(message: impl Into<String>) -> ApiError {
    ApiError::new(message, None, None)
}

impl ApiClient {
    /// Send chat attachments to the server.
    pub async fn upload_chat_attachments(
        &self,
        paths: Vec<PathBuf>,
    ) -> Result<Vec<String>, ApiError> {
        let manifest = tokio::task::spawn_blocking(move || manifest(&paths))
            .await
            .map_err(|e| local_error(e.to_string()))?
            .map_err(local_error)?;
        let body = json!({
            "files": manifest
                .files
                .iter()
                .map(|(_, rel, size)| json!({ "path": rel, "size": size }))
                .collect::<Vec<_>>(),
            "folders": manifest.folders,
        });
        let started: Value = self.post_json("/api/uploads", Some(&body)).await?;
        let id = started["id"]
            .as_str()
            .ok_or_else(|| local_error("the server did not start the upload"))?
            .to_owned();
        let chunk = started["chunkBytes"]
            .as_u64()
            .map_or(MAX_CHUNK, |n| (n as usize).clamp(16 * 1024, MAX_CHUNK));
        let id_segment = Self::path_segment(&id);
        let finished = match self.send_pieces(&id_segment, &manifest, chunk).await {
            Ok(()) => {
                self.post_json::<Value>(&format!("/api/uploads/{id_segment}/finish"), None)
                    .await
            }
            Err(err) => Err(err),
        };
        let finished = match finished {
            Ok(finished) => finished,
            Err(err) => {
                let _ = self
                    .send_json::<Value>(
                        reqwest::Method::DELETE,
                        &format!("/api/uploads/{id_segment}"),
                        None,
                    )
                    .await;
                return Err(err);
            }
        };
        serde_json::from_value(finished["paths"].clone())
            .map_err(|_| local_error("the server did not say where the files went"))
    }

    async fn send_pieces(
        &self,
        id: &str,
        manifest: &Manifest,
        chunk: usize,
    ) -> Result<(), ApiError> {
        let mut buffer = vec![0u8; chunk];
        for (index, (local, rel, size)) in manifest.files.iter().enumerate() {
            let mut file = tokio::fs::File::open(local)
                .await
                .map_err(|e| local_error(format!("{}: {e}", local.display())))?;
            let mut offset = 0u64;
            loop {
                let mut filled = 0;
                while filled < chunk {
                    let n = file
                        .read(&mut buffer[filled..])
                        .await
                        .map_err(|e| local_error(format!("{}: {e}", local.display())))?;
                    if n == 0 {
                        break;
                    }
                    filled += n;
                }
                if filled == 0 {
                    break;
                }
                if offset + filled as u64 > *size {
                    return Err(local_error(format!(
                        "{rel} changed while it was being sent"
                    )));
                }
                self.put_bytes(
                    &format!("/api/uploads/{id}/files/{index}/{offset}"),
                    buffer[..filled].to_vec(),
                )
                .await?;
                offset += filled as u64;
            }
            if offset != *size {
                return Err(local_error(format!(
                    "{rel} changed while it was being sent"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
