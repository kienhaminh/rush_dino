//! Durable requests to the linked device, scoped to the grant and requesting conversation.
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

mod video;
use video::Scan;
pub(crate) use video::{CutAspect, Segment};

// Never bind file bodies to SQLite (including the WAL). A restart or expiry
// loses the payload, so the desktop must fail closed on an absent write.
struct CachedPayload {
    inserted_at: Instant,
    last_used: Instant,
    bytes: usize,
    value: Value,
}

#[derive(Default)]
struct PayloadCache {
    entries: HashMap<String, CachedPayload>,
    total_bytes: usize,
}

impl PayloadCache {
    fn prune_expired(&mut self) {
        let mut removed_bytes = 0usize;
        self.entries.retain(|_, entry| {
            let keep = entry.inserted_at.elapsed() < TTL;
            if !keep {
                removed_bytes = removed_bytes.saturating_add(entry.bytes);
            }
            keep
        });
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
    }

    fn remove(&mut self, key: &str) -> Option<CachedPayload> {
        let removed = self.entries.remove(key)?;
        self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        Some(removed)
    }

    fn insert_replacing(&mut self, key: String, value: Value, bytes: usize) {
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.bytes);
        }
        let now = Instant::now();
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CachedPayload {
                inserted_at: now,
                last_used: now,
                bytes,
                value,
            },
        );
    }

    fn evict_lru_until(&mut self, max_slots: usize, max_bytes: usize, needed_bytes: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= max_slots
                || self.total_bytes.saturating_add(needed_bytes) > max_bytes)
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone());
            if let Some(key) = oldest {
                self.remove(&key);
            } else {
                break;
            }
        }
    }

    fn get_clone(&mut self, key: &str) -> Option<Value> {
        let entry = self.entries.get_mut(key)?;
        if entry.inserted_at.elapsed() >= TTL {
            let bytes = entry.bytes;
            self.entries.remove(key);
            self.total_bytes = self.total_bytes.saturating_sub(bytes);
            return None;
        }
        entry.last_used = Instant::now();
        Some(entry.value.clone())
    }
}

static WRITE_PAYLOADS: LazyLock<Mutex<PayloadCache>> = LazyLock::new(Mutex::default);
static READ_PAYLOADS: LazyLock<Mutex<PayloadCache>> = LazyLock::new(Mutex::default);
static REAPER_STARTED: AtomicBool = AtomicBool::new(false);
static JOB_NOTIFY: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

const TTL: Duration = Duration::from_secs(600);
const REAPER_INTERVAL: Duration = Duration::from_secs(60);
const WRITE_MAX_SLOTS: usize = 64;
const WRITE_MAX_BYTES: usize = 16 * 1024 * 1024;
const READ_MAX_SLOTS: usize = 128;
const READ_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ATTEMPTS: i64 = 5;
const MAX_LONG_POLL_MS: u64 = 10_000;
const MAX_RENDER_WAIT_MS: u64 = 60_000;
/// The most text one read brings back; a longer file is read in parts.
const MAX_READ_BYTES: usize = 32 * 1024;
const MAX_VALUES_BYTES: usize = 20 * 1024;
pub(crate) const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_EDITS: usize = 50;
/// A picture or a stretch of sound, as base64. The route takes 2 MiB in all.
const MAX_PICTURE_BYTES: usize = 1536 * 1024;
/// Frames of a video one look shows.
pub(crate) const MAX_FRAMES: usize = 12;
/// Changes to a file whose body waits in memory for the device.
const CHANGES: [&str; 5] = ["write", "edit", "retouch", "cells", "cut"];
/// Script errors of a page, or what else came of a change to a workbook.
const MAX_PROBLEMS: usize = 20;
const MAX_PROBLEM_CHARS: usize = 400;
const MAX_REASON_CHARS: usize = 400;
/// A failed job's result, with what the bot can do about it.
const FAILED_BECAUSE: &str = "failed: ";

fn payload_size(value: &Value) -> usize {
    match value {
        Value::String(s) => s.len(),
        _ => value.to_string().len(),
    }
}

fn ensure_reaper() {
    if REAPER_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        REAPER_STARTED.store(false, Ordering::Release);
        return;
    };
    handle.spawn(async move {
        loop {
            tokio::time::sleep(REAPER_INTERVAL).await;
            let write_empty = {
                let mut cache = WRITE_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
                cache.prune_expired();
                cache.entries.is_empty()
            };
            let read_empty = {
                let mut cache = READ_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
                cache.prune_expired();
                cache.entries.is_empty()
            };
            if write_empty && read_empty {
                REAPER_STARTED.store(false, Ordering::Release);
                // Re-check once so an insert racing with the store restarts the reaper.
                let still_empty = WRITE_PAYLOADS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entries
                    .is_empty()
                    && READ_PAYLOADS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .entries
                        .is_empty();
                if still_empty
                    || REAPER_STARTED
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                {
                    break;
                }
            }
        }
    });
}

fn remember_write(id: &str, value: Value) -> Result<()> {
    let bytes = payload_size(&value);
    if bytes > WRITE_MAX_BYTES {
        return Err(AppError::Validation("write payload too large".into()));
    }
    {
        let mut cache = WRITE_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
        cache.prune_expired();
        let existing_bytes = cache.entries.get(id).map_or(0, |e| e.bytes);
        let new_slots = cache.entries.len() + usize::from(!cache.entries.contains_key(id));
        let new_bytes = cache
            .total_bytes
            .saturating_sub(existing_bytes)
            .saturating_add(bytes);
        if new_slots > WRITE_MAX_SLOTS || new_bytes > WRITE_MAX_BYTES {
            return Err(AppError::Conflict("Desktop write queue full".into()));
        }
        cache.insert_replacing(id.to_owned(), value, bytes);
    }
    ensure_reaper();
    Ok(())
}

fn remember_read(id: &str, value: Value) {
    let bytes = payload_size(&value);
    if bytes > READ_MAX_BYTES {
        return;
    }
    {
        let mut cache = READ_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
        cache.prune_expired();
        if !cache.entries.contains_key(id) {
            cache.evict_lru_until(READ_MAX_SLOTS, READ_MAX_BYTES, bytes);
        }
        cache.insert_replacing(id.to_owned(), value, bytes);
    }
    ensure_reaper();
}

fn write_payload(id: &str) -> Option<Value> {
    WRITE_PAYLOADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_clone(id)
}

fn read_payload(id: &str) -> Option<Value> {
    READ_PAYLOADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_clone(id)
}

#[cfg(test)]
fn payload(id: &str) -> Option<Value> {
    write_payload(id).or_else(|| read_payload(id))
}

pub(crate) fn notify_change() {
    JOB_NOTIFY.notify_waiters();
}

pub(crate) fn forget(id: &str) {
    if id.starts_with("read:") {
        READ_PAYLOADS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    } else {
        WRITE_PAYLOADS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }
}

pub(crate) fn forget_many(ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let mut writes = WRITE_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
    let mut reads = READ_PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
    for id in ids {
        if id.starts_with("read:") {
            reads.remove(id);
        } else {
            writes.remove(id);
        }
    }
}

/// Which change a job's `local_id` names, if its body waits in memory.
fn change_of(local_id: &str) -> Option<&'static str> {
    let (name, _) = local_id.split_once(':')?;
    CHANGES.into_iter().find(|change| *change == name)
}

/// Under which key what came of the change `id` waits in memory for the bot.
fn notes_key(id: &str) -> String {
    format!("read:{id}:notes")
}

/// The desktop only sees job arguments. The server also records the product
/// that admitted a table job, since a later toggle can change the default.
fn stored_request(path: &str, owner: &str, request: &str) -> String {
    if !super::access::is_table(path) {
        return request.to_owned();
    }
    let mut value = serde_json::from_str::<Value>(request).unwrap_or_else(|_| json!({}));
    if value.get("owner").is_none() {
        value["owner"] = json!(owner);
    }
    value.to_string()
}

fn device_request(request: &str) -> Option<Value> {
    let mut value = serde_json::from_str::<Value>(request).ok()?;
    if let Some(fields) = value.as_object_mut() {
        fields.remove("owner");
        if fields.is_empty() {
            return None;
        }
    }
    Some(value)
}

/// Older jobs predate specialist table tools. Their owner was determined
/// by the file type alone, independent of today's plugin selection.
fn recorded_owner(kind: &str, path: &str, metadata: &Value) -> &'static str {
    match metadata["owner"].as_str() {
        Some("documents") => "documents",
        Some("space") => "space",
        _ if is_video_job(kind) => "video",
        _ => super::access::owner(path, metadata["into"].as_str()),
    }
}

fn is_video_job(kind: &str) -> bool {
    matches!(kind, "render" | "frames" | "sound" | "verify" | "extract")
}

/// Only the original tool may resume an existing operation. The queue still
/// compares its full arguments, actor, conversation, task and grant.
pub(crate) async fn operation_owner(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    destination: Option<&str>,
    operation: Option<&str>,
) -> Result<&'static str> {
    if let Some(operation) = operation.filter(|_| {
        super::access::is_table(path) && destination.is_none_or(super::access::is_table)
    }) {
        let row=sqlx::query_as::<_,(String,String)>("SELECT kind,request FROM space_local_jobs WHERE space_id=? AND operation_id=? AND path=?")
            .bind(space).bind(operation).bind(path).fetch_optional(pool).await?;
        if let Some((kind, request)) = row {
            let metadata = serde_json::from_str::<Value>(&request).unwrap_or_default();
            return Ok(recorded_owner(&kind, path, &metadata));
        }
    }
    super::access::selected_owner(pool, path, destination).await
}

/// Where a move or a copy goes, from the job's `request`.
fn into_of(request: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request).ok()?;
    request["into"].as_str().map(str::to_owned)
}

fn canvas_child_root(path: &str) -> Option<String> {
    super::kinds::canvas_root(path).filter(|root| root != path)
}

const VALID_ENTRY_J: &str = "(((j.kind='create' AND ( \
        j.parent_local_id IS NULL OR j.parent_local_id='' \
        OR EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=j.space_id AND e.local_id=j.parent_local_id \
              AND e.active=1 AND e.kind IN ('folder','canvas') \
              AND substr(j.path,1,length(e.path)+1)=e.path||'/' \
              AND (e.kind='canvas' OR instr(substr(j.path,length(e.path)+2),'/')=0) \
        ) \
    )) \
    OR (j.local_id='canvas-child' AND ( \
        (j.parent_local_id IS NOT NULL AND j.parent_local_id!='' AND EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=j.space_id AND e.local_id=j.parent_local_id \
              AND e.kind='canvas' AND e.active=1 \
              AND substr(j.path,1,length(e.path)+1)=e.path||'/' \
        )) \
        OR (j.parent_local_id IS NULL AND EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=j.space_id AND e.kind='canvas' AND e.active=1 \
              AND j.path > e.path || '/' AND j.path < e.path || '0' \
        )) \
    )) \
    OR EXISTS ( \
        SELECT 1 FROM space_local_entries e \
        WHERE e.space_id=j.space_id AND e.local_id=j.local_id AND e.active=1 \
          AND e.path=j.path AND e.size=j.size AND e.modified_at=j.modified_at \
    )) AND (j.task_run_id IS NULL OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=j.id)))";

const VALID_ENTRY_UNQUALIFIED: &str = "(((kind='create' AND ( \
        parent_local_id IS NULL OR parent_local_id='' \
        OR EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.parent_local_id \
              AND e.active=1 AND e.kind IN ('folder','canvas') \
              AND substr(space_local_jobs.path,1,length(e.path)+1)=e.path||'/' \
              AND (e.kind='canvas' OR instr(substr(space_local_jobs.path,length(e.path)+2),'/')=0) \
        ) \
    )) \
    OR (local_id='canvas-child' AND ( \
        (parent_local_id IS NOT NULL AND parent_local_id!='' AND EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.parent_local_id \
              AND e.kind='canvas' AND e.active=1 \
              AND substr(space_local_jobs.path,1,length(e.path)+1)=e.path||'/' \
        )) \
        OR (parent_local_id IS NULL AND EXISTS ( \
            SELECT 1 FROM space_local_entries e \
            WHERE e.space_id=space_local_jobs.space_id AND e.kind='canvas' AND e.active=1 \
              AND space_local_jobs.path > e.path || '/' AND space_local_jobs.path < e.path || '0' \
        )) \
    )) \
    OR EXISTS ( \
        SELECT 1 FROM space_local_entries e \
        WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.local_id \
          AND e.active=1 AND e.path=space_local_jobs.path \
          AND e.size=space_local_jobs.size AND e.modified_at=space_local_jobs.modified_at \
    )) AND (space_local_jobs.task_run_id IS NULL OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=space_local_jobs.id)))";

