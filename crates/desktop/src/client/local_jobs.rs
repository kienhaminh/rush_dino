//! Device jobs are bounded by both the server lease and the desktop folder grant.
use super::{
    PageHost, local_disk, local_document, local_render, local_spaces, local_versions, local_video,
    text_part,
};
use crate::client::{ApiClient, ApiError};
use crate::models::{
    sheet::given,
    spaces::{FileKind, SavedBy, board_root},
};
use crate::web_page::{self, LookAt, PageSource, Seen};
use rushdino_local_client::tools::edit::{EditSpec, apply_edits};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

static RENDER_SEMAPHORE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
static LAST_RECEIPT_PRUNE: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(Mutex::default);
const RECEIPT_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const RENDER_RENEW_INTERVAL: Duration = Duration::from_secs(20);
const RENDER_LEASE_MAX_STALE: Duration = Duration::from_secs(95);
/// The most text one read sends; the server takes no more.
const MAX_READ_BYTES: usize = 32 * 1024;
/// What the formulas in the lines of a table give comes beside them. The server takes a little
/// more.
const MAX_VALUES_BYTES: usize = 16 * 1024;
/// A picture larger than this goes as JPEG, to fit the server's limit in base64.
const MAX_PICTURE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Job {
    #[serde(default = "check")]
    kind: String,
    id: String,
    path: String,
    local_id: String,
    size: u64,
    modified_at: String,
    lease_id: String,
    write: Option<TextWrite>,
    edit: Option<TextEdits>,
    retouch: Option<RetouchAsk>,
    #[serde(default)]
    request: Option<JobRequest>,
    /// The bot that asked.
    #[serde(default)]
    actor: String,
}
/// What a job asks of its file besides the path: which lines or page, the window to look at it
/// in, or which moments of a video.
#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub(super) struct JobRequest {
    offset: usize,
    limit: Option<usize>,
    /// The page of a PDF to look at, or the page, slide or sheet to read from, from 1.
    page: Option<u32>,
    width: u32,
    height: u32,
    top: u32,
    /// Seconds to show a frame of; without any, `frames` of them between `from` and `to`.
    pub(super) at: Vec<f64>,
    pub(super) frames: u32,
    pub(super) from: Option<f64>,
    pub(super) to: Option<f64>,
}
/// New amounts for some retouch tools, on one clip or on all.
#[derive(Deserialize, Clone)]
pub(super) struct RetouchAsk {
    pub(super) clip: Option<usize>,
    pub(super) levels: serde_json::Map<String, Value>,
}
#[derive(Deserialize, Clone)]
struct TextEdits {
    edits: Vec<EditSpec>,
}
#[derive(Deserialize, Clone)]
struct TextWrite {
    content: String,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct Claim {
    job: Option<Job>,
}

fn check() -> String {
    "check".into()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn prune_old_receipts() {
    {
        let mut last = LAST_RECEIPT_PRUNE.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|at| at.elapsed() < Duration::from_secs(60 * 60)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let dir = local_spaces::directory();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("create-")
            || name.starts_with("write-")
            || name.starts_with("render-")
            || name.starts_with("extract-"))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > RECEIPT_TTL)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn completed_entry(api: &ApiClient, space: &str, root: &Path, path: &str) -> Option<Value> {
    if local_spaces::is_canvas_child(path) {
        return None;
    }
    let (raw_id, size, modified_at, is_file) = local_disk::inspect_created(root, path).ok()?;
    let id = api.stable_id(space, &raw_id).unwrap_or(raw_id);
    let kind = local_disk::kind_of(path, !is_file);
    Some(json!({
        "id": id,
        "path": path,
        "kind": kind,
        "size": is_file.then_some(size),
        "modifiedAt": modified_at,
    }))
}

async fn space_root_async(api: &ApiClient, space: &str) -> Result<PathBuf, ApiError> {
    let (api, space) = (api.clone(), space.to_owned());
    tokio::task::spawn_blocking(move || api.local_space_root(&space))
        .await
        .map_err(|e| ApiError::new(e.to_string(), None, None))?
}

async fn local_access_async(api: &ApiClient, space: &str, token: &str) -> bool {
    let (api, space, token) = (api.clone(), space.to_owned(), token.to_owned());
    tokio::task::spawn_blocking(move || api.local_access(&space, &token))
        .await
        .unwrap_or(false)
}

async fn remove_receipt_async(path: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_file(path);
    })
    .await;
}

