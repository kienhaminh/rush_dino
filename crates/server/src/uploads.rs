//! Files a desktop sends to a server on another machine, in pieces small enough to sign: a chat
//! attachment lands in the bots' work folder (`work/uploads`), Space uploads are refused. The
//! server keeps the incoming pieces under `tmp/uploads` in its runtime home until the last one
//! arrives.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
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
/// Grace period before housekeeping removes an untracked directory under `tmp/uploads`.
const SWEEP_GRACE: Duration = Duration::from_secs(5 * 60);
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

/// Holds a finished upload's ID in `UploadRegistry::draining` until the caller finishes moving
/// its staged files out of `tmp/uploads`.
pub struct DrainGuard {
    draining: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for DrainGuard {
    fn drop(&mut self) {
        self.draining
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&self.id);
    }
}

/// An upload whose every piece arrived: its staged top entries and where they go.
pub struct Finished {
    pub target: Target,
    pub staged: Vec<PathBuf>,
    pub dir: PathBuf,
    pub(crate) drain: DrainGuard,
}

#[derive(Default)]
pub struct UploadRegistry {
    open: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Upload>>>>,
    draining: Arc<Mutex<HashSet<String>>>,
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
    let mut taken_files: HashSet<String> = HashSet::new();
    let mut needed_dirs: HashSet<String> = HashSet::new();
    let mut seen_tops: HashSet<String> = HashSet::new();
    let mut note = |rel: &str, is_file: bool, tops: &mut Vec<String>| -> Result<()> {
        let mut prefix = String::new();
        let steps: Vec<&str> = rel.split('/').collect();
        for (index, step) in steps.iter().enumerate() {
            if index > 0 {
                prefix.push('/');
            }
            prefix.push_str(&step.to_lowercase());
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
        if seen_tops.insert(steps[0].to_lowercase()) {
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
        self.sweep(&uploads_tmp, SystemTime::now()).await;
        let id = format!("upl_{}", Uuid::new_v4().simple());
        let dir = uploads_tmp.join(&id);
        let upload = Upload {
            state_import: request.state_import,
            dir: dir.clone(),
            files,
            folders,
            tops,
            touched: Instant::now(),
        };
        {
            let mut open = self.lock();
            if open.len() >= MAX_OPEN {
                return Err(AppError::Conflict(
                    "too many uploads at once; wait for one to finish".into(),
                ));
            }
            open.insert(id.clone(), Arc::new(tokio::sync::Mutex::new(upload)));
        }
        if let Err(err) = tokio::fs::create_dir_all(&dir).await {
            self.lock().remove(&id);
            return Err(err.into());
        }
        Ok(StartedUpload {
            id,
            chunk_bytes: CHUNK_BYTES,
        })
    }

    /// Drops uploads idle past [`IDLE_TTL`] and `tmp/uploads` entries no open or draining upload owns.
    #[cfg(test)]
    pub(crate) async fn sweep_home(&self, home: &Path) -> usize {
        self.sweep_home_at(home, SystemTime::now()).await
    }

    /// Drops uploads idle past [`IDLE_TTL`] and `tmp/uploads` entries no open or draining upload
    /// owns that are older than [`SWEEP_GRACE`] relative to `wall_now`.
    pub(crate) async fn sweep_home_at(&self, home: &Path, wall_now: SystemTime) -> usize {
        self.sweep(&home.join(UPLOADS_TMP_DIR), wall_now).await
    }

    /// Drops uploads idle past [`IDLE_TTL`] and incoming folders no open or draining upload owns.
    async fn sweep(&self, uploads_tmp: &Path, wall_now: SystemTime) -> usize {
        let now = Instant::now();
        let live: HashSet<String> = {
            let mut open = self.lock();
            open.retain(|_, upload| {
                upload
                    .try_lock()
                    .map_or(true, |u| now.duration_since(u.touched) < IDLE_TTL)
            });
            let draining = self.draining.lock().unwrap_or_else(|err| err.into_inner());
            open.keys().chain(draining.iter()).cloned().collect()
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
            let old_enough = meta
                .modified()
                .ok()
                .and_then(|modified| wall_now.duration_since(modified).ok())
                .is_some_and(|age| age >= SWEEP_GRACE);
            if !old_enough {
                continue;
            }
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
            use std::io::{Seek as _, SeekFrom, Write as _};
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(offset == 0)
                .open(&path)?;
            if offset > 0 {
                out.seek(SeekFrom::Start(offset))?;
            }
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
        let drain = {
            let mut open = self.lock();
            self.draining
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .insert(id.to_owned());
            open.remove(id);
            DrainGuard {
                draining: self.draining.clone(),
                id: id.to_owned(),
            }
        };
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
            drain,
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

/// Moves the staged entries into `home`'s `work/uploads`, renamed atomically on a clash;
/// returns their paths on the server.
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
            let target = move_entry_no_clobber(&source, &dest, name)?;
            made.push(target.to_string_lossy().into_owned());
        }
        Ok(made)
    })
    .await
    .map_err(|err| AppError::Agent(err.to_string()))?
}

fn candidate_name(name: &str, attempt: usize) -> String {
    if attempt <= 1 {
        return name.to_owned();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    format!("{stem} {attempt}{ext}")
}

fn move_entry_no_clobber(source: &Path, dest: &Path, name: &str) -> Result<PathBuf> {
    let meta = std::fs::symlink_metadata(source)?;
    if meta.file_type().is_symlink() {
        return Err(AppError::Validation(
            "uploaded entry cannot be a symlink".into(),
        ));
    }
    let is_dir = meta.is_dir();
    let initial = crate::spaces::free_name(dest, name)?;
    let mut attempt = 0usize;
    loop {
        let candidate = if attempt == 0 {
            initial.clone()
        } else {
            candidate_name(name, attempt + 1)
        };
        attempt += 1;
        let target = dest.join(&candidate);
        if is_dir {
            match std::fs::create_dir(&target) {
                Ok(()) => {
                    if let Err(err) = move_dir_contents(source, &target) {
                        let _ = std::fs::remove_dir_all(&target);
                        return Err(err.into());
                    }
                    std::fs::remove_dir(source)?;
                    return Ok(target);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.into()),
            }
        } else {
            match move_file_no_clobber(source, &target) {
                Ok(()) => return Ok(target),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.into()),
            }
        }
    }
}

fn move_file_no_clobber(source: &Path, target: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(source, target) {
        Ok(()) => std::fs::remove_file(source),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => copy_file_create_new(source, target),
    }
}

fn copy_file_create_new(source: &Path, target: &Path) -> std::io::Result<()> {
    let mut src = std::fs::File::open(source)?;
    let perms = src.metadata()?.permissions();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::fs::PermissionsExt;
        options.mode(perms.mode() & 0o777);
    }
    let mut dst = options.open(target)?;
    let copied = std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all());
    drop(dst);
    if let Err(err) = copied {
        let _ = std::fs::remove_file(target);
        return Err(err);
    }
    let _ = std::fs::set_permissions(target, perms);
    std::fs::remove_file(source)
}

