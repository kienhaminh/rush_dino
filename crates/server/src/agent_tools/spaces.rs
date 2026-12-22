//! Device-backed Space operations. Only metadata and job receipts are durable.
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::spaces::{kinds::NewFileKind, SpaceStore};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpaceAction {
    /// Queue a metadata-only availability check on the linked device. Requires path and operation_id.
    EnqueueLocalCheck,
    /// Read linked text (up to 32 KiB). Requires path and operation_id.
    EnqueueLocalRead,
    /// Render a linked .rdvideo project on the owner's computer. Requires path and operation_id.
    EnqueueLocalRender,
    /// Get a queued job and its result using operation_id.
    LocalJobStatus,
    /// Cancel a queued or running job using operation_id.
    CancelLocalJob,
    /// The desktop Space.
    ListSpaces,
    /// Resolve the current Space or ensure the personal Space for a delivery with no specified destination. Use its id as space_id.
    DefaultSpace,
    /// The Space's tree: folders and files with kinds (a `*.canvas` folder is one canvas).
    ListFiles,
    /// Queue a text read on the desktop.
    ReadFile,
    /// Queue a UTF-8 save. Replacing a file requires expected_modified_at.
    WriteFile,
    /// Make a folder.
    CreateFolder,
    /// Make an empty named file or initialize a canvas, svg_frame, song or doc from its template.
    CreateFile,
}

/// Default bounded long-poll wait for `local_job_status` when `wait_ms` is omitted.
const DEFAULT_STATUS_WAIT_MS: u64 = 3_000;

impl SpaceAction {
    pub fn is_read_only(&self) -> bool {
        match self {
            Self::ListSpaces
            | Self::DefaultSpace
            | Self::ListFiles
            | Self::ReadFile
            | Self::EnqueueLocalRead
            | Self::EnqueueLocalCheck
            | Self::LocalJobStatus => true,
            Self::WriteFile
            | Self::CreateFile
            | Self::CreateFolder
            | Self::EnqueueLocalRender
            | Self::CancelLocalJob => false,
        }
    }

    pub fn blocks_provisional_routine(&self) -> bool {
        !self.is_read_only()
    }

    pub fn is_status_poll(&self) -> bool {
        matches!(self, Self::LocalJobStatus)
    }
}

fn parse_action(args: &Value) -> Option<SpaceAction> {
    serde_json::from_value(args.get("action")?.clone()).ok()
}

#[derive(Deserialize, JsonSchema)]
pub struct SpaceArgs {
    /// Operation to run
    pub action: SpaceAction,
    /// Destination Space. A Space file's team chat and its delegated turns default to their own Space.
    pub space_id: Option<String>,
    /// Path relative to My Space, e.g. notes.md.
    pub path: Option<String>,
    /// Full new text of the file (write_file). A `*.song` file is JSON in format rushdino.song
    /// v1: title, language, key, meter, tempo, sections {name, startBar, bars}, notes {bar, beat, pitch, duration,
    /// syllable}, chords {bar, beat, symbol}, style, tracks {part, instrument, volume, mute,
    /// solo}. Bars and beats start at 1, duration is in beats, and pitch is a name like C4 or
    /// null for a rest. Instruments are General MIDI program numbers. A drum track holds one bar,
    /// repeated through the song, in steps {kick, snare, hat}: arrays of exactly 16 booleans; a
    /// row of any other length is not played. Read the song before editing, preserve other
    /// fields, and use the read revision. On conflict, reread and merge the edit.
    pub content: Option<String>,
    /// `modified_at` from your last completed `local_job_status` response for this path; required
    /// to replace an existing file (write_file)
    pub expected_modified_at: Option<String>,
    /// Destination folder relative to My Space root (create_folder or create_file); omit for root.
    pub parent: Option<String>,
    /// New folder or file name (create_folder, create_file); the kind's extension is added
    pub name: Option<String>,
    /// file (exact filename), canvas, svg_frame (inside a canvas or page), song, video or doc (create_file)
    pub kind: Option<NewFileKind>,
    /// Stable unique ID for retrying the same device job. Generated for local creation if omitted.
    pub operation_id: Option<String>,
    /// Optional bounded long-poll wait in milliseconds for `local_job_status` (default 3000, capped at 10000; pass 0 for immediate return).
    pub wait_ms: Option<u64>,
}

pub struct SpaceTool {
    store: SpaceStore,
}