impl Job {
    // The server may lose the completion response and reissue the same job.
    // Record a pre-mutation intent journal first, then upgrade to a committed receipt
    // bound to the exact output inode/revision.
    fn receipt_path(&self, api: &ApiClient, space: &str) -> std::path::PathBuf {
        local_spaces::directory().join(format!(
            "{}-{}",
            self.kind,
            api.local_scope(&format!("{space}/{}", self.id))
        ))
    }
    fn create_once(&self, root: &Path, receipt: &Path) -> Result<String, String> {
        use crate::models::spaces::NewFileKind;
        if self.size != 0 || !self.modified_at.is_empty() {
            return Err("Invalid create revision".into());
        }
        let (kind, suffix) = match self.local_id.as_str() {
            "file" => (Some(NewFileKind::File), None),
            "doc" => (Some(NewFileKind::Doc), Some(".md")),
            "song" => (Some(NewFileKind::Song), Some(".song")),
            "video" => (Some(NewFileKind::Video), Some(".rdvideo")),
            "canvas" => (Some(NewFileKind::Canvas), Some(".canvas")),
            "slides" => (Some(NewFileKind::Slides), Some(".slides")),
            "svg_frame" => (Some(NewFileKind::SvgFrame), Some(".svg")),
            "folder" => (None, None),
            _ => return Err("Invalid create template".into()),
        };
        let leaf = self.path.rsplit('/').next().unwrap_or("");
        if let Some(suffix) = suffix
            && (!leaf.to_ascii_lowercase().ends_with(suffix) || leaf.len() <= suffix.len())
        {
            return Err("Invalid create extension".into());
        }
        let expects_file =
            kind.is_some_and(|k| !matches!(k, NewFileKind::Canvas | NewFileKind::Slides));
        let intent = json!({"phase":"intent","template":self.local_id,"path":self.path});
        let signature = |output| json!({"template":self.local_id,"path":self.path,"output":output});
        if let Ok(output) = local_disk::inspect_created(root, &self.path) {
            let saved = std::fs::read(receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if saved == Some(signature(output.clone())) {
                return Ok(self.path.clone());
            }
            if saved == Some(intent) && output.3 == expects_file {
                let _ = local_spaces::save(receipt, &signature(output));
                return Ok(self.path.clone());
            }
            return Err("Output already exists".into());
        }
        local_spaces::save(receipt, &intent).map_err(|e| e.message)?;
        let created = if let Some(kind) = kind {
            local_disk::create_file(root, &self.path, kind)
        } else {
            local_disk::create_folder(root, &self.path)
        };
        if let Err(e) = created {
            let _ = std::fs::remove_file(receipt);
            return Err(e);
        }
        let output = local_disk::inspect_created(root, &self.path)?;
        local_spaces::save(receipt, &signature(output)).map_err(|e| e.message)?;
        Ok(self.path.clone())
    }
    /// Makes, writes or edits the file, once however often the job is claimed.
    fn change_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        receipt: &Path,
    ) -> Result<String, String> {
        if self.local_id.starts_with("retouch:") {
            let ask = self
                .retouch
                .clone()
                .ok_or("The retouch to set did not arrive")?;
            return self.edit_once(api, space, root, receipt, |text| {
                local_video::retouched(text, ask)
            });
        }
        if self.local_id != "folder" && local_document::is_document(&self.path) {
            return Err("Text is not written over a PDF or an Office file".into());
        }
        if self.local_id.starts_with("write:") || self.local_id.starts_with("edit:") {
            if self.path.to_ascii_lowercase().ends_with(".rdvideo") {
                return Err("Video projects change only through their editor".into());
            }
            let most = local_disk::most_bytes(&self.path);
            return match (&self.write, &self.edit) {
                (Some(write), None) if write.content.len() as u64 <= most => {
                    self.write_once(api, space, root, receipt, write)
                }
                (None, Some(edit)) => self.edit_once(api, space, root, receipt, |text| {
                    apply_edits(text, &edit.edits, most as usize).map(|(after, _)| after)
                }),
                _ => Err("The text to save did not arrive".into()),
            };
        }
        self.create_once(root, receipt)
    }
    fn write_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        receipt: &Path,
        write: &TextWrite,
    ) -> Result<String, String> {
        let content_sha = sha256_hex(write.content.as_bytes());
        let intent = json!({
            "phase": "intent",
            "write": self.local_id,
            "path": self.path,
            "expected": write.revision,
            "sha256": content_sha,
        });
        let signature = |output| {
            json!({
                "write": self.local_id,
                "path": self.path,
                "expected": write.revision,
                "output": output,
                "sha256": content_sha,
            })
        };
        let saved = std::fs::read(receipt)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if let Ok(output) = local_disk::inspect_created(root, &self.path) {
            if saved == Some(signature(output.clone())) {
                return Ok(self.path.clone());
            }
            if saved == Some(intent.clone())
                && let Ok(existing) = local_disk::read(root, &self.path)
                && let Some(text) = existing.file.content
                && sha256_hex(text.as_bytes()) == content_sha
            {
                let _ = local_spaces::save(receipt, &signature(output));
                return Ok(self.path.clone());
            }
        }
        local_spaces::save(receipt, &intent).map_err(|e| e.message)?;
        let by = SavedBy::Bot(self.actor.clone());
        let mutated = local_versions::keeping(root, &self.path, &write.content, by, || {
            if write.revision.is_some() {
                api.save_with_aliases(
                    space,
                    root,
                    &self.path,
                    &write.content,
                    write.revision.as_deref(),
                )
                .map(|_| ())
            } else {
                local_disk::create_bytes(root, &self.path, &write.content).map(|_| ())
            }
        });
        if let Err(e) = mutated {
            let _ = std::fs::remove_file(receipt);
            return Err(e);
        }
        let output = local_disk::inspect_created(root, &self.path)?;
        local_spaces::save(receipt, &signature(output)).map_err(|e| e.message)?;
        Ok(self.path.clone())
    }
    /// Changes the text of the file as it is now. The receipt holds the text it was about to
    /// write, so a retry knows the change is in, whatever it looks for.
    fn edit_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        receipt: &Path,
        change: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<String, String> {
        let file = local_disk::read(root, &self.path)?.file;
        if file.truncated {
            return Err("The file is too large".into());
        }
        let text = file.content.ok_or("Not a UTF-8 text file")?;
        let saved = std::fs::read(receipt)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let intent = |after: &str| json!({"edit":self.local_id,"path":self.path,"sha256":sha256_hex(after.as_bytes())});
        if saved == Some(intent(&text)) {
            return Ok(self.path.clone());
        }
        let after = change(&text)?;
        local_spaces::save(receipt, &intent(&after)).map_err(|e| e.message)?;
        let by = SavedBy::Bot(self.actor.clone());
        local_versions::keeping(root, &self.path, &after, by, || {
            api.save_with_aliases(space, root, &self.path, &after, file.modified_at.as_deref())
        })
        .inspect_err(|_| {
            let _ = std::fs::remove_file(receipt);
        })?;
        Ok(self.path.clone())
    }
    /// The lines asked for, what the formulas in them give, and the revision they are of.
    fn read(&self, root: &Path) -> Result<(text_part::Part, Option<String>, String), String> {
        let ask = self.request.clone().unwrap_or_default();
        let before = local_disk::inspect(root, &self.path)?;
        let text = if local_document::is_document(&self.path) {
            local_document::text(root, &self.path)?
        } else {
            local_disk::read_for_bot(root, &self.path)?.into()
        };
        let after = local_disk::inspect(root, &self.path)?;
        if before != after {
            return Err("File changed during read".into());
        }
        let page = ask
            .page
            .map(|page| local_document::line_of_page(&text, page));
        // Lines count from the start of the file, so a bot that names the page again while it reads
        // on does not go back to the start of the page.
        let offset = ask.offset.max(page.transpose()?.unwrap_or(0));
        let part = text_part::part(&text, offset, ask.limit, MAX_READ_BYTES)?;
        let values = match FileKind::from_name(&self.path) {
            FileKind::Table => given::given(&text, part.from, part.to, MAX_VALUES_BYTES),
            _ => None,
        };
        Ok((part, values, after.2))
    }
    fn is_pdf(&self) -> bool {
        FileKind::from_name(&self.path) == FileKind::Pdf
    }
    /// Runs the page, or draws that of a PDF, and takes its picture, small enough to send.
    async fn look(&self, api: &ApiClient, space: &str, root: &Path) -> Result<Seen, String> {
        let ask = self.request.clone().unwrap_or_default();
        let (dir, path) = (root.to_owned(), self.path.clone());
        let at = LookAt::window(
            ask.width.clamp(240, 1920),
            ask.height.clamp(240, 1920),
            ask.top,
        );
        if self.is_pdf() {
            return tokio::task::spawn_blocking(move || {
                let window = (at.width, at.height, at.top);
                let number = ask.page.unwrap_or(1).max(1);
                let mut seen = local_document::look(&dir, &path, number, window)?;
                seen.picture = compact(&seen.picture, at.width)?;
                Ok(seen)
            })
            .await
            .map_err(|e| e.to_string())?;
        }
        let text = tokio::task::spawn_blocking(move || local_disk::read_for_bot(&dir, &path))
            .await
            .map_err(|e| e.to_string())??;
        let runtime = tokio::runtime::Handle::current();
        let root = root.to_owned();
        let page = PageHost::new(api.clone(), runtime, space, root, &self.path).for_bot();
        let mut seen = web_page::look(PageSource::page(page), text, at).await?;
        tokio::task::spawn_blocking(move || {
            seen.picture = compact(&seen.picture, at.width)?;
            Ok(seen)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    fn render_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        let path = format!(
            "Render-{}.mp4",
            uuid::Uuid::parse_str(&self.id).map_err(|_| "Bad job ID")?
        );
        self.publish_once(api, space, root, path, |_| {
            local_render::render(root, &self.path, &self.id, cancel).map(|_| ())
        })
    }
    /// Saves the sound of a video beside it.
    fn extract_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        let path = rushdino_video::sound_path(&self.path);
        self.publish_once(api, space, root, path, |path| {
            local_video::extract(root, &self.path, path, cancel)
        })
    }
    /// Makes the file at `path` out of this job's own, once however often the job is claimed.
    fn publish_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        path: String,
        make: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        let receipt = self.receipt_path(api, space);
        let intent = json!({
            "phase": "intent",
            "project": self.local_id,
            "modified": self.modified_at,
            "size": self.size,
            "path": path,
        });
        let signature = |output| {
            json!({
                "project": self.local_id,
                "modified": self.modified_at,
                "size": self.size,
                "output": output,
            })
        };
        if let Ok(output) = local_disk::inspect(root, &path) {
            let saved = std::fs::read(&receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if saved == Some(signature(output.clone())) {
                return Ok(path);
            }
            if saved == Some(intent.clone()) {
                let _ = local_spaces::save(&receipt, &signature(output));
                return Ok(path);
            }
            return Err(format!("{path} already exists"));
        }
        local_spaces::save(&receipt, &intent).map_err(|e| e.message)?;
        if let Err(e) = make(&path) {
            let _ = std::fs::remove_file(&receipt);
            return Err(e);
        }
        let output = local_disk::inspect(root, &path)?;
        local_spaces::save(&receipt, &signature(output)).map_err(|e| e.message)?;
        Ok(path)
    }
    fn matches(&self, api: &ApiClient, space: &str, root: &Path) -> bool {
        if self.local_id == "canvas-child" {
            let Some(canvas) = board_root(&self.path) else {
                return false;
            };
            if canvas == self.path {
                return false;
            }
            return local_disk::inspect_created(root, canvas)
                .is_ok_and(|(_, _, _, is_file)| !is_file)
                && local_disk::inspect(root, &self.path).is_ok();
        }
        local_disk::inspect(root, &self.path).is_ok_and(|(id, size, time)| {
            size == self.size
                && time == self.modified_at
                && api
                    .stable_id(space, &id)
                    .is_ok_and(|id| id == self.local_id)
        })
    }
}