pub(crate) enum Creation<'a> {
    Template(&'a str),
    Text {
        content: String,
        revision: Option<String>,
    },
    /// Replaces passages of the file as it is when the device gets to it, all or none. The
    /// passages say what they expect to find, so edits of different places never conflict.
    Edits(Vec<TextEdit>),
    /// New retouch amounts for one clip of a video project, or for all of them. The tools
    /// `levels` leaves out keep theirs.
    Retouch {
        clip: Option<u32>,
        levels: serde_json::Map<String, Value>,
    },
    /// Assemble a new project without changing any source.
    Cut {
        segments: Vec<Segment>,
        aspect: Option<CutAspect>,
        captions: Option<Vec<rushdino_video::TimedText>>,
        titles: Option<Vec<rushdino_video::TimedText>>,
    },
    /// What to put into cells of a workbook, each by its name.
    Cells(Vec<CellEdit>),
    /// The file, folder, canvas or deck gets this path.
    Move(&'a str),
    /// Another one like it at this path. With another ending it is made into that kind of file.
    Copy(&'a str),
    /// It goes to the Trash.
    Trash,
}

impl Creation<'_> {
    /// Where a move or a copy goes.
    fn goes_to(&self) -> Option<&str> {
        match self {
            Self::Move(to) | Self::Copy(to) => Some(to),
            _ => None,
        }
    }
}

/// What is done to an entry as a whole, by a job's `local_id`.
const ARRANGES: [&str; 3] = ["move", "copy", "trash"];

/// One passage to replace, found by its exact text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextEdit {
    /// Exact text to replace, including whitespace
    pub old_text: String,
    /// Replacement text
    pub new_text: String,
    /// Replace every match instead of requiring exactly one (default false)
    #[serde(default)]
    pub replace_all: bool,
}

/// What one cell of a workbook gets.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellEdit {
    /// Cell as Sheet!B2, or B2 in a file of one sheet. A new name makes a sheet. B2:B9 fills a
    /// formula along. Whole rows 5:6 or columns C:C take insert or delete, which is done first:
    /// read the totals after it
    pub cell: String,
    /// What to type into it: a number in plain digits, 12%, a date 2026-12-24, a text, a formula
    /// =SUM(B2:B9), or nothing to empty it
    #[serde(deserialize_with = "typed")]
    #[schemars(with = "String")]
    pub value: String,
}

/// A number or a yes in JSON is what someone types for it.
fn typed<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(text) => text,
        Value::Null => String::new(),
        Value::Bool(yes) => yes.to_string().to_uppercase(),
        other => other.to_string(),
    })
}

/// What a bot asks of a file's content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Content {
    /// Lines from `offset` (0 is the first), as many as fit in one read, and not before the `page`,
    /// slide or sheet (1 is the first) of a document.
    Read {
        offset: u64,
        limit: Option<u64>,
        page: Option<u32>,
    },
    /// A video project to MP4.
    Render,
    /// A picture of a page as it runs in a window of this size, scrolled down by `top`; of a PDF,
    /// the page of this number.
    Look {
        width: u32,
        height: u32,
        top: u32,
        page: Option<u32>,
    },
    /// Frames of a video or a video project: at these seconds or, without any, `frames` of
    /// them spread between `from` and `to`.
    Frames {
        at: Vec<f64>,
        frames: u32,
        from: Option<f64>,
        to: Option<f64>,
    },
    /// The sound of a video or sound file between these seconds, as much as fits.
    Sound { from: Option<f64>, to: Option<f64> },
    /// Decode an interval of a real file and locate possible defects.
    Verify { from: Option<f64>, to: Option<f64> },
    /// The whole sound of a video, saved beside it as a file of its own.
    Extract,
}

impl Content {
    #[cfg(test)]
    const READ: Self = Self::Read {
        offset: 0,
        limit: None,
        page: None,
    };

    fn kind(&self) -> &'static str {
        match self {
            Self::Read { .. } => "read",
            Self::Render => "render",
            Self::Look { .. } => "look",
            Self::Frames { .. } => "frames",
            Self::Sound { .. } => "sound",
            Self::Verify { .. } => "verify",
            Self::Extract => "extract",
        }
    }

    fn request(&self) -> String {
        match self {
            Self::Read {
                offset: 0,
                limit: None,
                page: None,
            }
            | Self::Render
            | Self::Extract => String::new(),
            Self::Read {
                offset,
                limit,
                page,
            } => json!({"offset":offset,"limit":limit,"page":page}).to_string(),
            Self::Look {
                width,
                height,
                top,
                page,
            } => json!({"width":width,"height":height,"top":top,"page":page}).to_string(),
            Self::Frames {
                at,
                frames,
                from,
                to,
            } => json!({"at":at,"frames":frames,"from":from,"to":to}).to_string(),
            Self::Sound { from, to } | Self::Verify { from, to } => {
                json!({"from":from,"to":to}).to_string()
            }
        }
    }
}

/// Which lines of the file a read brought back, counted from 1.
#[derive(Debug, Clone, Copy, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadLines {
    from: u64,
    to: u64,
    total: u64,
}

/// A page as it ran on the device.
#[derive(Debug, Clone, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PageLook {
    /// PNG or JPEG in base64.
    picture: String,
    /// How tall the whole page is, in CSS pixels.
    page_height: u32,
    /// Script errors and blocked requests, oldest first.
    #[serde(default)]
    problems: Vec<String>,
}

/// Frames of a video on one picture, left to right and top to bottom, and what they are of.
#[derive(Debug, Clone, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilmLook {
    /// JPEG in base64.
    picture: String,
    columns: u32,
    /// The second each frame is at.
    times: Vec<f64>,
    /// How long the video is.
    seconds: f64,
    width: u32,
    height: u32,
    sound: bool,
    /// The clips of a project that the frames show.
    #[serde(default)]
    clips: Vec<FilmClip>,
    #[serde(default)]
    clip_count: u32,
}

/// One clip on the timeline of a video project.
#[derive(Debug, Clone, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilmClip {
    /// Counted from 1.
    clip: u32,
    path: String,
    from: f64,
    to: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_to: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f64>,
    /// The amount of each retouch tool.
    retouch: std::collections::BTreeMap<String, f64>,
    /// It should be retouched, but its frames show no face.
    #[serde(default)]
    faceless: bool,
}

/// A stretch of a file's sound.
#[derive(Debug, Clone, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SoundPart {
    /// MP3 in base64.
    audio: String,
    from: f64,
    to: f64,
    /// How long all of the sound is.
    seconds: f64,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompletedEntry {
    pub id: String,
    pub path: String,
    pub kind: super::kinds::FileKind,
    pub size: Option<u64>,
    pub modified_at: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    action: String,
    #[serde(default)]
    token: String,
    job_id: Option<String>,
    lease_id: Option<String>,
    result: Option<String>,
    #[serde(default)]
    modified_at: Option<String>,
    #[serde(default)]
    entry: Option<CompletedEntry>,
    /// Why a job failed, for the bot that asked. Never the file's own text.
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    lines: Option<ReadLines>,
    /// What the formulas in the lines of a table that was read give, one `E2 = 120` a line.
    #[serde(default)]
    values: Option<String>,
    #[serde(default)]
    look: Option<PageLook>,
    #[serde(default)]
    film: Option<FilmLook>,
    #[serde(default)]
    sound: Option<SoundPart>,
    #[serde(default)]
    scan: Option<Scan>,
    #[serde(default)]
    bot_access: bool,
    #[serde(default)]
    supports_create: bool,
    #[serde(default)]
    supports_markdown_sections: bool,
    regions: Option<Value>,
    conflict: Option<Value>,
    changed_region: Option<Value>,
    /// The device can run a page and take its picture.
    #[serde(default)]
    supports_look: bool,
    /// The device can look at videos, take their sound and retouch their projects.
    #[serde(default)]
    supports_video: bool,
    /// The device can compose a new timeline and check a rendered file.
    #[serde(default)]
    supports_video_editing: bool,
    /// The device can move, copy and delete files, and change the cells of a workbook.
    #[serde(default)]
    supports_files: bool,
    /// What came of a change that nobody asked for, a sentence each.
    #[serde(default)]
    notes: Vec<String>,
}

async fn grant(pool: &SqlitePool, space: &str, token: &str) -> Result<String> {
    let hash = rushdino_common::digest::sha256_hex(token);
    let found: Option<String> =
        sqlx::query_scalar("SELECT token_hash FROM space_local_grants WHERE space_id = ?")
            .bind(space)
            .fetch_optional(pool)
            .await?;
    // Hashes have fixed length. Compare every byte to avoid exposing a partial match.
    let expected = found.unwrap_or_default();
    if expected.len() != hash.len()
        || expected
            .bytes()
            .zip(hash.bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            != 0
    {
        return Err(AppError::forbidden(
            "local_grant_invalid",
            "device grant is invalid or revoked",
        ));
    }
    Ok(hash)
}

/// Enqueue a check of the metadata already shared by the device.
pub(crate) async fn enqueue(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
) -> Result<Value> {
    enqueue_inner(pool, space, path, operation, "check", "", "", "", None).await
}

#[cfg(test)]
pub(crate) async fn enqueue_content(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    content: Content,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    let ctx = rushdino_agent::ToolContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(conversation.to_owned()),
        ..Default::default()
    };
    enqueue_for_turn(pool, space, path, operation, content, &ctx).await
}

pub(crate) async fn enqueue_for_turn(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    content: Content,
    ctx: &rushdino_agent::ToolContext,
) -> Result<Value> {
    let actor = ctx.actor();
    let conversation = ctx.conversation_id.as_deref().unwrap_or_default();
    let task_run = if ctx.is_task() {
        Some(
            ctx.run_id
                .as_deref()
                .ok_or_else(|| AppError::Conflict("Missing task run".into()))?,
        )
    } else {
        None
    };
    if actor.trim().is_empty() || conversation.trim().is_empty() {
        return Err(AppError::Validation(
            "content job requires actor and conversation".into(),
        ));
    }
    let lower = path.to_ascii_lowercase();
    match &content {
        Content::Verify { .. } if lower.ends_with(".rdvideo") => {
            return Err(AppError::Validation(
                "verify needs the exported video. Render the project first, or use look to preview it".into(),
            ));
        }
        Content::Verify { from, to } if !video::interval(*from, *to) => {
            return Err(AppError::Validation(
                "verify requires 0 <= from < to".into(),
            ));
        }
        Content::Render if !lower.ends_with(".rdvideo") => {
            return Err(AppError::Validation(
                "render job requires a .rdvideo project".into(),
            ));
        }
        Content::Look { .. }
            if ![".html", ".htm", ".svg", ".pdf"]
                .iter()
                .any(|ext| lower.ends_with(ext)) =>
        {
            return Err(AppError::Validation(
                "view_page looks at .html, .svg and .pdf files".into(),
            ));
        }
        Content::Sound { from, to } if !video::interval(*from, *to) => {
            return Err(AppError::Validation("sound requires 0 <= from < to".into()));
        }
        Content::Extract if lower.ends_with(".rdvideo") => {
            return Err(AppError::Validation(
                "Use listen_audio to preview a project. Extract audio from a video file or its export.".into(),
            ));
        }
        Content::Frames { at, frames, .. }
            if at.len() > MAX_FRAMES || !(1..=MAX_FRAMES as u32).contains(frames) =>
        {
            return Err(AppError::Validation(format!(
                "one look shows 1 to {MAX_FRAMES} frames"
            )));
        }
        Content::Read { limit: Some(0), .. } => {
            return Err(AppError::Validation("limit must be at least 1".into()));
        }
        Content::Read { page: Some(0), .. } | Content::Look { page: Some(0), .. } => {
            return Err(AppError::Validation("page counts from 1".into()));
        }
        _ => {}
    }
    enqueue_inner(
        pool,
        space,
        path,
        operation,
        content.kind(),
        &content.request(),
        actor,
        conversation,
        task_run,
    )
    .await
}

/// Whether `path` is one a bot can name: clean, and neither hidden nor private.
pub(crate) fn is_plain_path(path: &str) -> Result<bool> {
    Ok(path.len() <= 4096
        && super::files::clean_path(path)? == path
        && !super::hybrid::is_sensitive_path(path)
        && !path.split('/').any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part.contains(['\\', ':'])
                || part.chars().any(char::is_control)
        }))
}

/// A PDF or an Office file is not text: says which changes it takes, and what to do instead of
/// the others.
fn check_document(leaf: &str, creation: &Creation<'_>) -> Result<()> {
    use rushdino_documents::DocumentKind::{Docx, Pptx, Xlsx};
    let kind = rushdino_documents::DocumentKind::from_name(leaf);
    let why = match creation {
        Creation::Cells(_) if kind != Some(Xlsx) => {
            "cells are those of an .xlsx file: change any other file with edits"
        }
        _ if !super::kinds::is_document_name(leaf) => return Ok(()),
        Creation::Text { .. } if leaf.ends_with(".docx") || leaf.ends_with(".xlsx") => {
            return Ok(())
        }
        Creation::Text { .. } | Creation::Template("file") => {
            "text makes only .docx files, from Markdown, and .xlsx files, from CSV. For a PDF or PowerPoint file, copy_file a .md, .html or .slides file to a name with that ending"
        }
        Creation::Edits(_) if matches!(kind, Some(Docx | Pptx)) => return Ok(()),
        Creation::Edits(_) if kind == Some(Xlsx) => {
            "a workbook is changed by its cells: give edit_file cells, each with a cell such as Sheet1!B2 and its value, instead of edits"
        }
        Creation::Edits(_) => {
            "a PDF or an Office file from before 2007 cannot be changed. Write its text into a new file, or ask for it as .docx, .xlsx or .pptx"
        }
        _ => return Ok(()),
    };
    Err(AppError::Validation(why.into()))
}

/// What copy_file makes of a file, by the endings of both.
const MAKES: [(&[&str], &[&str]); 6] = [
    (&["md", "markdown", "mdx"], &["docx", "pdf"]),
    (&["csv", "tsv"], &["xlsx"]),
    (&["html", "htm"], &["pdf", "png"]),
    (&["svg"], &["png"]),
    (&["slides"], &["pptx", "pdf"]),
    (&["canvas"], &["pdf"]),
];