fn move_dir_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            match std::fs::rename(&src, &dst) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::CrossesDevices => {
                    std::fs::create_dir_all(&dst)?;
                    move_dir_contents(&src, &dst)?;
                    std::fs::remove_dir(&src)?;
                }
                Err(err) => return Err(err),
            }
        } else {
            match std::fs::rename(&src, &dst) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::CrossesDevices => {
                    copy_file_create_new(&src, &dst)?;
                }
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_rejects_case_insensitive_collisions() {
        let dup_file = StartUploadRequest {
            space_id: None,
            parent: String::new(),
            files: vec![
                UploadFile {
                    path: "Notes.md".into(),
                    size: 1,
                },
                UploadFile {
                    path: "notes.md".into(),
                    size: 1,
                },
            ],
            folders: vec![],
            state_import: false,
        };
        assert!(plan(&dup_file).is_err());

        let file_dir = StartUploadRequest {
            space_id: None,
            parent: String::new(),
            files: vec![
                UploadFile {
                    path: "Docs".into(),
                    size: 1,
                },
                UploadFile {
                    path: "docs/a.md".into(),
                    size: 1,
                },
            ],
            folders: vec![],
            state_import: false,
        };
        assert!(plan(&file_dir).is_err());
    }

    #[tokio::test]
    async fn write_seeks_to_offset_and_sweep_respects_draining_and_grace_period() {
        let dir = tempfile::tempdir().unwrap();
        let reg = UploadRegistry::default();
        let started = reg
            .start(
                dir.path(),
                StartUploadRequest {
                    space_id: None,
                    parent: String::new(),
                    files: vec![UploadFile {
                        path: "hello.txt".into(),
                        size: 10,
                    }],
                    folders: vec![],
                    state_import: false,
                },
            )
            .await
            .unwrap();

        assert_eq!(
            reg.write(&started.id, 0, 0, b"hello".to_vec())
                .await
                .unwrap(),
            5
        );
        // Simulate retry after partial write where offset 0 already exists.
        assert_eq!(
            reg.write(&started.id, 0, 0, b"hello".to_vec())
                .await
                .unwrap(),
            5
        );
        assert_eq!(
            reg.write(&started.id, 0, 5, b"world".to_vec())
                .await
                .unwrap(),
            10
        );

        let finished = reg.finish(&started.id).await.unwrap();
        assert_eq!(std::fs::read(&finished.staged[0]).unwrap(), b"helloworld");

        // Fresh untracked dir must survive sweep within grace period.
        let fresh_orphan = dir.path().join(UPLOADS_TMP_DIR).join("upl_fresh");
        std::fs::create_dir_all(&fresh_orphan).unwrap();
        assert_eq!(reg.sweep_home(dir.path()).await, 0);
        assert!(fresh_orphan.is_dir());

        // Even far in the future, draining upload dir stays protected until DrainGuard drops.
        let future = SystemTime::now() + Duration::from_secs(3600);
        assert_eq!(reg.sweep_home_at(dir.path(), future).await, 1);
        assert!(!fresh_orphan.exists());
        assert!(finished.dir.is_dir());

        // After moving into chat uploads without clobbering existing file, guard drops.
        let existing = rushdino_common::init::work_dir(dir.path())
            .join(CHAT_UPLOADS_DIR)
            .join("hello.txt");
        std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
        std::fs::write(&existing, b"original").unwrap();

        let placed = place_in_chat_uploads(dir.path(), finished.staged)
            .await
            .unwrap();
        assert_eq!(placed.len(), 1);
        assert_eq!(std::fs::read(&existing).unwrap(), b"original");
        assert_eq!(std::fs::read(&placed[0]).unwrap(), b"helloworld");
        drop(finished.drain);

        assert_eq!(reg.sweep_home_at(dir.path(), future).await, 1);
        assert!(!finished.dir.exists());
    }
}