/// A page's picture at most `width` pixels wide, as PNG or, when that is too large, as JPEG.
fn compact(picture: &[u8], width: u32) -> Result<Vec<u8>, String> {
    let failed = |e: image::ImageError| format!("The page's picture could not be read: {e}");
    let mut picture = image::load_from_memory(picture).map_err(failed)?;
    if picture.width() > width {
        picture = picture.resize(width, u32::MAX, image::imageops::FilterType::Triangle);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(failed)?;
    if out.get_ref().len() > MAX_PICTURE_BYTES {
        out = std::io::Cursor::new(Vec::new());
        picture
            .to_rgb8()
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .map_err(failed)?;
    }
    Ok(out.into_inner())
}

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn job_matches(
    api: &ApiClient,
    space: &str,
    root: &Path,
    job: &Job,
) -> Result<bool, ApiError> {
    let (api, space, root, job) = (api.clone(), space.to_owned(), root.to_owned(), job.clone());
    tokio::task::spawn_blocking(move || {
        // A canvas keeps no list of its frames until someone moves one or a bot asks.
        if job.kind == "read"
            && local_spaces::is_canvas_child(&job.path)
            && let Err(error) = local_disk::complete_index(&root, &job.path)
        {
            log::warn!("the canvas index could not be completed: {error}");
        }
        job.matches(&api, &space, &root)
    })
    .await
    .map_err(|e| ApiError::new(e.to_string(), None, None))
}

impl ApiClient {
    pub async fn cancel_local_check(&self, id: &str, job: &str) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/local-jobs", Self::path_segment(id)),
            Some(&json!({"action":"cancel","jobId":job})),
        )
        .await
    }

    pub(super) async fn poll_local_jobs(&self, space: &str, token: &str) -> Result<(), ApiError> {
        let _ = tokio::task::spawn_blocking(prune_old_receipts).await;
        let root = space_root_async(self, space).await?;
        let route = format!("/api/spaces/{}/local-jobs", Self::path_segment(space));
        let revoked = self.cancellation(space);
        for _ in 0..16 {
            if revoked.load(Ordering::Acquire) {
                break;
            }
            if !local_access_async(self, space, token).await {
                break;
            }
            let request = json!({"action":"claim","token":token,"botAccess":true,"supportsCreate":true,"supportsLook":true,"supportsVideo":true});
            let claim: Claim = self.post_json(&route, Some(&request)).await?;
            let Some(job) = claim.job else { break };
            if !local_access_async(self, space, token).await {
                break;
            }
            if revoked.load(Ordering::Acquire) || space_root_async(self, space).await? != root {
                break;
            }
            let lease =
                json!({"action":"renew","token":token,"jobId":job.id,"leaseId":job.lease_id});
            let mut read_rev: Option<String> = None;
            let mut inline_entry: Option<Value> = None;
            // What else the bot is told, by the completion's field.
            let mut more = serde_json::Map::new();
            let mut receipt = if job.kind == "create" {
                // A successful renewal establishes that this job is still authorized before disk mutation.
                match self.post_json::<Value>(&route, Some(&lease)).await {
                    Ok(_) => {}
                    Err(e) if e.status_code == Some(409) => continue,
                    Err(e) => return Err(e),
                }
                if revoked.load(Ordering::Acquire)
                    || !local_access_async(self, space, token).await
                    || space_root_async(self, space).await? != root
                {
                    break;
                }
                let receipt_path = job.receipt_path(self, space);
                let (task, api, id, tok, expected, cancel) = (
                    job.clone(),
                    self.clone(),
                    space.to_owned(),
                    token.to_owned(),
                    root.clone(),
                    revoked.clone(),
                );
                let res = match self
                    .disk_inner(space, true, false, move |current| {
                        if cancel.load(Ordering::Acquire)
                            || current != expected
                            || !api.local_access(&id, &tok)
                        {
                            return Err("Local access changed".into());
                        }
                        let path = task.change_once(&api, &id, current, &receipt_path)?;
                        let entry = completed_entry(&api, &id, current, &path);
                        Ok((path, entry))
                    })
                    .await
                {
                    Ok((path, entry)) => {
                        inline_entry = entry;
                        path
                    }
                    Err(e) => {
                        more.insert("reason".into(), json!(e.message));
                        "failed".into()
                    }
                };
                if res != "failed" {
                    self.refresh_local(space);
                    self.local_coordinator().emit_file_mutated(space, &res);
                    self.local_coordinator().emit_catalog_changed(space);
                }
                res
            } else if !job_matches(self, space, &root, &job).await? {
                let (dir, path) = (root.clone(), job.path.clone());
                let exists =
                    tokio::task::spawn_blocking(move || local_disk::inspect(&dir, &path).is_ok())
                        .await
                        .unwrap_or(false);
                if exists {
                    "changed".to_owned()
                } else {
                    "unavailable".to_owned()
                }
            } else {
                match job.kind.as_str() {
                    "check" => "available".to_string(),
                    "read" => {
                        let (dir, task) = (root.clone(), job.clone());
                        match tokio::task::spawn_blocking(move || task.read(&dir))
                            .await
                            .map_err(|e| e.to_string())
                            .flatten()
                        {
                            Ok((part, values, rev)) => {
                                read_rev = Some(rev);
                                if let Some(values) = values {
                                    more.insert("values".into(), json!(values));
                                }
                                more.insert(
                                    "lines".into(),
                                    json!({"from":part.from,"to":part.to,"total":part.total}),
                                );
                                format!("text:{}", part.text)
                            }
                            Err(why) => {
                                more.insert("reason".into(), json!(why));
                                "failed".into()
                            }
                        }
                    }
                    "look" if !web_page::RUNS && !job.is_pdf() => "unsupported".to_owned(),
                    "look" => match job.look(self, space, &root).await {
                        Ok(seen) => {
                            use base64::Engine as _;
                            let picture =
                                base64::engine::general_purpose::STANDARD.encode(&seen.picture);
                            more.insert(
                                "look".into(),
                                json!({"picture":picture,"pageHeight":seen.page_height,"problems":seen.problems}),
                            );
                            "seen".to_owned()
                        }
                        Err(why) => {
                            more.insert("reason".into(), json!(why));
                            "failed".to_owned()
                        }
                    },
                    "frames" | "sound" => {
                        let (task, dir) = (job.clone(), root.clone());
                        let seen = local_video::bounded(revoked.clone(), move |cancel| {
                            let ask = task.request.unwrap_or_default();
                            match task.kind.as_str() {
                                "frames" => local_video::look(&dir, &task.path, &ask, cancel)
                                    .map(|film| ("film", film, "seen")),
                                _ => local_video::hear(&dir, &task.path, &ask, cancel)
                                    .map(|sound| ("sound", sound, "heard")),
                            }
                        })
                        .await;
                        match seen {
                            Ok((field, brought, receipt)) => {
                                more.insert(field.into(), brought);
                                receipt.to_owned()
                            }
                            Err(why) => {
                                more.insert("reason".into(), json!(why));
                                "failed".to_owned()
                            }
                        }
                    }
                    "extract" => {
                        // Still wanted, or nothing is saved.
                        match self.post_json::<Value>(&route, Some(&lease)).await {
                            Ok(_) => {}
                            Err(e) if e.status_code == Some(409) => continue,
                            Err(e) => return Err(e),
                        }
                        let (task, api, id, dir) =
                            (job.clone(), self.clone(), space.to_owned(), root.clone());
                        let saved = local_video::bounded(revoked.clone(), move |cancel| {
                            let path = task.extract_once(&api, &id, &dir, cancel)?;
                            let entry = completed_entry(&api, &id, &dir, &path);
                            Ok((path, entry))
                        })
                        .await;
                        match saved {
                            Ok((path, entry)) => {
                                inline_entry = entry;
                                self.refresh_local(space);
                                self.local_coordinator().emit_file_mutated(space, &path);
                                self.local_coordinator().emit_catalog_changed(space);
                                path
                            }
                            Err(why) => {
                                more.insert("reason".into(), json!(why));
                                "failed".to_owned()
                            }
                        }
                    }
                    "render" => {
                        let stop = CancelOnDrop(Arc::default());
                        self.track_render(space, &stop.0);
                        if revoked.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        let (api, id, tok, dir, route, task, lease, revoked) = (
                            self.clone(),
                            space.to_owned(),
                            token.to_owned(),
                            root.clone(),
                            route.clone(),
                            job.clone(),
                            lease.clone(),
                            revoked.clone(),
                        );
                        tokio::spawn(async move {
                            let mut renew = tokio::time::interval(RENDER_RENEW_INTERVAL);
                            renew.tick().await;
                            let mut last_ok = Instant::now();
                            // Serialize ffmpeg renders across jobs while keeping the lease alive.
                            let _permit = loop {
                                tokio::select! {
                                    permit = RENDER_SEMAPHORE.acquire() => match permit {
                                        Ok(p) => break p,
                                        Err(_) => return,
                                    },
                                    _ = renew.tick() => {
                                        if revoked.load(Ordering::Acquire)
                                            || !local_access_async(&api, &id, &tok).await
                                        {
                                            return;
                                        }
                                        match api.post_json::<Value>(&route, Some(&lease)).await {
                                            Ok(_) => last_ok = Instant::now(),
                                            Err(e) if matches!(e.status_code, Some(403 | 409)) => {
                                                return;
                                            }
                                            Err(e) => {
                                                log::warn!("queued render lease renewal failed: {e}");
                                                if last_ok.elapsed() > RENDER_LEASE_MAX_STALE {
                                                    return;
                                                }
                                            }
                                        }
                                    }
                                }
                            };
                            if revoked.load(Ordering::Acquire)
                                || !local_access_async(&api, &id, &tok).await
                            {
                                return;
                            }
                            let (result, entry) = if !job_matches(&api, &id, &dir, &task)
                                .await
                                .unwrap_or(false)
                            {
                                ("changed".to_owned(), None)
                            } else {
                                let cancel = stop.0.clone();
                                let (render_api, render_space, render_dir, render_job) =
                                    (api.clone(), id.clone(), dir.clone(), task.clone());
                                let mut work = tokio::task::spawn_blocking(move || {
                                    let path = render_job.render_once(
                                        &render_api,
                                        &render_space,
                                        &render_dir,
                                        &cancel,
                                    )?;
                                    let entry = completed_entry(
                                        &render_api,
                                        &render_space,
                                        &render_dir,
                                        &path,
                                    );
                                    Ok::<_, String>((path, entry))
                                });
                                let outcome = loop {
                                    tokio::select! {
                                        outcome = &mut work => break outcome,
                                        _ = renew.tick() => {
                                            if revoked.load(Ordering::Acquire)
                                                || !local_access_async(&api, &id, &tok).await
                                            {
                                                return;
                                            }
                                            match api.post_json::<Value>(&route, Some(&lease)).await {
                                                Ok(_) => last_ok = Instant::now(),
                                                Err(e) if matches!(e.status_code, Some(403 | 409)) => {
                                                    return;
                                                }
                                                Err(e) => {
                                                    log::warn!("render job lease renewal failed: {e}");
                                                    if last_ok.elapsed() > RENDER_LEASE_MAX_STALE {
                                                        return;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                };
                                match outcome {
                                    Ok(Ok((path, entry))) => {
                                        api.refresh_local(&id);
                                        api.local_coordinator().emit_file_mutated(&id, &path);
                                        api.local_coordinator().emit_catalog_changed(&id);
                                        (path, entry)
                                    }
                                    _ => {
                                        let res = if job_matches(&api, &id, &dir, &task)
                                            .await
                                            .unwrap_or(false)
                                        {
                                            "failed"
                                        } else {
                                            "changed"
                                        };
                                        (res.to_owned(), None)
                                    }
                                }
                            };
                            drop(stop);
                            if revoked.load(Ordering::Acquire)
                                || !local_access_async(&api, &id, &tok).await
                            {
                                return;
                            }
                            let mut completion = lease;
                            completion["action"] = json!("complete");
                            completion["result"] = json!(result);
                            if let Some(entry) = entry {
                                completion["entry"] = entry;
                            }
                            match api.post_json::<Value>(&route, Some(&completion)).await {
                                Ok(_) => {
                                    remove_receipt_async(task.receipt_path(&api, &id)).await;
                                }
                                Err(e) if e.status_code == Some(409) => {}
                                Err(e) => log::warn!("render job completion failed: {e}"),
                            }
                        });
                        continue;
                    }
                    _ => break,
                }
            };
            if matches!(job.kind.as_str(), "read" | "look" | "frames" | "sound") {
                if revoked.load(Ordering::Acquire) || !local_access_async(self, space, token).await
                {
                    break;
                }
                if !job_matches(self, space, &root, &job).await? {
                    receipt = "changed".into();
                    read_rev = None;
                    more.clear();
                }
                // Revalidate cancellation before transmitting any text.
                match self.post_json::<Value>(&route, Some(&lease)).await {
                    Ok(_) => {}
                    Err(e) if e.status_code == Some(409) => continue,
                    Err(e) => return Err(e),
                }
                if revoked.load(Ordering::Acquire) || !local_access_async(self, space, token).await
                {
                    break;
                }
            }
            let mut completion = lease;
            completion["action"] = json!("complete");
            completion["result"] = json!(receipt);
            for (field, said) in more {
                completion[field] = said;
            }
            if let Some(entry) = inline_entry {
                completion["entry"] = entry;
            }
            if job.kind == "read"
                && let Some(rev) = read_rev
                && receipt.starts_with("text:")
            {
                completion["modifiedAt"] = json!(rev);
            }
            match self.post_json::<Value>(&route, Some(&completion)).await {
                Ok(_) => {
                    if matches!(job.kind.as_str(), "render" | "create" | "extract") {
                        remove_receipt_async(job.receipt_path(self, space)).await;
                    }
                }
                Err(e) if e.status_code == Some(409) => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_job(path: &str, template: &str) -> Job {
        Job {
            kind: "create".into(),
            id: uuid::Uuid::new_v4().to_string(),
            path: path.into(),
            local_id: template.into(),
            size: 0,
            modified_at: String::new(),
            lease_id: "lease".into(),
            write: None,
            edit: None,
            retouch: None,
            request: None,
            actor: "mira".into(),
        }
    }

    #[test]
    fn create_templates_are_exclusive_and_retries_require_receipt() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        std::fs::create_dir(root.path().join("nested")).unwrap();
        for (template, path) in [
            ("song", "nested/Test.song"),
            ("video", "Test.rdvideo"),
            ("canvas", "Test.canvas"),
            ("svg_frame", "Test.svg"),
            ("folder", "Folder"),
        ] {
            let job = create_job(path, template);
            let receipt = local_spaces::directory().join(format!("test-{}", job.id));
            assert_eq!(job.create_once(&root_path, &receipt).unwrap(), path);
            assert_eq!(job.create_once(&root_path, &receipt).unwrap(), path);
            if template == "song" {
                std::fs::write(root.path().join("nested/Test.song"), "owner edit").unwrap();
                assert!(job.create_once(&root_path, &receipt).is_err());
                assert_eq!(
                    std::fs::read_to_string(root.path().join("nested/Test.song")).unwrap(),
                    "owner edit"
                );
            }
            std::fs::remove_file(&receipt).unwrap();
            assert!(job.create_once(&root_path, &receipt).is_err());
        }
    }

    #[test]
    fn create_rejects_invalid_paths_templates_and_revisions() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let receipt = local_spaces::directory().join("unused-create-test");
        for (path, template) in [
            ("../escape.song", "song"),
            (".hidden.song", "song"),
            ("missing/Test.song", "song"),
            ("Test.txt", "song"),
            ("Test.song", "unknown"),
            ("", "folder"),
        ] {
            assert!(
                create_job(path, template)
                    .create_once(&root_path, &receipt)
                    .is_err(),
                "{path}"
            );
        }
        let mut job = create_job("Test.song", "song");
        job.size = 1;
        assert!(job.create_once(&root_path, &receipt).is_err());
        assert!(!root.path().join("Test.song").exists());
    }

    #[tokio::test]
    async fn an_edit_changes_its_passage_once_and_a_miss_says_why() {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"54".repeat(32)).unwrap();
        let space = api.personal_space().await.unwrap().id;
        let root = api.local_space_root(&space).unwrap();
        std::fs::write(root.join("plan.html"), "<h1>Plan</h1>\n<p>one</p>").unwrap();
        // As the server sends it.
        let job = |old: &str, new: &str| {
            let edits = json!([{"old_text":old,"new_text":new}]);
            serde_json::from_value::<Job>(json!({
                "kind":"create","id":uuid::Uuid::new_v4(),"path":"plan.html","localId":"edit:sha",
                "size":0,"modifiedAt":"","leaseId":"lease","edit":{"edits":edits},"actor":"mira"
            }))
            .unwrap()
        };
        let run = |job: &Job| {
            let receipt = job.receipt_path(&api, &space);
            job.change_once(&api, &space, &root, &receipt)
        };
        let text = || std::fs::read_to_string(root.join("plan.html")).unwrap();

        // The new text holds the old one, so doing it twice would show.
        let edit = job("one", "one, two");
        assert_eq!(run(&edit).unwrap(), "plan.html");
        assert_eq!(run(&edit).unwrap(), "plan.html");
        assert_eq!(text(), "<h1>Plan</h1>\n<p>one, two</p>");

        let why = run(&job("three", "four")).unwrap_err();
        assert!(why.contains("three") || why.contains("not found"), "{why}");
        assert_eq!(text(), "<h1>Plan</h1>\n<p>one, two</p>");

        let versions = api.space_versions(&space, "plan.html").await.unwrap();
        let by: Vec<_> = versions.iter().map(|version| version.by.clone()).collect();
        assert_eq!(by, [SavedBy::Bot("mira".into()), SavedBy::Elsewhere]);
        let first = api
            .space_version_text(&space, "plan.html", &versions[1].id)
            .await
            .unwrap();
        assert_eq!(first, "<h1>Plan</h1>\n<p>one</p>");
    }

    #[tokio::test]
    async fn a_retouch_is_saved_once_and_text_edits_stay_out_of_a_project() {
        let api = ApiClient::new("http://127.0.0.1:1", &"57".repeat(32)).unwrap();
        let space = api.personal_space().await.unwrap().id;
        let root = api.local_space_root(&space).unwrap();
        let mut project = rushdino_video::Project::new("Cut");
        project
            .apply(rushdino_video::Edit::Append {
                path: "talk.mp4".into(),
                duration_us: 4_000_000,
            })
            .unwrap();
        let file = root.join("cut.rdvideo");
        std::fs::write(&file, serde_json::to_string(&project).unwrap()).unwrap();
        let job = |sort: &str, more: Value| {
            let mut job = json!({
                "kind":"create","id":uuid::Uuid::new_v4(),"path":"cut.rdvideo",
                "localId":format!("{sort}:sha"),"size":0,"modifiedAt":"","leaseId":"lease",
                "actor":"mira"
            });
            job[sort] = more;
            serde_json::from_value::<Job>(job).unwrap()
        };
        let run = |job: &Job| {
            let receipt = job.receipt_path(&api, &space);
            job.change_once(&api, &space, &root, &receipt)
        };
        let set = job("retouch", json!({"clip":0,"levels":{"smooth":40.0}}));
        assert_eq!(run(&set).unwrap(), "cut.rdvideo");
        assert_eq!(run(&set).unwrap(), "cut.rdvideo");
        let saved =
            rushdino_video::Project::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved.clips[0].retouch.smooth, 40.0);

        // The clip is checked again here.
        assert!(run(&job("retouch", json!({"clip":4,"levels":{"smooth":40.0}}))).is_err());
        let edits = json!({"edits":[{"old_text":"Cut","new_text":"Other"}]});
        assert!(run(&job("edit", edits)).is_err());
    }

    // Failure cases: a long contract is read from its start whichever page was asked for, or a
    // bot that has read it saves text over it.
    #[test]
    fn a_document_is_read_from_a_page_and_never_written() {
        let api = ApiClient::new("http://127.0.0.1:1", &"58".repeat(32)).unwrap();
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let slide = |text: &str| {
            format!(
                "<p:sld xmlns:p=\"p\" xmlns:a=\"a\"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"
            )
        };
        let deck = rushdino_documents::office(&[
            ("ppt/slides/slide1.xml", &slide("One")),
            ("ppt/slides/slide2.xml", &slide("Two")),
        ]);
        std::fs::write(root.join("deck.pptx"), &deck).unwrap();
        // As the server sends it.
        let job = |more: Value| {
            let mut job = json!({
                "kind":"read","id":uuid::Uuid::new_v4(),"path":"deck.pptx","localId":"write:sha",
                "size":0,"modifiedAt":"","leaseId":"lease","actor":"mira"
            });
            job.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            serde_json::from_value::<Job>(job).unwrap()
        };
        let (whole, _, _) = job(json!({})).read(&root).unwrap();
        assert_eq!(
            whole.text,
            "--- Slide 1 of 2 ---\nOne\n\n--- Slide 2 of 2 ---\nTwo"
        );
        for (offset, text, from) in [(0, "--- Slide 2 of 2 ---\nTwo", 4), (4, "Two", 5)] {
            let ask = json!({"offset":offset,"limit":null,"page":2});
            let (part, _, _) = job(json!({ "request": ask })).read(&root).unwrap();
            assert_eq!((part.text.as_str(), part.from, part.total), (text, from, 5));
        }
        let past = job(json!({"request":{"page":3}})).read(&root).unwrap_err();
        assert!(past.contains("2 pages"));

        let write = json!({"content":"new","revision":"rev"});
        let edit = json!({"edits":[{"old_text":"One","new_text":"1"}]});
        for change in [json!({ "write": write }), json!({ "edit": edit })] {
            let job = job(change);
            let receipt = job.receipt_path(&api, "s");
            let why = job.change_once(&api, "s", &root, &receipt).unwrap_err();
            assert!(why.contains("not written over"), "{why}");
        }
        assert_eq!(std::fs::read(root.join("deck.pptx")).unwrap(), deck);
    }

    #[test]
    fn a_picture_is_sent_as_wide_as_the_window_that_was_asked_for() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(800, 400, |x, y| image::Rgb([x as u8, y as u8, 0]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let sent = compact(png.get_ref(), 400).unwrap();
        let sent = image::load_from_memory(&sent).unwrap();
        assert_eq!((sent.width(), sent.height()), (400, 200));
        assert!(compact(b"not a picture", 400).is_err());
    }

    #[test]
    fn canvas_child_matches_only_valid_files_inside_canvas_dir() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        std::fs::create_dir(root_path.join("Deck.canvas")).unwrap();
        std::fs::write(root_path.join("Deck.canvas/Home.svg"), "<svg/>").unwrap();
        std::fs::write(root_path.join("Fake.canvas"), "file not dir").unwrap();
        let api = ApiClient::new("http://127.0.0.1:1", &"51".repeat(32)).unwrap();
        let ok_job = Job {
            kind: "read".into(),
            id: uuid::Uuid::new_v4().to_string(),
            path: "Deck.canvas/Home.svg".into(),
            local_id: "canvas-child".into(),
            size: 0,
            modified_at: String::new(),
            lease_id: "lease".into(),
            write: None,
            edit: None,
            retouch: None,
            request: None,
            actor: "mira".into(),
        };
        assert!(ok_job.matches(&api, "s", &root_path));
        let mut missing = ok_job.clone();
        missing.path = "Deck.canvas/Missing.svg".into();
        assert!(!missing.matches(&api, "s", &root_path));
        let mut on_root = ok_job.clone();
        on_root.path = "Deck.canvas".into();
        assert!(!on_root.matches(&api, "s", &root_path));
        let mut fake = ok_job;
        fake.path = "Fake.canvas/Home.svg".into();
        assert!(!fake.matches(&api, "s", &root_path));
    }

    #[tokio::test]
    async fn write_job_receipt_makes_retry_idempotent_and_syncs_before_complete() {
        use axum::{Json, Router, extract::State, routing::post};
        use std::sync::Mutex;
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let job_id = uuid::Uuid::new_v4().to_string();
        let claims = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Router::new()
            .route(
                "/api/spaces/s/local",
                post(|State(events): State<Arc<Mutex<Vec<Value>>>>, Json(req): Json<Value>| async move {
                    events.lock().unwrap().push(req);
                    Json(json!({"ok":true}))
                }),
            )
            .route(
                "/api/spaces/s/local-jobs",
                post({
                    let job_id = job_id.clone();
                    let claims = claims.clone();
                    move |State(events): State<Arc<Mutex<Vec<Value>>>>, Json(req): Json<Value>| {
                        let job_id = job_id.clone();
                        let claims = claims.clone();
                        async move {
                            events.lock().unwrap().push(req.clone());
                            if req["action"] == "claim" {
                                let n = claims.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                if n < 2 {
                                    return Json(json!({
                                        "job": {
                                            "kind": "create",
                                            "id": job_id,
                                            "leaseId": "lease",
                                            "path": "retry.md",
                                            "localId": "write:retry",
                                            "size": 0,
                                            "modifiedAt": "",
                                            "write": {"content": "hello"}
                                        }
                                    }));
                                }
                                return Json(json!({"job": null}));
                            }
                            if req["action"] == "complete" {
                                let completes = events
                                    .lock()
                                    .unwrap()
                                    .iter()
                                    .filter(|e| e["action"] == "complete")
                                    .count();
                                if completes == 1 {
                                    return Json(json!({"ok":true}));
                                }
                            }
                            Json(json!({"ok":true}))
                        }
                    }
                }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"52".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("write-retry")
            .tempdir()
            .unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let job = Job {
            kind: "create".into(),
            id: job_id.clone(),
            path: "retry.md".into(),
            local_id: "write:retry".into(),
            size: 0,
            modified_at: String::new(),
            lease_id: "lease".into(),
            write: Some(TextWrite {
                content: "hello".into(),
                revision: None,
            }),
            edit: None,
            retouch: None,
            request: None,
            actor: "mira".into(),
        };
        let receipt = job.receipt_path(&api, "s");
        let w = job.write.as_ref().unwrap();
        assert_eq!(
            job.write_once(&api, "s", &root_path, &receipt, w).unwrap(),
            "retry.md"
        );
        // Retry with the same job ID succeeds without failing as "already exists".
        assert_eq!(
            job.write_once(&api, "s", &root_path, &receipt, w).unwrap(),
            "retry.md"
        );
        // If the user edits the file afterwards, retry refuses to report stale success.
        std::fs::write(root_path.join("retry.md"), "user edit").unwrap();
        assert!(job.write_once(&api, "s", &root_path, &receipt, w).is_err());
        let _ = std::fs::remove_file(&receipt);

        // Verify inline entry is attached on complete without a full-tree sync before complete.
        claims.store(1, std::sync::atomic::Ordering::SeqCst);
        std::fs::remove_file(root_path.join("retry.md")).unwrap();
        events.lock().unwrap().clear();
        api.poll_local_jobs(
            "s",
            &api.local_space_root("s")
                .map(|_| {
                    std::fs::read(local_spaces::directory().join(api.local_scope("s")))
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                        .and_then(|v| v["token"].as_str().map(str::to_owned))
                        .unwrap()
                })
                .unwrap(),
        )
        .await
        .unwrap();
        let all = events.lock().unwrap();
        assert!(
            !all.iter().any(|e| e["action"] == "sync"),
            "write completion should use inline entry instead of full-tree sync"
        );
        let renew_count = all.iter().filter(|e| e["action"] == "renew").count();
        assert_eq!(
            renew_count, 1,
            "should not send redundant 2nd renew on write"
        );
        let complete = all.iter().find(|e| e["action"] == "complete").unwrap();
        assert_eq!(complete["result"], "retry.md");
        assert_eq!(complete["entry"]["path"], "retry.md");
        assert_eq!(complete["entry"]["kind"], "doc");
        assert_eq!(complete["entry"]["size"], 5);
        assert!(complete["entry"]["id"].as_str().is_some());
        assert!(complete["entry"]["modifiedAt"].as_str().is_some());
        assert!(complete["entry"].get("childCount").is_none());
        server.abort();
    }

    #[test]
    fn intent_journal_recovers_crash_before_final_receipt() {
        let root = tempfile::Builder::new()
            .prefix("intent-recover")
            .tempdir()
            .unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let api = ApiClient::new("http://127.0.0.1:1", &"54".repeat(32)).unwrap();
        let job = create_job("recovered.md", "doc");
        let receipt = job.receipt_path(&api, "s");
        local_disk::create_file(
            &root_path,
            "recovered.md",
            crate::models::spaces::NewFileKind::Doc,
        )
        .unwrap();
        // Simulate crash after disk mutation but before final receipt write.
        let intent = json!({"phase":"intent","template":"doc","path":"recovered.md"});
        local_spaces::save(&receipt, &intent).unwrap();
        assert_eq!(
            job.create_once(&root_path, &receipt).unwrap(),
            "recovered.md"
        );
        let saved: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert!(saved.get("output").is_some(), "receipt should be upgraded");
        let _ = std::fs::remove_file(&receipt);

        // Same recovery path for write_once verifying content SHA-256.
        let wjob = Job {
            kind: "create".into(),
            id: uuid::Uuid::new_v4().to_string(),
            path: "note.md".into(),
            local_id: "write:note".into(),
            size: 0,
            modified_at: String::new(),
            lease_id: "lease".into(),
            write: Some(TextWrite {
                content: "expected body".into(),
                revision: None,
            }),
            edit: None,
            retouch: None,
            request: None,
            actor: "mira".into(),
        };
        let wreceipt = wjob.receipt_path(&api, "s");
        local_disk::create_bytes(&root_path, "note.md", "expected body").unwrap();
        let wintent = json!({
            "phase": "intent",
            "write": "write:note",
            "path": "note.md",
            "expected": Value::Null,
            "sha256": sha256_hex(b"expected body"),
        });
        local_spaces::save(&wreceipt, &wintent).unwrap();
        assert_eq!(
            wjob.write_once(
                &api,
                "s",
                &root_path,
                &wreceipt,
                wjob.write.as_ref().unwrap()
            )
            .unwrap(),
            "note.md"
        );
        let _ = std::fs::remove_file(&wreceipt);
    }

    #[tokio::test]
    async fn poll_local_jobs_continues_past_409_renew_and_includes_read_modified_at() {
        use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
        use std::sync::Mutex;
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let claims = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let root = tempfile::Builder::new()
            .prefix("jobs-409")
            .tempdir()
            .unwrap();
        std::fs::write(root.path().join("doc.md"), "hello bot").unwrap();
        let app = Router::new()
            .route("/api/spaces/s/local", post(|State(events): State<Arc<Mutex<Vec<Value>>>>, Json(req): Json<Value>| async move {
                events.lock().unwrap().push(req);
                Json(json!({"ok":true}))
            }))
            .route(
                "/api/spaces/s/local-jobs",
                post({
                    let claims = claims.clone();
                    move |State(events): State<Arc<Mutex<Vec<Value>>>>, Json(req): Json<Value>| {
                        let claims = claims.clone();
                        async move {
                            events.lock().unwrap().push(req.clone());
                            if req["action"] == "claim" {
                                let n = claims.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                let doc = events
                                    .lock()
                                    .unwrap()
                                    .iter()
                                    .find(|e| e["action"] == "link")
                                    .unwrap()["entries"][0]
                                    .clone();
                                if n == 0 {
                                    return (
                                        StatusCode::OK,
                                        Json(json!({
                                            "job": {
                                                "kind": "create",
                                                "id": uuid::Uuid::new_v4(),
                                                "leaseId": "stale-lease",
                                                "path": "skip.md",
                                                "localId": "doc",
                                                "size": 0,
                                                "modifiedAt": ""
                                            }
                                        })),
                                    );
                                }
                                if n == 1 {
                                    return (
                                        StatusCode::OK,
                                        Json(json!({
                                            "job": {
                                                "kind": "read",
                                                "id": uuid::Uuid::new_v4(),
                                                "leaseId": "good-lease",
                                                "path": doc["path"],
                                                "localId": doc["id"],
                                                "size": doc["size"],
                                                "modifiedAt": doc["modifiedAt"]
                                            }
                                        })),
                                    );
                                }
                                return (StatusCode::OK, Json(json!({"job": null})));
                            }
                            if req["action"] == "renew" && req["leaseId"] == "stale-lease" {
                                return (
                                    StatusCode::CONFLICT,
                                    Json(json!({"error": "cancelled"})),
                                );
                            }
                            (StatusCode::OK, Json(json!({"ok":true})))
                        }
                    }
                }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"53".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        api.link_local_space("s", root.path()).await.unwrap();
        let token = std::fs::read(local_spaces::directory().join(api.local_scope("s")))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["token"].as_str().map(str::to_owned))
            .unwrap();
        api.poll_local_jobs("s", &token).await.unwrap();
        let all = events.lock().unwrap();
        let doc_rev =
            all.iter().find(|e| e["action"] == "link").unwrap()["entries"][0]["modifiedAt"].clone();
        let complete = all.iter().find(|e| e["action"] == "complete").unwrap();
        assert_eq!(complete["result"], "text:hello bot");
        assert_eq!(complete["modifiedAt"], doc_rev);
        server.abort();
    }
}