fn ending(path: &str) -> String {
    let leaf = path.rsplit('/').next().unwrap_or(path);
    leaf.rsplit_once('.')
        .map_or_else(String::new, |(_, ending)| ending.to_ascii_lowercase())
}

/// Whether a file can go to `into`, or a copy of it, by the names.
fn check_arrange(path: &str, into: &str, is_move: bool) -> Result<()> {
    let refuse = |why: &str| Err(AppError::Validation(why.into()));
    if !is_plain_path(into)? {
        return refuse("to must be a path in My Space, such as Reports/june.md");
    }
    if into == path || into.starts_with(&format!("{path}/")) {
        return refuse("to must be another place, and not inside what is moved or copied");
    }
    if super::kinds::is_canvas_name(into) && canvas_child_root(into).is_some() {
        return refuse("a canvas or a deck cannot be inside another one");
    }
    let (from, to) = (ending(path), ending(into));
    let is_text = |path: &str| {
        use super::kinds::FileKind;
        let leaf = path.rsplit('/').next().unwrap_or(path);
        matches!(
            super::kinds::kind_of(leaf),
            FileKind::Text | FileKind::Doc | FileKind::Other
        ) && !super::kinds::is_document_name(leaf)
    };
    let same_product = super::access::file_plugin(path) == super::access::file_plugin(into)
        && super::access::is_table(path) == super::access::is_table(into);
    if same_product && (from == to || is_text(path) && is_text(into)) {
        return Ok(());
    }
    let is_made = |(sources, copies): &&(&[&str], &[&str])| {
        sources.contains(&from.as_str()) && copies.contains(&to.as_str())
    };
    if (same_product || super::kinds::canvas_root(into).is_none())
        && MAKES.iter().any(|makes| is_made(&makes))
    {
        return match is_move {
            true => refuse("a move keeps what a file is: copy_file makes another kind of it"),
            false => Ok(()),
        };
    }
    Err(AppError::Validation(format!(
        "a .{from} file does not become a .{to} file this way: keep its ending. copy_file makes .docx and .pdf from .md, .xlsx from .csv, .pdf and .png from .html, .png from .svg, .pdf from .canvas, and .pptx and .pdf from .slides"
    )))
}

/// Whether the catalog has what is moved, copied or deleted, and room for it at `into`. Inside a
/// canvas only the device knows.
async fn check_arranged(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    space: &str,
    path: &str,
    into: Option<&str>,
) -> Result<()> {
    if canvas_child_root(path).is_none() {
        let known: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND path=? AND active=1)",
        )
        .bind(space)
        .bind(path)
        .fetch_one(&mut **tx)
        .await?;
        if known == 0 {
            return Err(AppError::NotFound("linked local file or folder".into()));
        }
    }
    let Some(into) = into else {
        return Ok(());
    };
    let canvas = canvas_child_root(into);
    let folder = canvas
        .as_deref()
        .or_else(|| into.rsplit_once('/').map(|(folder, _)| folder));
    if let Some(folder) = folder {
        let known: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM space_local_entries \
             WHERE space_id=? AND path=? AND active=1 AND kind IN ('folder','canvas'))",
        )
        .bind(space)
        .bind(folder)
        .fetch_one(&mut **tx)
        .await?;
        if known == 0 {
            return Err(AppError::NotFound(format!(
                "folder {folder}: make it first with create_folder"
            )));
        }
    }
    // Another spelling of the same name is a rename, not another file.
    let occupied: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM space_local_entries \
         WHERE space_id=? AND active=1 AND lower(path)=lower(?) AND path!=?)",
    )
    .bind(space)
    .bind(into)
    .bind(path)
    .fetch_one(&mut **tx)
    .await?;
    if occupied != 0 && canvas.is_none() {
        return Err(AppError::Conflict(
            "local destination already exists".into(),
        ));
    }
    Ok(())
}

/// Request creation in the linked device's existing directory.
pub(crate) async fn enqueue_create(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    creation: Creation<'_>,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    save_file(
        pool,
        space,
        path,
        operation,
        creation,
        actor,
        conversation,
        EditScope::default(),
    )
    .await
}

pub(crate) struct ArtifactGrant {
    pub owner: &'static str,
    pub device: String,
    pub parent: Option<String>,
}