impl SpaceTool {
    pub(crate) fn new(store: SpaceStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl TypedTool for SpaceTool {
    type Args = SpaceArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::SPACE;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
    }

    /// The operator's Spaces stay out of turns started by an outside channel's message
    /// or fenced to a server folder.
    fn offered(&self, ctx: &ToolContext) -> bool {
        let space_allowed = match ctx.space_binding {
            rushdino_agent::SpaceBinding::DesktopSpace { .. }
            | rushdino_agent::SpaceBinding::None => true,
            rushdino_agent::SpaceBinding::LegacyPinnedFolder { .. } => false,
        };
        rushdino_agent::channel_turn::channel_of_context(ctx).is_none()
            && ctx.telegram_card_dm_id.is_none()
            && ctx.channel_receipt_id.is_none()
            && !ctx.channel_group
            && space_allowed
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        parse_action(args).is_some_and(|a| a.is_read_only())
    }

    fn allows_in_read_only_subagent(&self, args: &Value) -> bool {
        parse_action(args).is_some_and(|a| a.is_read_only())
    }

    fn blocks_provisional_routine(&self, args: &Value) -> bool {
        parse_action(args).is_some_and(|a| a.blocks_provisional_routine())
    }

    fn is_status_poll(&self, args: &Value) -> bool {
        parse_action(args).is_some_and(|a| a.is_status_poll())
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        // Spaces and entries are HTTP records, serialized in camelCase.
        self.run(ctx, args).await.map(snake_case_keys)
    }
}

fn space_file_link(space_id: &str, path: &str) -> String {
    let encoded: String = path
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("rushdino://space/{space_id}/{encoded}")
}

fn attach_space_link(space_id: &str, job: &mut Value, include_link: bool) {
    job["spaceId"] = json!(space_id);
    if !include_link {
        return;
    }
    let job_path = job["path"].as_str().map(str::to_owned);
    if let Some(path) = job_path.as_deref().filter(|p| !p.is_empty()) {
        job["link"] = json!(space_file_link(space_id, path));
    }
    if job["state"].as_str() == Some("completed") {
        let kind = job["kind"].as_str();
        if let Some(result) = job["result"].as_str().filter(|p| !p.is_empty()) {
            let is_render_output = kind == Some("render")
                && !matches!(result, "available" | "failed" | "changed" | "unavailable");
            let is_create_output =
                kind == Some("create") && result != "failed" && Some(result) != job_path.as_deref();
            if is_render_output || is_create_output {
                job["resultLink"] = json!(space_file_link(space_id, result));
            }
        }
    }
}

fn spotlight_read_result(ctx: &ToolContext, job: &mut Value) {
    if job["kind"].as_str() != Some("read") {
        return;
    }
    if let Some(body) = job["result"].as_str().and_then(|s| s.strip_prefix("text:")) {
        ctx.source_reads.record_outside("space");
        job["result"] = json!(format!(
            "text:{}",
            rushdino_security::spotlight::wrap("space", body)
        ));
    }
}

impl SpaceTool {
    async fn run(&self, ctx: &ToolContext, args: SpaceArgs) -> Result<Value> {
        if matches!(args.action, SpaceAction::ListSpaces) {
            return Ok(json!({ "items": self.store.spaces_for_turn(ctx).await? }));
        }
        if matches!(args.action, SpaceAction::DefaultSpace) {
            return Ok(json!({ "space": self.store.default_space_for_turn(ctx).await? }));
        }
        let id = self
            .store
            .space_for_turn(ctx, args.space_id.clone())
            .await?;
        let bot = ctx.actor_or_main().to_owned();
        match args.action {
            SpaceAction::ListSpaces | SpaceAction::DefaultSpace => unreachable!("handled above"),
            SpaceAction::ReadFile
            | SpaceAction::EnqueueLocalCheck
            | SpaceAction::EnqueueLocalRead
            | SpaceAction::EnqueueLocalRender
            | SpaceAction::LocalJobStatus
            | SpaceAction::CancelLocalJob => {
                if matches!(
                    args.action,
                    SpaceAction::EnqueueLocalRender | SpaceAction::CancelLocalJob
                ) {
                    self.store.check_turn_may_change(ctx, &id).await?;
                } else {
                    self.store.check_turn_may_read(ctx, &id).await?;
                }
                let operation = if matches!(args.action, SpaceAction::ReadFile) {
                    args.operation_id
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
                } else {
                    require_non_empty(args.operation_id, "operation_id")?
                };
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                match args.action {
                    SpaceAction::ReadFile
                    | SpaceAction::EnqueueLocalRead
                    | SpaceAction::EnqueueLocalRender => {
                        if chat.trim().is_empty() {
                            return Err(AppError::Validation(
                                "Local content requires a chat".into(),
                            ));
                        }
                        let kind = if matches!(
                            args.action,
                            SpaceAction::ReadFile | SpaceAction::EnqueueLocalRead
                        ) {
                            "read"
                        } else {
                            "render"
                        };
                        let path = require_non_empty(args.path, "path")?;
                        let mut job = crate::spaces::local_jobs::enqueue_content(
                            self.store.pool(),
                            &id,
                            &path,
                            &operation,
                            kind,
                            &bot,
                            chat,
                        )
                        .await?;
                        job["operationId"] = json!(operation);
                        spotlight_read_result(ctx, &mut job);
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    SpaceAction::EnqueueLocalCheck => {
                        let path = require_non_empty(args.path, "path")?;
                        let mut job = crate::spaces::local_jobs::enqueue(
                            self.store.pool(),
                            &id,
                            &path,
                            &operation,
                        )
                        .await?;
                        job["operationId"] = json!(operation);
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    SpaceAction::LocalJobStatus => {
                        let wait_ms = args.wait_ms.unwrap_or(DEFAULT_STATUS_WAIT_MS);
                        let mut job = if wait_ms > 0 {
                            crate::spaces::local_jobs::wait_for_job_completion(
                                self.store.pool(),
                                &id,
                                &operation,
                                &bot,
                                chat,
                                ctx.mission_id.as_deref(),
                                wait_ms,
                            )
                            .await?
                        } else {
                            crate::spaces::local_jobs::status_for_mission(
                                self.store.pool(),
                                &id,
                                &operation,
                                &bot,
                                chat,
                                ctx.mission_id.as_deref(),
                            )
                            .await?
                        };
                        spotlight_read_result(ctx, &mut job);
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    SpaceAction::CancelLocalJob => {
                        let mut job = crate::spaces::local_jobs::cancel_for_mission(
                            self.store.pool(),
                            &id,
                            &operation,
                            &bot,
                            chat,
                            ctx.mission_id.as_deref(),
                        )
                        .await?;
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    _ => unreachable!(),
                }
            }
            SpaceAction::ListFiles => {
                self.store.check_turn_may_read(ctx, &id).await?;
                self.store.tree(&id).await
            }
            SpaceAction::WriteFile => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                let path = require_non_empty(args.path, "path")?;
                if path.to_ascii_lowercase().ends_with(".rdvideo") {
                    return Err(AppError::Validation(
                        "video projects must be changed with typed video edits".into(),
                    ));
                }
                let content = args
                    .content
                    .ok_or_else(|| AppError::Validation("content is required".into()))?;
                let operation = args
                    .operation_id
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let mut job = crate::spaces::local_jobs::enqueue_create(
                    self.store.pool(),
                    &id,
                    &path,
                    &operation,
                    crate::spaces::local_jobs::Creation::Text {
                        content,
                        revision: args.expected_modified_at,
                    },
                    &bot,
                    chat,
                )
                .await?;
                job["operationId"] = json!(operation);
                attach_space_link(&id, &mut job, true);
                Ok(job)
            }
            SpaceAction::CreateFolder | SpaceAction::CreateFile => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                let name = require_non_empty(args.name, "name")?;
                let kind = if matches!(args.action, SpaceAction::CreateFolder) {
                    None
                } else {
                    Some(
                        args.kind
                            .ok_or_else(|| AppError::Validation("kind is required".into()))?,
                    )
                };
                if name.contains(['/', '\\']) || name.starts_with('.') {
                    return Err(AppError::Validation(
                        "Use a single visible file or folder name".into(),
                    ));
                }
                let template = match kind {
                    None => "folder",
                    Some(NewFileKind::Canvas) => "canvas",
                    Some(NewFileKind::Video) => "video",
                    Some(NewFileKind::Song) => "song",
                    Some(NewFileKind::SvgFrame) => "svg_frame",
                    Some(NewFileKind::Doc) => "doc",
                    Some(NewFileKind::File) => "file",
                };
                let parent = args.parent.as_deref().unwrap_or("").trim_matches('/');
                let leaf = kind.map_or_else(
                    || name.clone(),
                    |k| crate::spaces::kinds::with_extension(&name, k),
                );
                let path = if parent.is_empty() {
                    leaf
                } else {
                    format!("{parent}/{leaf}")
                };
                let operation = args
                    .operation_id
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let mut job = crate::spaces::local_jobs::enqueue_create(
                    self.store.pool(),
                    &id,
                    &path,
                    &operation,
                    crate::spaces::local_jobs::Creation::Template(template),
                    &bot,
                    chat,
                )
                .await?;
                job["operationId"] = json!(operation);
                attach_space_link(
                    &id,
                    &mut job,
                    matches!(args.action, SpaceAction::CreateFile),
                );
                Ok(job)
            }
        }
    }
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
