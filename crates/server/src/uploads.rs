//! Files a desktop sends to a server on another machine, in pieces small enough to sign: a chat
//! attachment lands in the bots' work folder (`work/uploads`), Space uploads are refused. The
//! server keeps the incoming pieces under `tmp/uploads` in its runtime home until the last one
//! arrives.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The largest piece one request carries, under the signed-body cap.
pub const CHUNK_BYTES: usize = 1024 * 1024;
const MAX_FILES: usize = 10_000;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_OPEN: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(60 * 60);
/// Where incoming pieces wait, under the private `tmp/` folder in the runtime home.
pub(crate) const UPLOADS_TMP_DIR: &str = "tmp/uploads";
/// Chat attachments' folder inside the bots' work folder.
pub const CHAT_UPLOADS_DIR: &str = "uploads";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StartUploadRequest {
    /// Legacy Space target. Reject it before accepting any bytes.
    pub space_id: Option<String>,
    /// Legacy folder target. Must be empty.
    #[serde(default)]
    pub parent: String,
    pub files: Vec<UploadFile>,
    /// Empty folders to make, named like file paths.
    #[serde(default)]
    pub folders: Vec<String>,
    /// One state bundle for `POST /api/state/imports`, which finishes the upload; it lands in no
    /// folder the bots can reach.
    #[serde(default)]
    pub state_import: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UploadFile {
    /// Relative and `/`-separated; the first step is the name it gets at the target.
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedUpload {
    pub id: String,
    pub chunk_bytes: usize,
}

struct IncomingFile {
    rel: String,
    size: u64,
    written: u64,
}

struct Upload {
    state_import: bool,
    dir: PathBuf,
    files: Vec<IncomingFile>,
    folders: Vec<String>,
    /// First steps of every path, in order: what lands at the target.
    tops: Vec<String>,
    touched: Instant,
}

/// Where a finished upload goes.
pub enum Target {
    Chat,
    /// A state bundle, staged by the state import that finished it.
    StateImport,
}

/// An upload whose every piece arrived: its staged top entries and where they go.
pub struct Finished {
    pub target: Target,
    pub staged: Vec<PathBuf>,
    pub dir: PathBuf,
}

#[derive(Default)]
pub struct UploadRegistry {
    open: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Upload>>>>,
}

fn not_found() -> AppError {
    AppError::NotFound("this upload is over or expired; send the files again".into())
}

/// Checks the request's paths: clean, distinct, no file where another needs a folder.
fn plan(request: &StartUploadRequest) -> Result<(Vec<IncomingFile>, Vec<String>, Vec<String>)> {
    if request.files.is_empty() && request.folders.is_empty() {
        return Err(AppError::Validation("no files to upload".into()));
    }
    if request.files.len() + request.folders.len() > MAX_FILES {
        return Err(AppError::Validation(format!(
            "an upload holds at most {MAX_FILES} files; send it in parts"
        )));
    }
    request
        .files
        .iter()
        .try_fold(0u64, |sum, file| sum.checked_add(file.size))
        .filter(|total| *total <= MAX_TOTAL_BYTES)
        .ok_or_else(|| {
            AppError::Validation("an upload holds at most 4 GB; send it in parts".into())
        })?;
    let mut files = Vec::with_capacity(request.files.len());
    let mut folders = Vec::with_capacity(request.folders.len());
    let mut tops: Vec<String> = Vec::new();
    let mut taken_files = std::collections::HashSet::new();
    let mut needed_dirs = std::collections::HashSet::new();
    let mut note = |rel: &str, is_file: bool, tops: &mut Vec<String>| -> Result<()> {
        let mut prefix = String::new();
        let steps: Vec<&str> = rel.split('/').collect();
        for (index, step) in steps.iter().enumerate() {
            if index > 0 {
                prefix.push('/');
            }
            prefix.push_str(step);
            let last = index + 1 == steps.len();
            if last && is_file {
                if !taken_files.insert(prefix.clone()) || needed_dirs.contains(&prefix) {
                    return Err(AppError::Validation(format!("`{rel}` is named twice")));
                }
            } else {
                if taken_files.contains(&prefix) {
                    return Err(AppError::Validation(format!("`{rel}` is named twice")));
                }
                needed_dirs.insert(prefix.clone());
            }
        }
        if !tops.iter().any(|top| top == steps[0]) {
            tops.push(steps[0].to_owned());
        }
        Ok(())
    };
    for file in &request.files {
        let rel = crate::spaces::clean_path(&file.path)?;
        note(&rel, true, &mut tops)?;
        files.push(IncomingFile {
            rel,
            size: file.size,
            written: 0,
        });
    }
    for folder in &request.folders {
        let rel = crate::spaces::clean_path(folder)?;
        note(&rel, false, &mut tops)?;
        folders.push(rel);
    }
    Ok((files, folders, tops))
}

impl UploadRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<Upload>>>> {
        self.open.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn get(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<Upload>>> {
        self.lock().get(id).cloned().ok_or_else(not_found)
    }

    /// Opens an upload staged under `home`, after dropping uploads idle for an hour.
    pub async fn start(&self, home: &Path, request: StartUploadRequest) -> Result<StartedUpload> {
        if request.space_id.is_some() || !request.parent.is_empty() {
            return Err(AppError::Validation(
                "Import Space files directly on the desktop".into(),
            ));
        }
        if request.state_import && (request.files.len() != 1 || !request.folders.is_empty()) {
            return Err(AppError::Validation(
                "a state import sends one bundle file and nothing else".into(),
            ));
        }
        let (files, folders, tops) = plan(&request)?;
        let uploads_tmp = ensure_private_uploads_dir(home)?;
        self.sweep(&uploads_tmp).await;
        let id = format!("upl_{}", Uuid::new_v4().simple());
        let dir = uploads_tmp.join(&id);
        tokio::fs::create_dir_all(&dir).await?;
        let upload = Upload {
            state_import: request.state_import,
            dir,
            files,
            folders,
            tops,
            touched: Instant::now(),
        };
        let refused = {
            let mut open = self.lock();
            if open.len() >= MAX_OPEN {
                Some(upload.dir)
            } else {
                open.insert(id.clone(), Arc::new(tokio::sync::Mutex::new(upload)));
                None
            }
        };
        if let Some(dir) = refused {
            let _ = tokio::fs::remove_dir_all(dir).await;
            return Err(AppError::Conflict(
                "too many uploads at once; wait for one to finish".into(),
            ));
        }
        Ok(StartedUpload {
            id,
            chunk_bytes: CHUNK_BYTES,
        })
    }

    /// Drops uploads idle past [`IDLE_TTL`] and `tmp/uploads` entries no open upload owns.
    pub(crate) async fn sweep_home(&self, home: &Path) -> usize {
        self.sweep(&home.join(UPLOADS_TMP_DIR)).await
    }

    /// Drops uploads idle past [`IDLE_TTL`] and incoming folders no open upload owns.
    async fn sweep(&self, uploads_tmp: &Path) -> usize {
        let now = Instant::now();
        let live: Vec<String> = {
            let mut open = self.lock();
            open.retain(|_, upload| {
                upload
                    .try_lock()
                    .map_or(true, |u| now.duration_since(u.touched) < IDLE_TTL)
            });
            open.keys().cloned().collect()
        };
        let Ok(mut entries) = tokio::fs::read_dir(uploads_tmp).await else {
            return 0;
        };
        let mut removed = 0usize;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if live.contains(&name) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
                continue;
            };
            let result = if meta.file_type().is_symlink() || !meta.is_dir() {
                tokio::fs::remove_file(&path).await
            } else {
                tokio::fs::remove_dir_all(&path).await
            };
            if result.is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// Writes one piece of file `index` at `offset`; a piece already written is accepted again.
    /// Returns how much of the file has arrived.
    pub async fn write(&self, id: &str, index: usize, offset: u64, bytes: Vec<u8>) -> Result<u64> {
        let upload = self.get(id)?;
        let mut upload = upload.lock().await;
        upload.touched = Instant::now();
        let dir = upload.dir.clone();
        let file = upload
            .files
            .get_mut(index)
            .ok_or_else(|| AppError::Validation(format!("this upload has no file {index}")))?;
        let end = offset
            .checked_add(bytes.len() as u64)
            .filter(|end| *end <= file.size)
            .ok_or_else(|| {
                AppError::Validation(format!("`{}` is longer than announced", file.rel))
            })?;
        if end <= file.written {
            return Ok(file.written);
        }
        if offset != file.written {
            return Err(AppError::Conflict(format!(
                "`{}` continues at byte {}",
                file.rel, file.written
            )));
        }
        let path = dir.join(&file.rel);
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            use std::io::Write as _;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::fs::OpenOptions::new()
                .create(true)
                .append(offset > 0)
                .write(true)
                .truncate(offset == 0)
                .open(&path)?;
            out.write_all(&bytes)
        })
        .await
        .map_err(|err| AppError::Agent(err.to_string()))??;
        file.written = end;
        Ok(end)
    }

    /// Ends upload `id` once every file arrived; the caller puts [`Finished::staged`] in place
    /// and then removes [`Finished::dir`].
    pub async fn finish(&self, id: &str) -> Result<Finished> {
        let upload = self.get(id)?;
        let upload = upload.lock().await;
        if let Some(file) = upload.files.iter().find(|f| f.written < f.size) {
            return Err(AppError::Conflict(format!(
                "`{}` has {} of {} bytes",
                file.rel, file.written, file.size
            )));
        }
        let dir = upload.dir.clone();
        let made: Vec<String> = upload
            .files
            .iter()
            .filter(|f| f.size == 0)
            .map(|f| f.rel.clone())
            .collect();
        let folders = upload.folders.clone();
        let tops = upload.tops.clone();
        let target = if upload.state_import {
            Target::StateImport
        } else {
            Target::Chat
        };
        drop(upload);
        self.lock().remove(id);
        let staged_dir = dir.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            for folder in folders {
                std::fs::create_dir_all(staged_dir.join(folder))?;
            }
            for empty in made {
                let path = staged_dir.join(empty);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(path)?;
            }
            Ok(())
        })
        .await
        .map_err(|err| AppError::Agent(err.to_string()))??;
        Ok(Finished {
            target,
            staged: tops.iter().map(|top| dir.join(top)).collect(),
            dir,
        })
    }

    /// Whether upload `id` carries a state bundle.
    pub async fn is_state_import(&self, id: &str) -> Result<bool> {
        let upload = self.get(id)?;
        let state_import = upload.lock().await.state_import;
        Ok(state_import)
    }

    /// Drops upload `id` and what arrived of it.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let upload = self.lock().remove(id).ok_or_else(not_found)?;
        let dir = upload.lock().await.dir.clone();
        let _ = tokio::fs::remove_dir_all(dir).await;
        Ok(())
    }
}

fn ensure_private_uploads_dir(home: &Path) -> std::io::Result<PathBuf> {
    let tmp_root = home.join("tmp");
    let uploads_dir = home.join(UPLOADS_TMP_DIR);
    std::fs::create_dir_all(&uploads_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_root, std::fs::Permissions::from_mode(0o700))?;
        std::fs::set_permissions(&uploads_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(uploads_dir)
}

/// Moves the staged entries into `home`'s `work/uploads`, renamed on a clash; returns their
/// paths on the server.
pub async fn place_in_chat_uploads(home: &Path, staged: Vec<PathBuf>) -> Result<Vec<String>> {
    let dest = rushdino_common::init::work_dir(home).join(CHAT_UPLOADS_DIR);
    tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
        std::fs::create_dir_all(&dest)?;
        let mut made = Vec::with_capacity(staged.len());
        for source in staged {
            let name = source
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| AppError::Validation("an uploaded entry has no name".into()))?;
            let target = dest.join(crate::spaces::free_name(&dest, name));
            std::fs::rename(&source, &target)?;
            made.push(target.to_string_lossy().into_owned());
        }
        Ok(made)
    })
    .await
    .map_err(|err| AppError::Agent(err.to_string()))?
}