#[derive(Default)]
pub(crate) struct EditScope {
    /// Pin a multi-step artifact creation to the original linked device.
    pub expected_grant: Option<ArtifactGrant>,
    /// Source attribution only. Task authorization always uses the lease in run.
    pub origin_run_id: Option<String>,
    pub file_id: Option<String>,
    pub region_id: Option<String>,
    pub region_hash: Option<String>,
    pub base_revision: Option<String>,
    pub run: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn save_file(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    creation: Creation<'_>,
    actor: &str,
    conversation: &str,
    scope: EditScope,
) -> Result<Value> {
    let destination = creation.goes_to();
    let owner = match &scope.expected_grant {
        Some(grant) => grant.owner,
        None => operation_owner(pool, space, path, destination, Some(operation)).await?,
    };
    super::access::require(
        pool,
        owner,
        destination.and_then(super::access::file_plugin),
    )
    .await?;
    let markdown = matches!(
        path.rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "md" | "markdown" | "mdx"
    );
    let scoped = markdown && matches!(creation, Creation::Edits(_));
    let create = markdown && matches!(creation, Creation::Text { revision: None, .. });
    let parent_folder =
        scope.expected_grant.is_some() && matches!(creation, Creation::Template("folder"));
    if (scope.run.is_some() && !scoped && !create && !parent_folder)
        || (markdown
            && matches!(
                creation,
                Creation::Text {
                    revision: Some(_),
                    ..
                }
            ))
    {
        return Err(AppError::Validation(
            "Read the Markdown file and edit one current region.".into(),
        ));
    }
    let region = scope.region_id.as_deref().filter(|_| scoped);
    let file_id = scope.file_id.as_deref().filter(|_| scoped);
    let mut body = None;
    let signature;
    let leaf_lower = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    check_document(&leaf_lower, &creation)?;
    let into = creation.goes_to().map(str::to_owned);
    let template = match creation {
        Creation::Template(t) => t,
        Creation::Text { content, revision } => {
            if content.len() > MAX_TEXT_BYTES
                || revision.as_ref().is_some_and(|r| r.len() > 256)
                || leaf_lower.ends_with(".rdvideo")
                || super::kinds::is_canvas_name(&leaf_lower)
            {
                return Err(AppError::Validation("Invalid local text save".into()));
            }
            let value = json!({"content":content,"revision":revision});
            signature = format!(
                "write:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
        Creation::Edits(edits) => {
            if edits.is_empty() || edits.len() > MAX_EDITS {
                return Err(AppError::Validation(format!(
                    "edits takes 1 to {MAX_EDITS} replacements"
                )));
            }
            if edits
                .iter()
                .map(|e| e.old_text.len() + e.new_text.len())
                .sum::<usize>()
                > MAX_TEXT_BYTES
            {
                return Err(AppError::Validation("Invalid local text save".into()));
            }
            if let Some(index) = edits
                .iter()
                .position(|e| e.old_text.is_empty() || e.old_text == e.new_text)
            {
                return Err(AppError::Validation(format!(
                    "edit {}: old_text must be the text to replace, and new_text must differ from it",
                    index + 1
                )));
            }
            let mut value = json!({ "edits": edits });
            if scoped {
                if [
                    file_id,
                    region,
                    scope.region_hash.as_deref(),
                    scope.base_revision.as_deref(),
                ]
                .iter()
                .any(|v| v.is_none_or(|s| s.is_empty() || s.len() > 256))
                {
                    return Err(AppError::Validation("Read Markdown first. Supply file_id, region_id, region_hash and base_revision.".into()));
                }
                let task: Option<String> =
                    sqlx::query_scalar("SELECT task_id FROM tasks WHERE run_id=?")
                        .bind(&scope.run)
                        .fetch_optional(pool)
                        .await?;
                value = json!({"edits":edits,"file_id":file_id,"region_id":region,"region_hash":scope.region_hash,"base_revision":scope.base_revision,"task_id":task});
            }
            signature = format!(
                "edit:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
        Creation::Cut {
            segments,
            aspect,
            captions,
            titles,
        } => {
            let value = video::cut(path, segments, aspect, captions, titles)?;
            signature = format!(
                "cut:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
        Creation::Retouch { clip, levels } => {
            if !leaf_lower.ends_with(".rdvideo") || canvas_child_root(path).is_some() {
                return Err(AppError::Validation(
                    "retouch changes the clips of a .rdvideo project".into(),
                ));
            }
            let value = json!({ "clip": clip, "levels": levels });
            signature = format!(
                "retouch:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
        Creation::Cells(cells) => {
            if cells.is_empty()
                || cells
                    .iter()
                    .map(|c| c.cell.len() + c.value.len())
                    .sum::<usize>()
                    > MAX_TEXT_BYTES
            {
                return Err(AppError::Validation(
                    "cells takes at least one cell and at most 1 MiB".into(),
                ));
            }
            let value = json!({ "cells": cells });
            signature = format!(
                "cells:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
        Creation::Move(_) => "move",
        Creation::Copy(_) => "copy",
        Creation::Trash => "trash",
    };
    let is_arrange = ARRANGES.contains(&template);
    // Changes the file as it is on the device, which must therefore exist.
    let is_edit = matches!(change_of(template), Some("edit" | "retouch" | "cells"));
    let extension = match template {
        "doc" => Some(".md"),
        "file" => None,
        _ if body.is_some() => None,
        "song" => Some(".song"),
        "video" => Some(".rdvideo"),
        "canvas" => Some(".canvas"),
        "slides" => Some(".slides"),
        "svg_frame" => Some(".svg"),
        "folder" => None,
        _ if is_arrange => None,
        _ => return Err(AppError::Validation("invalid create template".into())),
    };
    if matches!(template, "file" | "folder")
        && (leaf_lower.ends_with(".rdvideo") || super::kinds::is_canvas_name(&leaf_lower))
    {
        return Err(AppError::Validation(
            "use the video, canvas or slides kind for .rdvideo, .canvas and .slides entries".into(),
        ));
    }
    let invalid = || AppError::Validation("invalid local create destination".into());
    if !is_plain_path(path)?
        || extension.is_some_and(|ext| !leaf_lower.ends_with(ext))
        || operation.trim().is_empty()
        || operation.len() > 200
        || actor.trim().is_empty()
        || conversation.trim().is_empty()
    {
        return Err(invalid());
    }
    let canvas_root = canvas_child_root(path);
    if canvas_root.is_some()
        && !(matches!(template, "svg_frame" | "folder" | "file") || body.is_some() || is_arrange)
    {
        return Err(AppError::Validation(
            "only svg_frame, folder, file, and text saves are allowed inside a canvas".into(),
        ));
    }
    if let Some(into) = &into {
        check_arrange(path, into, template == "move")?;
    }
    // An intermediate folder has no extension identifying the creating product.
    let request = match into.as_ref() {
        Some(into) => json!({"into":into}).to_string(),
        None if parent_folder && owner != "space" => json!({"owner":owner}).to_string(),
        None => String::new(),
    };
    let request = stored_request(path, owner, &request);
    let is_write = body.is_some();
    let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = if let Some(root) = canvas_root.as_deref() {
        sqlx::query(
            "SELECT g.token_hash, e.local_id AS parent_local_id \
             FROM space_local_grants g \
             JOIN space_local_entries e ON e.space_id=g.space_id \
             WHERE g.space_id=? AND e.path=? AND e.kind='canvas' AND e.active=1",
        )
        .bind(space)
        .bind(root)
        .fetch_optional(&mut *tx)
        .await?
    } else if parent.is_empty() {
        sqlx::query(
            "SELECT token_hash, NULL AS parent_local_id FROM space_local_grants WHERE space_id=?",
        )
        .bind(space)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT g.token_hash, e.local_id AS parent_local_id \
             FROM space_local_grants g \
             JOIN space_local_entries e ON e.space_id=g.space_id \
             WHERE g.space_id=? AND e.path=? AND (e.kind='folder' OR (?='svg_frame' AND e.kind='canvas')) AND e.active=1",
        )
        .bind(space)
        .bind(parent)
        .bind(template)
        .fetch_optional(&mut *tx)
        .await?
    }
    .ok_or_else(|| AppError::NotFound("linked device or parent folder".into()))?;
    let grant_hash: String = row.try_get("token_hash")?;
    let parent_local_id: Option<String> = row.try_get("parent_local_id")?;
    // Retry a pending artifact in this chat without posting the same write twice.
    let pending: Option<String> = if let Some(expected) = &scope.expected_grant {
        if expected.device != grant_hash || expected.parent != parent_local_id {
            return Err(AppError::Conflict(
                "My Space or its parent folder changed. Check the destination.".into(),
            ));
        }
        sqlx::query_scalar(
            "SELECT operation_id FROM space_local_jobs
             WHERE space_id=? AND grant_hash=? AND actor=? AND conversation=? AND task_run_id IS ?
               AND kind='create' AND path=? AND state IN ('waiting_for_device','running')
               AND expires_at>datetime('now') AND local_id=? AND request=?",
        )
        .bind(space)
        .bind(&grant_hash)
        .bind(actor)
        .bind(conversation)
        .bind(&scope.run)
        .bind(path)
        .bind(template)
        .bind(&request)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    let operation = pending.as_deref().unwrap_or(operation);
    // An existing request may be retried after the device has already created the file.
    let existing = sqlx::query(
        "SELECT id, state, local_id, path, grant_hash, kind, request, actor, conversation, task_run_id, \
                COALESCE(lease_until <= datetime('now'), 0) AS lease_expired \
         FROM space_local_jobs WHERE space_id=? AND operation_id=?",
    )
    .bind(space)
    .bind(operation)
    .fetch_optional(&mut *tx)
    .await?;
    let created_id = if let Some(row) = existing {
        let existing_id: String = row.try_get("id")?;
        let existing_state: String = row.try_get("state")?;
        let lease_expired: i64 = row.try_get("lease_expired")?;
        let matches = row.try_get::<Option<String>, _>("task_run_id")? == scope.run
            && row.try_get::<String, _>("local_id")? == template
            && row.try_get::<String, _>("path")? == path
            && row.try_get::<String, _>("grant_hash")? == grant_hash
            && row.try_get::<String, _>("kind")? == "create"
            && stored_request(path, owner, &row.try_get::<String, _>("request")?) == request
            && row.try_get::<String, _>("actor")? == actor
            && row.try_get::<String, _>("conversation")? == conversation;
        if !matches {
            return Err(AppError::Conflict(
                "operation_id belongs to another request or access was revoked".into(),
            ));
        }
        let can_repopulate = existing_state == "waiting_for_device"
            || (existing_state == "running" && lease_expired != 0);
        if can_repopulate && is_write && write_payload(&existing_id).is_none() {
            if scope.run.is_some()
                && !sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM live_task_jobs WHERE id=?)",
                )
                .bind(&existing_id)
                .fetch_one(&mut *tx)
                .await?
            {
                return Err(AppError::Conflict(
                    "Task edit grant expired or invalid".into(),
                ));
            }
            if let Some(value) = body {
                remember_write(&existing_id, value)?;
            }
        }
        None
    } else {
        if scope.expected_grant.is_some() && !parent_folder && sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT 1 FROM space_local_jobs WHERE space_id=? AND grant_hash=?
             AND kind='create' AND path=? COLLATE NOCASE AND state IN ('waiting_for_device','running')
             AND expires_at>datetime('now'))",
        ).bind(space).bind(&grant_hash).bind(path).fetch_one(&mut *tx).await? {
            return Err(AppError::Conflict("A save is already pending at this path.".into()));
        }
        if is_arrange {
            check_arranged(&mut tx, space, path, into.as_deref()).await?;
        } else if canvas_root.is_none() {
            if is_edit {
                let known: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM space_local_entries \
                     WHERE space_id=? AND path=? AND active=1 AND kind NOT IN ('folder','canvas'))",
                )
                .bind(space)
                .bind(path)
                .fetch_one(&mut *tx)
                .await?;
                if known == 0 {
                    return Err(AppError::NotFound("linked local file".into()));
                }
            } else if let Some(revision) = body.as_ref().and_then(|v| v["revision"].as_str()) {
                let modified: Option<String> = sqlx::query_scalar(
                    "SELECT modified_at FROM space_local_entries \
                     WHERE space_id=? AND path=? AND active=1 AND kind NOT IN ('folder','canvas')",
                )
                .bind(space)
                .bind(path)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
                if modified.as_deref() != Some(revision) {
                    return Err(AppError::Conflict(
                        "Read the current file before saving".into(),
                    ));
                }
            } else {
                let occupied: i64 = sqlx::query_scalar(
                    // A directory may already have been created by another bot.
                    // Desktop still verifies its type and identity on disk.
                    "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND active=1 AND lower(path)=lower(?) \
                     AND NOT (?='folder' AND kind='folder' AND path=? COLLATE BINARY))",
                )
                .bind(space)
                .bind(path)
                .bind(template)
                .bind(path)
                .fetch_one(&mut *tx)
                .await?;
                if occupied != 0 {
                    return Err(AppError::Conflict(
                        "local destination already exists".into(),
                    ));
                }
            }
        }
        let id = Uuid::new_v4().to_string();
        let expires = if is_write { "+10 minutes" } else { "+1 day" };
        let inserted = sqlx::query(
            "INSERT INTO space_local_jobs \
             (id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,kind,request,actor,conversation,parent_local_id,task_run_id,edit_region,edit_file_id,origin_run_id,expires_at) \
             SELECT ?,?,?,?,?,0,'',?,'create',?,?,?,?,?,?,?,?,datetime('now', ?) \
             WHERE EXISTS (SELECT 1 FROM space_local_grants WHERE space_id=? AND token_hash=?) \
             ON CONFLICT(space_id,operation_id) DO NOTHING",
        )
        .bind(&id)
        .bind(space)
        .bind(operation)
        .bind(template)
        .bind(path)
        .bind(&grant_hash)
        .bind(&request)
        .bind(actor)
        .bind(conversation)
        .bind(&parent_local_id)
        .bind(&scope.run).bind(region).bind(file_id)
        .bind(&scope.origin_run_id)
        .bind(expires)
        .bind(space)
        .bind(&grant_hash)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() != 1 {
            return Err(AppError::Conflict(
                "operation_id belongs to another request or access was revoked".into(),
            ));
        }
        if scope.run.is_some()
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM live_task_jobs WHERE id=?)",
            )
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?
        {
            return Err(AppError::Conflict(
                "Task edit grant expired or invalid".into(),
            ));
        }
        if let Some(value) = body {
            remember_write(&id, value)?;
        }
        Some(id)
    };
    if let Err(err) = tx.commit().await {
        if let Some(id) = created_id.as_deref() {
            forget(id);
        }
        return Err(err.into());
    }
    status_inner(pool, space, operation, "content", actor, conversation, None).await
}

/// Scope status and cancellation to the original product. The regular job
/// checks still enforce the actor, chat, mission and grant.
pub(crate) async fn check_job_owner(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    plugin: &str,
    ctx: &rushdino_agent::ToolContext,
    path: Option<&str>,
) -> Result<()> {
    let row = sqlx::query_as::<_, (String, String, String)>(
        "SELECT kind,path,request FROM space_local_jobs j WHERE space_id=? AND operation_id=?
         AND (NOT ? OR (j.task_run_id=? AND j.path=? AND j.actor=? AND j.conversation=?
             AND EXISTS(SELECT 1 FROM live_task_jobs live WHERE live.id=j.id)))",
    )
    .bind(space)
    .bind(operation)
    .bind(ctx.is_task())
    .bind(&ctx.run_id)
    .bind(path)
    .bind(ctx.actor())
    .bind(&ctx.conversation_id)
    .fetch_optional(pool)
    .await?;
    if let Some((kind, path, request)) = row {
        let metadata = serde_json::from_str::<Value>(&request).unwrap_or_default();
        if recorded_owner(&kind, &path, &metadata) == plugin {
            return Ok(());
        }
    }
    Err(AppError::NotFound("local job".into()))
}

#[allow(clippy::too_many_arguments)]
async fn enqueue_inner(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    kind: &str,
    request: &str,
    actor: &str,
    conversation: &str,
    task_run: Option<&str>,
) -> Result<Value> {
    if super::files::clean_path(path)? != path || super::hybrid::is_sensitive_path(path) {
        return Err(AppError::Validation("invalid local path".into()));
    }
    if operation.trim().is_empty() || operation.len() > 200 {
        return Err(AppError::Validation(
            "operation_id is required (maximum 200 characters)".into(),
        ));
    }
    let owner = if is_video_job(kind) {
        "video"
    } else {
        operation_owner(pool, space, path, None, Some(operation)).await?
    };
    let request = stored_request(path, owner, request);
    if owner == "video" {
        use super::kinds::{kind_of, FileKind};
        let allowed = match kind {
            "render" => kind_of(path) == FileKind::Video,
            "verify" | "extract" => kind_of(path) == FileKind::Footage,
            "sound" => matches!(
                kind_of(path),
                FileKind::Footage | FileKind::Video | FileKind::Audio
            ),
            "frames" => matches!(kind_of(path), FileKind::Footage | FileKind::Video),
            _ => false,
        };
        if !allowed {
            return Err(AppError::Validation(
                "Choose footage or a compatible video project for this action.".into(),
            ));
        }
    }
    super::access::require(pool, owner, super::access::file_plugin(path)).await?;
    let scope = if kind == "check" { "check" } else { "content" };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    // Check existing operation_id idempotency BEFORE checking current file revision so
    // retrying a completed read after a file edit returns the completed receipt cleanly.
    let existing = sqlx::query(
        "SELECT id, local_id, path, size, modified_at, grant_hash, kind, request, actor, conversation, state, task_run_id, \
         (task_run_id IS NULL OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=space_local_jobs.id)) AS run_live \
         FROM space_local_jobs WHERE space_id=? AND operation_id=?",
    )
    .bind(space)
    .bind(operation)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = existing {
        let existing_grant: Option<String> =
            sqlx::query_scalar("SELECT token_hash FROM space_local_grants WHERE space_id=?")
                .bind(space)
                .fetch_optional(&mut *tx)
                .await?;
        let row_grant: String = row.try_get("grant_hash")?;
        let row_kind: String = row.try_get("kind")?;
        let row_actor: String = row.try_get("actor")?;
        let row_conv: String = row.try_get("conversation")?;
        let row_path: String = row.try_get("path")?;
        let row_state: String = row.try_get("state")?;
        let row_local_id: String = row.try_get("local_id")?;
        let row_size: i64 = row.try_get("size")?;
        let row_modified: String = row.try_get("modified_at")?;
        let grant_ok = existing_grant.as_deref() == Some(row_grant.as_str());
        if !row.try_get::<bool, _>("run_live")?
            || row.try_get::<Option<String>, _>("task_run_id")?.as_deref() != task_run
            || !grant_ok
            || row_kind != kind
            || stored_request(path, owner, &row.try_get::<String, _>("request")?) != request
            || row_actor != actor
            || row_conv != conversation
            || row_path != path
        {
            return Err(AppError::Conflict(
                "operation_id belongs to another request or access was revoked".into(),
            ));
        }
        // Completed idempotent retries always return their receipt even if the file changed later.
        if row_state == "completed" {
            tx.commit().await?;
            return status_inner(pool, space, operation, scope, actor, conversation, None).await;
        }
        let is_canvas_child = row_local_id == "canvas-child";
        if !is_canvas_child {
            let entry = sqlx::query(
                "SELECT local_id, size, modified_at FROM space_local_entries \
                 WHERE space_id=? AND path=? AND active=1 AND kind NOT IN ('folder','canvas')",
            )
            .bind(space)
            .bind(path)
            .fetch_optional(&mut *tx)
            .await?;
            let matches_current = entry.is_some_and(|e| {
                e.try_get::<String, _>("local_id").ok().as_deref() == Some(row_local_id.as_str())
                    && e.try_get::<Option<i64>, _>("size").ok().flatten() == Some(row_size)
                    && e.try_get::<Option<String>, _>("modified_at")
                        .ok()
                        .flatten()
                        .as_deref()
                        == Some(row_modified.as_str())
            });
            if !matches_current {
                return Err(AppError::Conflict(
                    "operation_id belongs to a different file revision".into(),
                ));
            }
        }
        tx.commit().await?;
        return status_inner(pool, space, operation, scope, actor, conversation, None).await;
    }

    let (local_id, parent_local_id, size, modified, grant_hash) = if let Some(root) =
        canvas_child_root(path).filter(|_| {
            matches!(
                kind,
                "read" | "check" | "look" | "frames" | "sound" | "verify"
            )
        }) {
        let row = sqlx::query(
            "SELECT e.local_id, g.token_hash FROM space_local_entries e \
             JOIN space_local_grants g ON g.space_id=e.space_id \
             WHERE e.space_id=? AND e.path=? AND e.active=1 AND e.kind='canvas'",
        )
        .bind(space)
        .bind(root)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("linked canvas or device grant".into()))?;
        (
            "canvas-child".to_owned(),
            Some(row.try_get::<String, _>("local_id")?),
            0_i64,
            String::new(),
            row.try_get::<String, _>("token_hash")?,
        )
    } else {
        let row = sqlx::query(
            "SELECT e.local_id, e.path, e.size, e.modified_at, g.token_hash, \
               e.kind IN ('folder','canvas') AS is_folder \
             FROM space_local_entries e JOIN space_local_grants g ON g.space_id=e.space_id \
             WHERE e.space_id=? AND e.path=? AND e.active=1",
        )
        .bind(space)
        .bind(path)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "{path}. File not found. Check the linked computer or search My Space."
            ))
        })?;
        if row.try_get::<bool, _>("is_folder")? {
            return Err(AppError::Validation(format!(
                "{path} is a folder. List its contents and choose a file"
            )));
        }
        let size: Option<i64> = row.try_get("size")?;
        let modified: Option<String> = row.try_get("modified_at")?;
        let size = size.ok_or_else(|| {
            AppError::Validation("file has no shared size revision; resync device".into())
        })?;
        let modified = modified.ok_or_else(|| {
            AppError::Validation("file has no shared modification revision; resync device".into())
        })?;
        (
            row.try_get::<String, _>("local_id")?,
            None,
            size,
            modified,
            row.try_get::<String, _>("token_hash")?,
        )
    };
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO space_local_jobs \
         (id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,kind,request,actor,conversation,parent_local_id,task_run_id) \
         SELECT ?,?,?,?,?,?,?,?,?,?,?,?,?,? \
         WHERE EXISTS (SELECT 1 FROM space_local_grants WHERE space_id=? AND token_hash=?) \
         ON CONFLICT(space_id,operation_id) DO NOTHING",
    )
    .bind(&id)
    .bind(space)
    .bind(operation)
    .bind(&local_id)
    .bind(path)
    .bind(size)
    .bind(&modified)
    .bind(&grant_hash)
    .bind(kind)
    .bind(request)
    .bind(actor)
    .bind(conversation)
    .bind(&parent_local_id)
    .bind(task_run)
    .bind(space)
    .bind(&grant_hash)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "operation_id belongs to another request or access was revoked".into(),
        ));
    }
    // Validate the exact catalog snapshot written to the job while the
    // writer lock is held. A stale task cannot enqueue against a replacement.
    if task_run.is_some()
        && !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM live_task_jobs WHERE id=?)")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?
    {
        return Err(AppError::Conflict(
            "Task lease or assigned file changed".into(),
        ));
    }
    tx.commit().await?;
    status_inner(pool, space, operation, scope, actor, conversation, None).await
}

