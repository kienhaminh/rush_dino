//! Files between this desktop and a server on another machine: local files sent in signed pieces
//! (chat attachments, files added to a Space), and Space files brought back to open in this
//! computer's own viewer.
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncReadExt as _;

use super::api::{ApiClient, ApiError};

/// Caps checked before anything is sent; the server checks them again.
const MAX_FILES: usize = 10_000;
pub(super) const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_CHUNK: usize = 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Where an upload's files go on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadTarget {
    /// The bots' work folder (`work/uploads`), for a chat attachment.
    Chat,
    /// A folder of a Space, empty for its top.
    Space { id: String, parent: String },
}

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
    /// Sends local files and folders to the server and returns where they landed: paths on the
    /// server for a chat, paths inside the Space for a Space.
    pub async fn upload(
        &self,
        target: UploadTarget,
        paths: Vec<PathBuf>,
    ) -> Result<Vec<String>, ApiError> {
        let manifest = tokio::task::spawn_blocking(move || manifest(&paths))
            .await
            .map_err(|e| local_error(e.to_string()))?
            .map_err(local_error)?;
        let mut body = json!({
            "files": manifest
                .files
                .iter()
                .map(|(_, rel, size)| json!({ "path": rel, "size": size }))
                .collect::<Vec<_>>(),
            "folders": manifest.folders,
        });
        if let UploadTarget::Space { id, parent } = &target {
            body["spaceId"] = json!(id);
            body["parent"] = json!(parent);
        }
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

    /// One Space file as it is, to open in this computer's own viewer.
    pub async fn download_space_file(
        &self,
        space_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ApiError> {
        let route = format!(
            "/api/spaces/{}/download?path={}",
            Self::path_segment(space_id),
            Self::path_segment(path)
        );
        self.get_bytes(&route, DOWNLOAD_TIMEOUT).await
    }
}

/// Saves a downloaded Space file under the system's temporary folder, by its own name, for the
/// system viewer to open; a later download of the same file replaces it.
pub fn save_for_viewer(space_id: &str, path: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let safe = |part: &str| {
        part.chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let name = safe(name);
    if name.is_empty() || name.chars().all(|c| c == '.') {
        return Err(std::io::Error::other("the file has no usable name"));
    }
    let dir = std::env::temp_dir().join("RushDino").join(safe(space_id));
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(name);
    std::fs::write(&target, bytes)?;
    Ok(target)
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