/// `text` on one line, cut to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let words = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match words.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words,
    }
}

fn in_mission_chat(conv: &str, root_conv: &str) -> bool {
    conv == root_conv
        || conv
            .strip_prefix("inbox-")
            .and_then(|rest| rest.rsplit_once('@'))
            .is_some_and(|(bot, root)| !bot.is_empty() && root == root_conv)
}

async fn mission_root_conversation(
    pool: &SqlitePool,
    space: &str,
    mission_id: Option<&str>,
    caller_conversation: &str,
) -> Result<Option<String>> {
    let Some(mission) = mission_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let root: Option<String> = sqlx::query_scalar(
        "SELECT conversation_id FROM space_files \
         WHERE space_id=? AND mission_id=? AND archived_at IS NULL \
           AND path NOT LIKE '.rushdino-archived/%'",
    )
    .bind(space)
    .bind(mission)
    .fetch_optional(pool)
    .await?;
    Ok(root.filter(|root_conv| in_mission_chat(caller_conversation, root_conv)))
}

fn is_terminal_state(state: &str) -> bool {
    matches!(
        state,
        "completed" | "cancelled" | "expired" | "invalidated" | "failed"
    )
}

pub(crate) async fn status(pool: &SqlitePool, space: &str, operation: &str) -> Result<Value> {
    status_inner(pool, space, operation, "check", "", "", None).await
}

#[cfg(test)]
pub(crate) async fn status_for(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    status_for_mission(pool, space, operation, actor, conversation, None).await
}

pub(crate) async fn status_for_mission(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
    mission_id: Option<&str>,
) -> Result<Value> {
    if conversation.is_empty() {
        return status(pool, space, operation).await;
    }
    status_inner(
        pool,
        space,
        operation,
        "content",
        actor,
        conversation,
        mission_id,
    )
    .await
}

fn job_wait_budget(job: &Value, requested_ms: u64) -> Duration {
    // Multi-minute exports otherwise consume a model turn every ten seconds.
    // Only extend the wait once a desktop has actually claimed the render.
    let limit = if job["kind"] == "render" && job["state"] == "running" {
        MAX_RENDER_WAIT_MS
    } else {
        MAX_LONG_POLL_MS
    };
    Duration::from_millis(requested_ms.min(limit))
}

pub(crate) async fn wait_for_job_completion(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
    mission_id: Option<&str>,
    wait_ms: u64,
) -> Result<Value> {
    let started = Instant::now();
    loop {
        let notified = JOB_NOTIFY.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let job =
            status_for_mission(pool, space, operation, actor, conversation, mission_id).await?;
        let state = job["state"].as_str().unwrap_or_default();
        let deadline = started + job_wait_budget(&job, wait_ms);
        if is_terminal_state(state) || Instant::now() >= deadline {
            return Ok(job);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let step = remaining.min(Duration::from_millis(500));
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(step) => {}
        }
    }
}

async fn status_inner(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    scope: &str,
    actor: &str,
    conversation: &str,
    mission_id: Option<&str>,
) -> Result<Value> {
    let job_auth = sqlx::query(
        "SELECT kind, actor, conversation FROM space_local_jobs WHERE space_id=? AND operation_id=?",
    )
    .bind(space)
    .bind(operation)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("local job".into()))?;
    let job_kind: String = job_auth.try_get("kind")?;
    let job_actor: String = job_auth.try_get("actor")?;
    let job_conv: String = job_auth.try_get("conversation")?;
    let allowed = if job_kind == "check" {
        true
    } else if scope != "content" {
        false
    } else if job_actor == actor && job_conv == conversation {
        true
    } else if let Some(root_conv) =
        mission_root_conversation(pool, space, mission_id, conversation).await?
    {
        in_mission_chat(&job_conv, &root_conv)
    } else {
        false
    };
    if !allowed {
        return Err(AppError::NotFound("local job".into()));
    }
    let expired: Vec<String> = sqlx::query_scalar(
        "UPDATE space_local_jobs SET state='expired', lease_id=NULL \
         WHERE space_id=? AND operation_id=? AND state IN ('waiting_for_device','running') \
           AND expires_at <= datetime('now') \
         RETURNING id",
    )
    .bind(space)
    .bind(operation)
    .fetch_all(pool)
    .await?;
    forget_many(&expired);
    let invalidate_sql = format!(
        "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
         WHERE space_id=? AND operation_id=? AND state IN ('waiting_for_device','running') \
           AND (NOT EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) \
                OR NOT {VALID_ENTRY_UNQUALIFIED}) \
         RETURNING id"
    );
    let invalidated: Vec<String> = sqlx::query_scalar(&invalidate_sql)
        .bind(space)
        .bind(operation)
        .fetch_all(pool)
        .await?;
    forget_many(&invalidated);
    if !expired.is_empty() || !invalidated.is_empty() {
        notify_change();
    }
    let row = sqlx::query(
        "SELECT id,local_id,path,size,modified_at,state,result,kind,request FROM space_local_jobs WHERE space_id=? AND operation_id=? AND (task_run_id IS NULL OR state!='completed' OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=space_local_jobs.id))",
    )
    .bind(space)
    .bind(operation)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("local job".into()))?;
    let id: String = row.try_get("id")?;
    let mut kind: String = row.try_get("kind")?;
    let mut result = row.try_get::<Option<String>, _>("result")?;
    let mut payload = None;
    let mut reason = None;
    if let Some(key) = result.as_deref().filter(|v| {
        matches!(
            kind.as_str(),
            "read" | "look" | "frames" | "sound" | "verify"
        ) && v.starts_with("read:")
    }) {
        payload = read_payload(key);
        result = Some(match (&payload, kind.as_str()) {
            (Some(read), "read") => read["text"].as_str().unwrap_or_default().to_owned(),
            (Some(sound), "sound") => sound["text"].as_str().unwrap_or("heard").to_owned(),
            (Some(_), "verify") => "decoded".into(),
            (Some(_), _) => "seen".into(),
            (None, "read") => "expired; request another read".into(),
            (None, "sound") => "expired; listen again with a new operation_id".into(),
            (None, "verify") => "expired; verify again with a new operation_id".into(),
            (None, _) => "expired; look again with a new operation_id".into(),
        });
    } else if let Some(because) = result
        .as_deref()
        .and_then(|r| r.strip_prefix(FAILED_BECAUSE))
    {
        reason = Some(because.to_owned());
        result = Some("failed".into());
    }
    if kind == "create" {
        payload = read_payload(&notes_key(&id));
        let done: String = row.try_get("local_id")?;
        if ARRANGES.contains(&done.as_str()) {
            kind = done;
        }
    }
    let mut job = json!({
        "id": id,
        "operationId": operation,
        "path": row.try_get::<String, _>("path")?,
        "size": row.try_get::<i64, _>("size")?,
        "modifiedAt": row.try_get::<String, _>("modified_at")?,
        "state": row.try_get::<String, _>("state")?,
        "result": result,
        "kind": kind,
    });
    if kind == "read" {
        job["fileId"] = json!(row.try_get::<String, _>("local_id")?);
    }
    if let Some(reason) = reason {
        job["reason"] = json!(reason);
    }
    if let Some(into) = into_of(&row.try_get::<String, _>("request")?) {
        job["to"] = json!(into);
    }
    // A picture or sound is taken by `brought_file`: it has no place in the model's text.
    for (part, value) in payload.iter().filter_map(Value::as_object).flatten() {
        if !value.is_null() && !matches!(part.as_str(), "text" | "picture" | "audio") {
            job[part] = value.clone();
        }
    }
    Ok(job)
}

async fn brought_key(pool: &SqlitePool, space: &str, operation: &str) -> Result<Option<String>> {
    let key: Option<Option<String>> = sqlx::query_scalar(
        "SELECT result FROM space_local_jobs \
         WHERE space_id=? AND operation_id=? AND kind IN ('look','frames','sound') \
           AND state='completed' AND (task_run_id IS NULL OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=space_local_jobs.id))",
    )
    .bind(space)
    .bind(operation)
    .fetch_optional(pool)
    .await?;
    Ok(key.flatten())
}

/// The picture or sound a completed job brought back. Whoever may read the job's status may
/// have it.
pub(crate) async fn brought_file(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
) -> Result<Option<Vec<u8>>> {
    use base64::Engine as _;
    Ok(brought_key(pool, space, operation)
        .await?
        .and_then(|key| read_payload(&key))
        .and_then(|brought| {
            let file = brought["picture"].as_str().or(brought["audio"].as_str())?;
            base64::engine::general_purpose::STANDARD.decode(file).ok()
        }))
}

/// Puts what was said in the place of the sound a completed job brought back.
pub(crate) async fn keep_transcript(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    text: &str,
) -> Result<()> {
    if let Some(key) = brought_key(pool, space, operation).await? {
        if let Some(Value::Object(mut sound)) = read_payload(&key) {
            sound.remove("audio");
            sound.insert("text".into(), json!(text));
            remember_read(&key, Value::Object(sound));
        }
    }
    Ok(())
}

fn finish_cancellation(rows: Vec<sqlx::sqlite::SqliteRow>) {
    if rows.is_empty() {
        return;
    }
    for row in rows {
        if let Ok(id) = row.try_get::<String, _>("id") {
            forget(&id);
        }
        if let Ok(Some(res)) = row.try_get::<Option<String>, _>("result") {
            if res.starts_with("read:") {
                forget(&res);
            }
        }
    }
    notify_change();
}

pub(crate) async fn cancel(pool: &SqlitePool, space: &str, operation: &str) -> Result<Value> {
    status(pool, space, operation).await?;
    let rows = sqlx::query(
        "UPDATE space_local_jobs SET state='cancelled', lease_id=NULL \
         WHERE space_id=? AND operation_id=? AND kind='check' \
           AND state IN ('waiting_for_device','running') \
         RETURNING id, result",
    )
    .bind(space)
    .bind(operation)
    .fetch_all(pool)
    .await?;
    finish_cancellation(rows);
    status(pool, space, operation).await
}

#[cfg(test)]
pub(crate) async fn cancel_for(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    cancel_for_mission(pool, space, operation, actor, conversation, None).await
}

pub(crate) async fn cancel_for_mission(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
    mission_id: Option<&str>,
) -> Result<Value> {
    if conversation.is_empty() {
        return cancel(pool, space, operation).await;
    }
    status_for_mission(pool, space, operation, actor, conversation, mission_id).await?;
    let rows = sqlx::query(
        "UPDATE space_local_jobs SET state='cancelled', lease_id=NULL \
         WHERE space_id=? AND operation_id=? \
           AND state IN ('waiting_for_device','running') \
         RETURNING id, result",
    )
    .bind(space)
    .bind(operation)
    .fetch_all(pool)
    .await?;
    finish_cancellation(rows);
    status_for_mission(pool, space, operation, actor, conversation, mission_id).await
}

/// Only pending work for a current grant and revision belongs in the operator UI.
pub(super) async fn pending(
    pool: &SqlitePool,
    space: &str,
    path: Option<&str>,
) -> Result<Option<Value>> {
    let sql = format!(
        "SELECT j.id,j.path,j.state,j.kind,c.device_name FROM space_local_jobs j \
         JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash \
         JOIN space_local_catalogs c ON c.space_id=j.space_id \
         WHERE j.space_id=?1 AND (?2 IS NULL OR j.path=?2) AND {VALID_ENTRY_J} \
           AND j.state IN ('waiting_for_device','running') AND j.expires_at>datetime('now') \
         ORDER BY j.created_at,j.id LIMIT 1"
    );
    let row = sqlx::query(&sql)
        .bind(space)
        .bind(path)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| {
        json!({"id":r.get::<String,_>("id"),"path":r.get::<String,_>("path"),
        "running":r.get::<String,_>("state")=="running","device":r.get::<String,_>("device_name"),"kind":r.get::<String,_>("kind")})
    }))
}

/// The linked device claims one job and returns a bounded receipt. A fresh grant is checked on every request.
pub async fn handle(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Json(req): Json<Request>,
) -> Result<Json<Value>> {
    super::require_personal(&space)?;
    execute(&state.pool(), &space, req).await
}

#[cfg(test)]
pub(crate) async fn handle_for_test(pool: &SqlitePool, space: &str, req: Value) -> Result<Value> {
    let req = serde_json::from_value(req).unwrap();
    Ok(execute(pool, space, req).await?.0)
}

async fn execute(pool: &SqlitePool, space: &str, req: Request) -> Result<Json<Value>> {
    // The signed operator can cancel a check even while its owner is offline.
    // Claiming and completing always require the owner's grant.
    if req.action == "cancel" {
        let id = req
            .job_id
            .ok_or_else(|| AppError::Validation("jobId required".into()))?;
        let row = sqlx::query("UPDATE space_local_jobs SET state=CASE WHEN state IN ('waiting_for_device','running') THEN 'cancelled' ELSE state END, lease_id=CASE WHEN state IN ('waiting_for_device','running') THEN NULL ELSE lease_id END WHERE id=? AND space_id=? RETURNING state, result")
            .bind(&id).bind(space).fetch_optional(pool).await?.ok_or_else(|| AppError::NotFound("local job".into()))?;
        let state: String = row.try_get("state")?;
        if state == "cancelled" {
            forget(&id);
            if let Ok(Some(res)) = row.try_get::<Option<String>, _>("result") {
                if res.starts_with("read:") {
                    forget(&res);
                }
            }
            notify_change();
        }
        return Ok(Json(json!({"ok":true,"state":state})));
    }
    let grant_hash = grant(pool, space, &req.token).await?;
    match req.action.as_str() {
        "claim" => {
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            // A re-link cannot inherit work authorized for an earlier grant. A changed
            // catalog revision requires a fresh request rather than running stale work.
            let invalidate_sql = format!(
                "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
                 WHERE space_id=? AND state IN ('waiting_for_device','running') \
                   AND (grant_hash != ? OR NOT {VALID_ENTRY_UNQUALIFIED}) \
                 RETURNING id"
            );
            let invalidated: Vec<String> = sqlx::query_scalar(&invalidate_sql)
                .bind(space)
                .bind(&grant_hash)
                .fetch_all(&mut *tx)
                .await?;
            let expired: Vec<String> = sqlx::query_scalar(
                "UPDATE space_local_jobs SET state='expired', lease_id=NULL \
                 WHERE space_id=? AND state IN ('waiting_for_device','running') \
                   AND expires_at <= datetime('now') \
                 RETURNING id",
            )
            .bind(space)
            .fetch_all(&mut *tx)
            .await?;
            // Dead-letter jobs that exhausted max claim attempts.
            let dead_lettered: Vec<String> = sqlx::query_scalar(
                "UPDATE space_local_jobs \
                 SET state='invalidated', result='max_attempts_exceeded', lease_id=NULL \
                 WHERE space_id=? AND attempts >= ? \
                   AND (state='waiting_for_device' OR (state='running' AND lease_until <= datetime('now'))) \
                 RETURNING id",
            )
            .bind(space)
            .bind(MAX_ATTEMPTS)
            .fetch_all(&mut *tx)
            .await?;
            // Never hand a write job with a missing in-memory payload to the desktop.
            let pending_writes: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM space_local_jobs \
                 WHERE space_id=? AND grant_hash=? AND kind='create' \
                   AND (local_id LIKE 'write:%' OR local_id LIKE 'edit:%' OR local_id LIKE 'retouch:%' OR local_id LIKE 'cells:%' OR local_id LIKE 'cut:%') \
                   AND (state='waiting_for_device' OR (state='running' AND lease_until <= datetime('now'))) \
                   AND expires_at > datetime('now')",
            )
            .bind(space)
            .bind(&grant_hash)
            .fetch_all(&mut *tx)
            .await?;
            let mut missing_writes = Vec::new();
            for write_id in pending_writes {
                if write_payload(&write_id).is_none() {
                    sqlx::query(
                        "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
                         WHERE id=? AND space_id=? \
                           AND (state='waiting_for_device' OR (state='running' AND lease_until <= datetime('now')))",
                    )
                    .bind(&write_id)
                    .bind(space)
                    .execute(&mut *tx)
                    .await?;
                    missing_writes.push(write_id);
                }
            }
            let claim_sql = format!(
                "UPDATE space_local_jobs \
                 SET state='running', lease_id=?, lease_until=datetime('now','+2 minutes'), attempts=attempts+1 \
                 WHERE id=(SELECT j.id FROM space_local_jobs j \
                     WHERE j.space_id=? AND j.grant_hash=? AND {VALID_ENTRY_J} \
                       AND (j.edit_region IS NULL OR ?) AND j.attempts < ? \
                       AND (j.kind='check' OR (j.kind='create' AND ? AND ? AND (? OR j.local_id NOT LIKE 'retouch:%') \
                                AND (? OR j.local_id NOT LIKE 'cut:%') \
                                AND (? OR (j.local_id NOT IN ('move','copy','trash') AND j.local_id NOT LIKE 'cells:%'))) OR (j.kind IN ('read','render') AND ?) OR (j.kind='look' AND ? AND ?) \
                            OR (j.kind IN ('frames','sound','extract') AND ? AND ?) \
                            OR (j.kind='verify' AND ? AND ?)) \
                       AND j.expires_at > datetime('now') \
                       AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=j.space_id AND g.token_hash=j.grant_hash) \
                       AND (j.state='waiting_for_device' OR (j.state='running' AND j.lease_until <= datetime('now'))) \
                     ORDER BY j.created_at,j.id LIMIT 1) \
                 RETURNING id,local_id,path,size,modified_at,kind,request,actor,parent_local_id"
            );
            let lease = Uuid::new_v4().to_string();
            let row = sqlx::query(&claim_sql)
                .bind(&lease)
                .bind(space)
                .bind(&grant_hash)
                .bind(req.supports_markdown_sections)
                .bind(MAX_ATTEMPTS)
                .bind(req.supports_create)
                .bind(req.bot_access)
                .bind(req.supports_video)
                .bind(req.supports_video_editing)
                .bind(req.supports_files)
                .bind(req.bot_access)
                .bind(req.supports_look)
                .bind(req.bot_access)
                .bind(req.supports_video)
                .bind(req.bot_access)
                .bind(req.supports_video_editing)
                .bind(req.bot_access)
                .fetch_optional(&mut *tx)
                .await?;
            let mut job = row
                .map(|row| -> Result<Value> {
                    let request: String = row.try_get("request")?;
                    Ok(json!({
                        "id": row.try_get::<String, _>("id")?,
                        "localId": row.try_get::<String, _>("local_id")?,
                        "parentLocalId": row.try_get::<Option<String>, _>("parent_local_id")?,
                        "path": row.try_get::<String, _>("path")?,
                        "size": row.try_get::<i64, _>("size")?,
                        "modifiedAt": row.try_get::<String, _>("modified_at")?,
                        "leaseId": lease,
                        "kind": row.try_get::<String, _>("kind")?,
                        "request": device_request(&request),
                        "actor": row.try_get::<String, _>("actor")?,
                    }))
                })
                .transpose()?;
            if let Some(claimed) = job.as_mut() {
                let change = claimed["localId"].as_str().and_then(change_of);
                if let Some(change) = change.filter(|_| claimed["kind"] == "create") {
                    let id = claimed["id"].as_str().unwrap_or_default().to_owned();
                    if let Some(write) = write_payload(&id) {
                        claimed[change] = write;
                    } else {
                        // Payload expired between check and claim; fail closed guarded by lease_id.
                        sqlx::query(
                            "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
                             WHERE id=? AND space_id=? AND lease_id=?",
                        )
                        .bind(&id)
                        .bind(space)
                        .bind(&lease)
                        .execute(&mut *tx)
                        .await?;
                        missing_writes.push(id);
                        job = None;
                    }
                }
            }
            tx.commit().await?;
            forget_many(&invalidated);
            forget_many(&expired);
            forget_many(&dead_lettered);
            if !invalidated.is_empty()
                || !expired.is_empty()
                || !dead_lettered.is_empty()
                || !missing_writes.is_empty()
            {
                notify_change();
            }
            Ok(Json(json!({"job":job})))
        }
        "renew" => {
            let id = req
                .job_id
                .ok_or_else(|| AppError::Validation("jobId required".into()))?;
            let lease = req
                .lease_id
                .ok_or_else(|| AppError::Validation("leaseId required".into()))?;
            let renew_sql = format!(
                "UPDATE space_local_jobs SET lease_until=datetime('now','+2 minutes') \
                 WHERE id=? AND space_id=? AND grant_hash=? AND kind IN ('read','render','create','look','frames','sound','extract','verify') \
                   AND state='running' AND lease_id=? AND lease_until>datetime('now') \
                   AND expires_at>datetime('now') \
                   AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) \
                   AND {VALID_ENTRY_UNQUALIFIED}"
            );
            let changed = sqlx::query(&renew_sql)
                .bind(id)
                .bind(space)
                .bind(&grant_hash)
                .bind(lease)
                .execute(pool)
                .await?
                .rows_affected();
            if changed == 0 {
                return Err(AppError::Conflict(
                    "job lease, grant, or revision is no longer valid".into(),
                ));
            }
            Ok(Json(json!({"ok":true})))
        }
        "complete" => {
            let id = req
                .job_id
                .ok_or_else(|| AppError::Validation("jobId required".into()))?;
            let lease = req
                .lease_id
                .ok_or_else(|| AppError::Validation("leaseId required".into()))?;
            let raw_result = req
                .result
                .ok_or_else(|| AppError::Validation("result required".into()))?;
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            let row = sqlx::query(
                "SELECT kind,path,local_id,request,edit_region,task_run_id FROM space_local_jobs WHERE id=? AND space_id=? AND grant_hash=?",
            )
            .bind(&id)
            .bind(space)
            .bind(&grant_hash)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::NotFound("local job".into()))?;
            let kind: String = row.try_get("kind")?;
            let path: String = row.try_get("path")?;
            let local_id: String = row.try_get("local_id")?;
            let request: String = row.try_get("request")?;
            let into = into_of(&request);
            let made = into.as_deref().unwrap_or(&path);
            let valid = (kind != "create"
                && matches!(raw_result.as_str(), "changed" | "unavailable"))
                || match kind.as_str() {
                    "check" => raw_result == "available",
                    "read" => {
                        raw_result == "failed"
                            || raw_result
                                .strip_prefix("text:")
                                .is_some_and(|text| text.len() <= MAX_READ_BYTES)
                    }
                    "look" => {
                        matches!(raw_result.as_str(), "failed" | "unsupported")
                            || raw_result == "seen"
                                && req
                                    .look
                                    .as_ref()
                                    .is_some_and(|look| look.picture.len() <= MAX_PICTURE_BYTES)
                    }
                    "frames" => {
                        raw_result == "failed"
                            || raw_result == "seen"
                                && req.film.as_ref().is_some_and(|film| {
                                    film.picture.len() <= MAX_PICTURE_BYTES
                                        && film.times.len() <= MAX_FRAMES
                                        && film.clips.len() <= MAX_FRAMES
                                })
                    }
                    "sound" => {
                        raw_result == "failed"
                            || raw_result == "heard"
                                && req
                                    .sound
                                    .as_ref()
                                    .is_some_and(|part| part.audio.len() <= MAX_PICTURE_BYTES)
                    }
                    "verify" => {
                        raw_result == "failed"
                            || raw_result == "decoded"
                                && req
                                    .scan
                                    .as_ref()
                                    .is_some_and(|scan| scan.valid_for(&request))
                    }
                    "extract" => {
                        raw_result == "failed" || raw_result == rushdino_video::sound_path(&path)
                    }
                    "render" => raw_result == "failed" || raw_result == format!("Render-{id}.mp4"),
                    "create" => raw_result == "failed" || raw_result == made,
                    _ => false,
                };
            if !valid
                || (raw_result != "failed"
                    && (row.try_get::<Option<String>, _>("edit_region")?.is_some()
                        || (kind == "create"
                            && row.try_get::<Option<String>, _>("task_run_id")?.is_some()))
                    && req.entry.as_ref().is_none_or(|entry| {
                        entry.path != path
                            || entry.modified_at.is_none()
                            || if local_id == "folder" {
                                entry.kind != super::kinds::FileKind::Folder
                            } else {
                                entry.size.is_none() || entry.kind == super::kinds::FileKind::Folder
                            }
                    }))
            {
                return Err(AppError::Validation("invalid local job receipt".into()));
            }
            let validated_entry = if let Some(entry) = req.entry.as_ref() {
                let entry_uuid = Uuid::parse_str(&entry.id)
                    .map_err(|_| AppError::Validation("invalid completed entry id".into()))?;
                if entry_uuid.to_string() != entry.id
                    || entry.path.len() > 4096
                    || super::files::clean_path(&entry.path)? != entry.path
                    || super::hybrid::is_sensitive_path(&entry.path)
                    || entry.size.is_some_and(|s| s > i64::MAX as u64)
                    || entry
                        .modified_at
                        .as_ref()
                        .is_some_and(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
                    || (entry.path != path && entry.path != raw_result)
                {
                    return Err(AppError::Validation(
                        "invalid completed entry metadata".into(),
                    ));
                }
                if canvas_child_root(&entry.path).is_none()
                    && !matches!(raw_result.as_str(), "failed" | "changed" | "unavailable")
                {
                    Some(entry)
                } else {
                    None
                }
            } else {
                None
            };
            let new_modified_at = match (
                kind.as_str(),
                req.modified_at
                    .as_deref()
                    .or_else(|| req.entry.as_ref().and_then(|e| e.modified_at.as_deref())),
            ) {
                ("read", Some(rev)) => {
                    if rev.is_empty() || rev.len() > 256 || rev.chars().any(char::is_control) {
                        return Err(AppError::Validation("invalid modifiedAt revision".into()));
                    }
                    Some(rev)
                }
                _ => None,
            };
            let brought = match kind.as_str() {
                "read" if raw_result.starts_with("text:") => {
                    let values = req.values.filter(|text| text.len() <= MAX_VALUES_BYTES);
                    let regions = req.regions.filter(|v| {
                        v.as_array().is_some_and(|a| a.len() <= 64) && payload_size(v) <= 32768
                    });
                    Some(
                        json!({ "text": raw_result, "lines": req.lines, "values": values, "regions":regions }),
                    )
                }
                "look" if raw_result == "seen" => req.look.map(|mut look| {
                    look.problems.truncate(MAX_PROBLEMS);
                    for problem in &mut look.problems {
                        *problem = one_line(problem, MAX_PROBLEM_CHARS);
                    }
                    json!(look)
                }),
                "frames" if raw_result == "seen" => req.film.map(|film| json!(film)),
                "sound" if raw_result == "heard" => req.sound.map(|part| json!(part)),
                "verify" if raw_result == "decoded" => req.scan.map(|scan| json!(scan)),
                _ => None,
            };
            if kind == "create" && raw_result == made && !req.notes.is_empty() {
                let notes = req.notes.iter().take(MAX_PROBLEMS);
                let notes: Vec<String> = notes.map(|n| one_line(n, MAX_PROBLEM_CHARS)).collect();
                remember_read(&notes_key(&id), json!({ "notes": notes }));
            }
            if kind == "create" && raw_result == "failed" {
                if let Some(conflict) = req.conflict.filter(|v| payload_size(v) <= 24576) {
                    remember_read(&notes_key(&id), json!({"conflict":conflict}));
                }
            }
            let stored_read_key;
            let result = if let Some(brought) = brought {
                let key = format!(
                    "read:{id}:{lease}:{}",
                    rushdino_common::digest::sha256_hex(brought.to_string())
                );
                if read_payload(&key).is_none() {
                    remember_read(&key, brought);
                    stored_read_key = Some(key.clone());
                } else {
                    stored_read_key = None;
                }
                key
            } else {
                stored_read_key = None;
                match req
                    .reason
                    .map(|reason| one_line(&reason, MAX_REASON_CHARS))
                    .filter(|reason| !reason.is_empty() && raw_result == "failed")
                {
                    Some(reason) => format!("{FAILED_BECAUSE}{reason}"),
                    None => raw_result,
                }
            };
            let complete_sql = format!(
                "UPDATE space_local_jobs \
                 SET state='completed', result=?, modified_at=COALESCE(?, modified_at) \
                 WHERE id=? AND space_id=? AND grant_hash=? AND state='running' \
                   AND lease_id=? AND lease_until > datetime('now') AND expires_at > datetime('now') \
                   AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) \
                   AND {VALID_ENTRY_UNQUALIFIED}"
            );
            let changed = sqlx::query(&complete_sql)
                .bind(&result)
                .bind(new_modified_at)
                .bind(&id)
                .bind(space)
                .bind(&grant_hash)
                .bind(&lease)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if changed == 0 {
                let existing: Option<String> = sqlx::query_scalar(
                    "SELECT result FROM space_local_jobs WHERE id=? AND space_id=? AND grant_hash=? AND state='completed' AND lease_id=? AND (task_run_id IS NULL OR EXISTS (SELECT 1 FROM live_task_jobs live WHERE live.id=space_local_jobs.id))",
                )
                .bind(&id)
                .bind(space)
                .bind(&grant_hash)
                .bind(&lease)
                .fetch_optional(&mut *tx)
                .await?;
                if existing.as_deref() != Some(&result) {
                    if let Some(key) = stored_read_key.as_deref() {
                        forget(key);
                    }
                    return Err(AppError::Conflict(
                        "job lease, grant, or revision is no longer valid".into(),
                    ));
                }
            } else if let Some(entry) = validated_entry {
                // Concurrent folder creation can converge on the same directory. Never
                // replace a newer catalog identity with a stale mkdir receipt.
                if local_id == "folder" && sqlx::query_scalar::<_,bool>(
                    "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND active=1
                     AND ((path=? COLLATE NOCASE AND local_id!=?) OR (local_id=? AND path!=?)))",
                ).bind(space).bind(&entry.path).bind(&entry.id).bind(&entry.id).bind(&entry.path)
                .fetch_one(&mut *tx).await? {
                    return Err(AppError::Conflict("Folder identity changed".into()));
                }
                // Upsert the completed catalog entry atomically with job completion so bots
                // immediately observe the new revision/path without waiting for a full rescan.
                sqlx::query(
                    "DELETE FROM space_local_entries \
                     WHERE space_id=? AND path=? AND local_id!=?",
                )
                .bind(space)
                .bind(&entry.path)
                .bind(&entry.id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "INSERT INTO space_local_entries \
                     (space_id, local_id, path, kind, size, modified_at, active) \
                     VALUES (?, ?, ?, ?, ?, ?, 1) \
                     ON CONFLICT(space_id, local_id) DO UPDATE SET \
                         path=excluded.path, kind=excluded.kind, size=excluded.size, \
                         modified_at=excluded.modified_at, active=1",
                )
                .bind(space)
                .bind(&entry.id)
                .bind(&entry.path)
                .bind(entry.kind.as_str())
                .bind(entry.size.map(|n| n as i64))
                .bind(&entry.modified_at)
                .execute(&mut *tx)
                .await?;
                if kind == "create" && result == entry.path && entry.modified_at.is_some() {
                    let updated=sqlx::query("UPDATE space_local_jobs SET edit_file_id=?,modified_at=? WHERE id=? AND (edit_file_id IS NULL OR edit_file_id=?)")
                    .bind(&entry.id).bind(&entry.modified_at).bind(&id).bind(&entry.id).execute(&mut *tx).await?;
                    if updated.rows_affected() != 1 {
                        return Err(AppError::Conflict("File identity changed".into()));
                    }
                    if local_id.starts_with("write:") {
                        sqlx::query("UPDATE task_artifact_access SET local_id=? WHERE local_id='' AND path=?
                            AND (task_id,revision) IN (SELECT t.task_id,t.revision FROM tasks t JOIN space_local_jobs j ON j.task_run_id=t.run_id WHERE j.id=?)")
                            .bind(&entry.id).bind(&entry.path).bind(&id).execute(&mut *tx).await?;
                    }
                    // Advance only receipts for disjoint sections across one verified,
                    // structure-preserving save. An external save breaks this chain.
                    if let Some(change) = req.changed_region.filter(|v| v["map_changed"] == false) {
                        sqlx::query("UPDATE task_artifact_results SET modified_at=?1 WHERE local_id=?2 AND path=?3
                            AND modified_at=?4 AND region!='' AND region!=?5 AND EXISTS(
                            SELECT 1 FROM space_local_jobs WHERE id=?6 AND edit_region=?5)")
                        .bind(&entry.modified_at).bind(&entry.id).bind(&entry.path)
                        .bind(change["previous_revision"].as_str()).bind(change["previous_id"].as_str())
                        .bind(&id).execute(&mut *tx).await?;
                    }
                    sqlx::query("INSERT OR REPLACE INTO task_artifact_results(task_id,revision,path,region,local_id,modified_at,operation_id)
                    SELECT a.task_id,a.revision,a.path,a.region,a.local_id,j.modified_at,j.operation_id
                    FROM active_artifact_access a JOIN space_local_jobs j ON a.run_id=j.task_run_id AND a.path=j.path
                    AND a.local_id=j.edit_file_id AND (a.region='' OR a.region=j.edit_region) WHERE j.id=?")
                    .bind(&id).execute(&mut *tx).await?;
                }
            }
            if let Err(err) = tx.commit().await {
                if let Some(key) = stored_read_key.as_deref() {
                    forget(key);
                }
                return Err(err.into());
            }
            if changed > 0 {
                if kind == "create" {
                    rushdino_agent::engine::task_runtime::signal();
                }
                if kind == "create" && change_of(&local_id).is_some() {
                    forget(&id);
                }
                notify_change();
            }
            Ok(Json(json!({"ok":true})))
        }
        _ => Err(AppError::Validation("unknown local job action".into())),
    }
}

#[cfg(test)]
#[path = "local_jobs_artifacts_tests.rs"]
mod artifacts_tests;

#[cfg(test)]
#[path = "local_jobs_file_tests.rs"]
mod file_tests;

#[cfg(test)]
#[path = "local_jobs_page_tests.rs"]
mod page_tests;

#[cfg(test)]
#[path = "local_jobs_video_tests.rs"]
mod video_tests;

#[cfg(test)]
pub(crate) use tests::PAYLOADS;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn request(action: &str, job: Option<&Value>) -> Request {
        Request {
            action: action.into(),
            token: "device-token".into(),
            job_id: job.map(|j| j["id"].as_str().unwrap().to_owned()),
            lease_id: job.map(|j| j["leaseId"].as_str().unwrap().to_owned()),
            result: job.map(|_| "available".into()),
            modified_at: None,
            entry: None,
            reason: None,
            lines: None,
            values: None,
            look: None,
            film: None,
            sound: None,
            scan: None,
            bot_access: false,
            supports_create: false,
            supports_markdown_sections: false,
            regions: None,
            conflict: None,
            changed_region: None,
            supports_look: false,
            supports_video: false,
            supports_video_editing: false,
            supports_files: false,
            notes: Vec::new(),
        }
    }

    /// The payload caches are one per process, and a test that fills them evicts what another
    /// test still has to read.
    pub(crate) static PAYLOADS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub(super) async fn complete(
        pool: &SqlitePool,
        job: &Value,
        result: &str,
        with: impl FnOnce(&mut Request),
    ) -> Result<()> {
        let mut done = request("complete", Some(job));
        done.result = Some(result.into());
        with(&mut done);
        execute(pool, "s", done).await.map(|_| ())
    }

    pub(super) async fn space_with_device_grant(temp: &tempfile::TempDir) -> SqlitePool {
        let pool = rushdino_common::db::open_and_migrate(&temp.path().join("test.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('s','Space','/test')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES ('s',?)")
            .bind(rushdino_common::digest::sha256_hex("device-token"))
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn disabled_plugins_block_new_jobs_but_preserve_pending_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES ('s','file','notes.md','doc',5,'rev'),('s','pdf','notes.pdf','pdf',5,'rev')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO installed_plugins (id,name,version,enabled,manifest_json) VALUES ('documents','Documents','1',0,'{}')").execute(&pool).await.unwrap();
        assert!(enqueue(&pool, "s", "notes.pdf", "pdf").await.is_err());
        enqueue(&pool, "s", "notes.md", "approved").await.unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query("INSERT INTO installed_plugins (id,name,version,enabled,manifest_json) VALUES ('space','Space','1',0,'{}')").execute(&pool).await.unwrap();
        assert!(enqueue(&pool, "s", "notes.md", "blocked").await.is_err());
        let receipt = execute(&pool, "s", request("complete", Some(&job)))
            .await
            .unwrap()
            .0;
        assert_eq!(receipt["ok"], true);
    }

    #[tokio::test]
    async fn claims_receipts_and_revocations_obey_job_state() {
        let _payloads = PAYLOADS.lock().await;
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES ('s','file','file.txt','text',5,'rev')").execute(&pool).await.unwrap();
        enqueue(&pool, "s", "file.txt", "done").await.unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        assert_eq!(job["localId"], "file");
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let _ = execute(&pool, "s", request("complete", Some(&job)))
            .await
            .unwrap();
        let _ = execute(&pool, "s", request("complete", Some(&job)))
            .await
            .unwrap();
        let mut different = request("complete", Some(&job));
        different.result = Some("changed".into());
        assert!(execute(&pool, "s", different).await.is_err());

        enqueue(&pool, "s", "file.txt", "lease").await.unwrap();
        let old = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query(
            "UPDATE space_local_jobs SET lease_until=datetime('now','-1 second') WHERE id=?",
        )
        .bind(old["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
        let renewed = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        assert_eq!(old["id"], renewed["id"]);
        assert_ne!(old["leaseId"], renewed["leaseId"]);
        assert!(execute(&pool, "s", request("complete", Some(&old)))
            .await
            .is_err());
        let _ = execute(&pool, "s", request("complete", Some(&renewed)))
            .await
            .unwrap();

        enqueue(&pool, "s", "file.txt", "cancel").await.unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        let mut stop = request("cancel", Some(&job));
        stop.token.clear();
        assert_eq!(
            execute(&pool, "s", stop).await.unwrap().0["state"],
            "cancelled"
        );
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());

        enqueue(&pool, "s", "file.txt", "stale").await.unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query("UPDATE space_local_entries SET modified_at='new' WHERE space_id='s'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());
        assert_eq!(
            status(&pool, "s", "stale").await.unwrap()["state"],
            "invalidated"
        );

        enqueue(&pool, "s", "file.txt", "revoked").await.unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query("DELETE FROM space_local_grants WHERE space_id='s'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());
        assert_eq!(
            status(&pool, "s", "revoked").await.unwrap()["state"],
            "invalidated"
        );
    }
    #[tokio::test]
    async fn content_jobs_require_grant_and_are_conversation_scoped() {
        let _payloads = PAYLOADS.lock().await;
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES ('s','file','file.txt','text',5,'rev')").execute(&pool).await.unwrap();
        enqueue_content(&pool, "s", "file.txt", "op", Content::READ, "bot", "chat")
            .await
            .unwrap();
        assert!(status(&pool, "s", "op").await.is_err());
        assert!(cancel(&pool, "s", "op").await.is_err());
        assert!(status_for(&pool, "s", "op", "other", "chat").await.is_err());
        assert!(cancel_for(&pool, "s", "op", "bot", "other").await.is_err());
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.bot_access = true;
        let job = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_eq!(job["kind"], "read");
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("text:hello".into());
        let _ = execute(&pool, "s", request("renew", Some(&job)))
            .await
            .unwrap();
        let _ = execute(&pool, "s", receipt).await.unwrap();
        assert_eq!(
            status_for(&pool, "s", "op", "bot", "chat").await.unwrap()["result"],
            "text:hello"
        );
        let stored: String =
            sqlx::query_scalar("SELECT result FROM space_local_jobs WHERE operation_id='op'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(stored.starts_with("read:") && !stored.contains("hello"));
        let write = |rev: &str| {
            save_file(
                &pool,
                "s",
                "file.txt",
                "save",
                Creation::Text {
                    content: "replacement text".into(),
                    revision: Some(rev.into()),
                },
                "bot",
                "chat",
                EditScope {
                    origin_run_id: Some("direct".into()),
                    ..Default::default()
                },
            )
        };
        assert!(write("stale").await.is_err());
        write("rev").await.unwrap();
        let attribution: (String, Option<String>) = sqlx::query_as(
            "SELECT origin_run_id,task_run_id FROM space_local_jobs WHERE operation_id='save'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(attribution, ("direct".into(), None));
        let mut claim = request("claim", None);
        claim.supports_create = true;
        assert!(execute(&pool, "s", claim).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.supports_create = true;
        claim.bot_access = true;
        let claimed = execute(&pool, "s", claim).await.unwrap().0;
        assert_eq!(claimed["job"]["write"]["content"], "replacement text");
        assert_eq!(claimed["job"]["write"]["revision"], "rev");
        assert!(!claimed["job"]["localId"]
            .as_str()
            .unwrap()
            .contains("replacement"));
        let mut stop = request("cancel", Some(&job));
        stop.token.clear();
        assert_eq!(
            execute(&pool, "s", stop).await.unwrap().0,
            json!({"ok":true,"state":"completed"})
        );
    }
    #[tokio::test]
    async fn create_jobs_are_scoped_and_require_a_capable_device() {
        let _payloads = PAYLOADS.lock().await;
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind) VALUES ('s','dir','dir','folder')").execute(&pool).await.unwrap();
        let create = || {
            enqueue_create(
                &pool,
                "s",
                "dir/Theme.song",
                "op",
                Creation::Template("song"),
                "bot",
                "chat",
            )
        };
        let original = create().await.unwrap();
        assert_eq!(create().await.unwrap()["id"], original["id"]);
        assert!(enqueue_create(
            &pool,
            "s",
            "dir/Other.song",
            "op",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(status_for(&pool, "s", "op", "other", "chat").await.is_err());
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.supports_create = true;
        assert!(execute(&pool, "s", claim).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.supports_create = true;
        claim.bot_access = true;
        let job = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_eq!(job["localId"], "song");
        assert_eq!(job["kind"], "create");
        let _ = execute(&pool, "s", request("renew", Some(&job)))
            .await
            .unwrap();
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("dir/wrong.song".into());
        assert!(execute(&pool, "s", receipt).await.is_err());
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("dir/Theme.song".into());
        let _ = execute(&pool, "s", receipt).await.unwrap();
        assert_eq!(
            status_for(&pool, "s", "op", "bot", "chat").await.unwrap()["state"],
            "completed"
        );
        assert!(enqueue_create(
            &pool,
            "s",
            "missing/Theme.song",
            "bad",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(enqueue_create(
            &pool,
            "s",
            "../Theme.song",
            "bad",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn canvas_children_payload_eviction_and_validation_work() {
        let _payloads = PAYLOADS.lock().await;
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,active) \
             VALUES ('s','c1','App.canvas','canvas',1),('s','f1','clip.mp4','footage',1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO space_local_catalogs(space_id,device_name,last_seen) \
             VALUES ('s','Mac',datetime('now'))",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Reject sensitive paths, colons, invalid kind="file" extensions, and non-.rdvideo renders.
        for bad in [
            "secret.txt",
            "a:b.md",
            "credentials.json",
            "App.canvas/a.key",
        ] {
            assert!(enqueue_create(
                &pool,
                "s",
                bad,
                "bad-op",
                Creation::Template("file"),
                "bot",
                "chat"
            )
            .await
            .is_err());
        }
        assert!(enqueue_create(
            &pool,
            "s",
            "Bad.rdvideo",
            "bad-ext",
            Creation::Template("file"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(enqueue_create(
            &pool,
            "s",
            "Bad.canvas",
            "bad-ext2",
            Creation::Template("file"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(enqueue_content(
            &pool,
            "s",
            "clip.mp4",
            "bad-render",
            Content::Render,
            "bot",
            "chat"
        )
        .await
        .is_err());

        // Canvas child create: allowed for svg_frame, folder, file, write:*; rejected for video.
        assert!(enqueue_create(
            &pool,
            "s",
            "App.canvas/sub/Clip.rdvideo",
            "c-bad",
            Creation::Template("video"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        let svg = enqueue_create(
            &pool,
            "s",
            "App.canvas/sub/Home.svg",
            "c-svg",
            Creation::Template("svg_frame"),
            "bot",
            "chat",
        )
        .await
        .unwrap();
        assert_eq!(svg["kind"], "create");

        // Canvas child read uses local_id="canvas-child", validates against canvas root,
        // and persists modifiedAt on completion.
        let read_job = enqueue_content(
            &pool,
            "s",
            "App.canvas/sub/Home.svg",
            "c-read",
            Content::READ,
            "bot",
            "chat",
        )
        .await
        .unwrap();
        assert_eq!(read_job["kind"], "read");
        assert!(pending(&pool, "s", Some("App.canvas/sub/Home.svg"))
            .await
            .unwrap()
            .is_some());
        let mut claim = request("claim", None);
        claim.bot_access = true;
        claim.supports_create = false;
        let claimed = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_eq!(claimed["localId"], "canvas-child");
        let _ = execute(&pool, "s", request("renew", Some(&claimed)))
            .await
            .unwrap();
        let mut complete = request("complete", Some(&claimed));
        complete.result = Some("text:<svg/>".into());
        complete.modified_at = Some("2026-12-22T01:02:03Z".into());
        let _ = execute(&pool, "s", complete).await.unwrap();
        let st = status_for(&pool, "s", "c-read", "bot", "chat")
            .await
            .unwrap();
        assert_eq!(st["modifiedAt"], "2026-12-22T01:02:03Z");
        assert_eq!(st["result"], "text:<svg/>");
        assert_eq!(st["kind"], "read");
        // Idempotent retry of completed canvas-child read does not conflict on modifiedAt.
        let retried = enqueue_content(
            &pool,
            "s",
            "App.canvas/sub/Home.svg",
            "c-read",
            Content::READ,
            "bot",
            "chat",
        )
        .await
        .unwrap();
        assert_eq!(retried["id"], st["id"]);

        // Write payload: TTL ~10m, repopulated on retry, invalidated if missing at claim.
        let w = enqueue_create(
            &pool,
            "s",
            "App.canvas/sub/Home.svg",
            "c-write",
            Creation::Text {
                content: "<svg>v2</svg>".into(),
                revision: Some("2026-12-22T01:02:03Z".into()),
            },
            "bot",
            "chat",
        )
        .await
        .unwrap();
        let wid = w["id"].as_str().unwrap().to_owned();
        let expires_delta: i64 = sqlx::query_scalar(
            "SELECT CAST((julianday(expires_at) - julianday('now')) * 86400 AS INTEGER) \
             FROM space_local_jobs WHERE id=?",
        )
        .bind(&wid)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(expires_delta > 500 && expires_delta <= 605);
        forget(&wid);
        assert!(payload(&wid).is_none());
        // Idempotent retry while waiting_for_device repopulates PAYLOADS.
        let _ = enqueue_create(
            &pool,
            "s",
            "App.canvas/sub/Home.svg",
            "c-write",
            Creation::Text {
                content: "<svg>v2</svg>".into(),
                revision: Some("2026-12-22T01:02:03Z".into()),
            },
            "bot",
            "chat",
        )
        .await
        .unwrap();
        assert!(payload(&wid).is_some());
        // Forget again before claim -> job invalidated, never handed "write": null.
        forget(&wid);
        let mut claim = request("claim", None);
        claim.bot_access = true;
        claim.supports_create = true;
        let next = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_ne!(next["id"], wid);
        assert_eq!(
            status_for(&pool, "s", "c-write", "bot", "chat")
                .await
                .unwrap()["state"],
            "invalidated"
        );

        // Non-read job result starting with "read:" is NOT rewritten by status_inner.
        sqlx::query(
            "INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,kind,actor,conversation,state,result) \
             VALUES ('nr','s','nr-op','create','read:note.md',0,'',?,'create','bot','chat','completed','read:note.md')",
        )
        .bind(rushdino_common::digest::sha256_hex("device-token"))
        .execute(&pool)
        .await
        .unwrap();
        let nr = status_for(&pool, "s", "nr-op", "bot", "chat")
            .await
            .unwrap();
        assert_eq!(nr["result"], "read:note.md");
        assert_eq!(nr["kind"], "create");
    }

    #[tokio::test]
    async fn completed_read_retry_inline_entry_dead_letter_and_mission_scope_work() {
        let _payloads = PAYLOADS.lock().await;
        let temp = tempfile::tempdir().unwrap();
        let pool = space_with_device_grant(&temp).await;
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at,active) \
             VALUES ('s','f1','note.md','doc',5,'rev1',1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id) \
             VALUES ('sf1','s','note.md','conv-sf1','space-file-sf1')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Peer enqueues read job; Main under same mission can inspect/cancel; outsider cannot.
        enqueue_content(
            &pool,
            "s",
            "note.md",
            "op-read",
            Content::READ,
            "scout",
            "inbox-scout@conv-sf1",
        )
        .await
        .unwrap();
        assert!(status_for_mission(
            &pool,
            "s",
            "op-read",
            "main",
            "conv-sf1",
            Some("space-file-sf1")
        )
        .await
        .is_ok());
        assert!(status_for_mission(
            &pool,
            "s",
            "op-read",
            "main",
            "other-conv",
            Some("space-file-other")
        )
        .await
        .is_err());

        let mut claim = request("claim", None);
        claim.bot_access = true;
        let job = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        let mut complete = request("complete", Some(&job));
        complete.result = Some("text:hello".into());
        let _ = execute(&pool, "s", complete).await.unwrap();

        // File is subsequently modified to rev2; retrying completed read op-read succeeds!
        sqlx::query(
            "UPDATE space_local_entries SET modified_at='rev2', size=9 WHERE local_id='f1'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let retried = enqueue_content(
            &pool,
            "s",
            "note.md",
            "op-read",
            Content::READ,
            "scout",
            "inbox-scout@conv-sf1",
        )
        .await
        .unwrap();
        assert_eq!(retried["state"], "completed");
        assert_eq!(retried["result"], "text:hello");

        // Inline entry upsert on write completion updates space_local_entries atomically.
        let w = enqueue_create(
            &pool,
            "s",
            "created.md",
            "op-create",
            Creation::Text {
                content: "hi".into(),
                revision: None,
            },
            "main",
            "conv-sf1",
        )
        .await
        .unwrap();
        let wid = w["id"].as_str().unwrap().to_owned();
        // Simulate expired lease: retry repopulates WRITE_PAYLOADS!
        sqlx::query(
            "UPDATE space_local_jobs SET state='running', lease_id='old', lease_until=datetime('now','-10 seconds') WHERE id=?",
        )
        .bind(&wid)
        .execute(&pool)
        .await
        .unwrap();
        forget(&wid);
        assert!(write_payload(&wid).is_none());
        let _ = enqueue_create(
            &pool,
            "s",
            "created.md",
            "op-create",
            Creation::Text {
                content: "hi".into(),
                revision: None,
            },
            "main",
            "conv-sf1",
        )
        .await
        .unwrap();
        assert!(write_payload(&wid).is_some());

        let mut claim = request("claim", None);
        claim.bot_access = true;
        claim.supports_create = true;
        let wjob = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        let new_local_id = Uuid::new_v4().to_string();
        let mut wcomplete = request("complete", Some(&wjob));
        wcomplete.result = Some("created.md".into());
        wcomplete.entry = Some(CompletedEntry {
            id: new_local_id.clone(),
            path: "created.md".into(),
            kind: super::super::kinds::FileKind::Doc,
            size: Some(2),
            modified_at: Some("2026-12-22T02:00:00Z".into()),
        });
        let _ = execute(&pool, "s", wcomplete).await.unwrap();
        let (stored_id, stored_rev): (String, Option<String>) = sqlx::query_as(
            "SELECT local_id, modified_at FROM space_local_entries WHERE space_id='s' AND path='created.md' AND active=1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stored_id, new_local_id);
        assert_eq!(stored_rev.as_deref(), Some("2026-12-22T02:00:00Z"));

        // Dead-letter at 5 attempts.
        enqueue(&pool, "s", "note.md", "op-retry").await.unwrap();
        sqlx::query("UPDATE space_local_jobs SET attempts=5 WHERE operation_id='op-retry'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let st = status(&pool, "s", "op-retry").await.unwrap();
        assert_eq!(st["state"], "invalidated");
        assert_eq!(st["result"], "max_attempts_exceeded");

        // READ_PAYLOADS LRU never returns 409 even past 128 entries.
        for i in 0..140 {
            remember_read(&format!("read:test:{i}"), json!("text:ok"));
        }
        assert!(READ_PAYLOADS.lock().unwrap().entries.len() <= READ_MAX_SLOTS);
        assert!(read_payload("read:test:0").is_none());
        assert!(read_payload("read:test:139").is_some());
    }
}
