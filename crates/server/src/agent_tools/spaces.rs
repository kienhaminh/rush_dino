//! Device-backed Space operations. Only metadata and job receipts are durable.
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::spaces::{
    browse::{Browse, Kind},
    kinds::NewFileKind,
    local_jobs::{self, CellEdit, Content, Creation, TextEdit},
    SpaceStore,
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpaceAction {
    /// Queue a metadata-only availability check on the linked device. Requires path and operation_id.
    EnqueueLocalCheck,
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
    /// List one folder in the last desktop catalog.
    List,
    /// Search the catalog recursively by path fragment or kind.
    Search,
    /// Queue a read on the desktop of a text, PDF or Office file.
    ReadFile,
    /// Queue a UTF-8 save. Replacing a file requires expected_modified_at.
    WriteFile,
    /// Queue replacements of exact passages in a text, Word or PowerPoint file, or new cells of an
    /// Excel file.
    EditFile,
    /// Queue a rename of a file, folder, canvas or deck, or its move to another folder.
    MoveFile,
    /// Queue a copy of a file, folder, canvas or deck, or its export as another kind of file.
    CopyFile,
    /// Queue a move of a file, folder, canvas or deck to the Trash.
    DeleteFile,
    /// See a page (.html, .svg) as it runs on the desktop, with its script errors, or one of a PDF.
    ViewPage,
    /// Make a folder.
    CreateFolder,
    /// Make an empty named file or initialize a canvas, slides, svg_frame, song or doc from its template.
    CreateFile,
}

/// Bounded wait for device receipts, including saves made in direct chat.
const DEFAULT_STATUS_WAIT_MS: u64 = 3_000;
/// `view_page` waits for the picture itself: it can only be shown with the call that asked.
const DEFAULT_VIEW_WAIT_MS: u64 = 10_000;
const VIEW_WIDTH: u32 = 1280;
const VIEW_HEIGHT: u32 = 900;
const PAPER_HEIGHT: u32 = 1920;

impl SpaceAction {
    pub fn is_read_only(&self) -> bool {
        match self {
            Self::ListSpaces
            | Self::DefaultSpace
            | Self::List
            | Self::Search
            | Self::ReadFile
            | Self::ViewPage
            | Self::EnqueueLocalCheck
            | Self::LocalJobStatus => true,
            Self::WriteFile
            | Self::EditFile
            | Self::MoveFile
            | Self::CopyFile
            | Self::DeleteFile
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
    /// Case-insensitive name or path fragment (search).
    pub query: Option<String>,
    /// next_cursor from the previous list or search with the same arguments.
    pub cursor: Option<String>,
    /// Full new text of the file (write_file). A `*.song` file is JSON in format rushdino.song
    /// v1: title, language, key, meter, tempo, sections {name, startBar, bars}, notes {bar, beat, pitch, duration,
    /// syllable}, chords {bar, beat, symbol}, style, tracks {part, instrument, volume, mute,
    /// solo}. Bars and beats start at 1, duration is in beats, and pitch is a name like C4 or
    /// null for a rest. Instruments are General MIDI program numbers. A drum track holds one bar,
    /// repeated through the song, in steps {kick, snare, hat}: arrays of exactly 16 booleans; a
    /// row of any other length is not played. Read the song before editing, preserve other
    /// fields, and use the read revision. On conflict, reread and merge the edit.
    pub content: Option<String>,
    /// Replacements for edit_file, applied in order to the file as it is then; if one fails none is
    /// written
    pub edits: Option<Vec<TextEdit>>,
    pub file_id: Option<String>,
    pub region_id: Option<String>,
    pub region_hash: Option<String>,
    pub base_revision: Option<String>,
    /// What to put into the cells of an .xlsx file, by cell (edit_file)
    pub cells: Option<Vec<CellEdit>>,
    /// New path relative to My Space, with the name and ending (move_file, copy_file)
    pub to: Option<String>,
    /// Line to start reading from (read_file; 0-indexed, default 0)
    pub offset: Option<u64>,
    /// Maximum number of lines to read (read_file; default as many as fit in 32 KiB)
    #[schemars(range(min = 1))]
    pub limit: Option<u64>,
    /// Window width in CSS pixels (view_page; default 1280, a phone is about 390)
    #[schemars(range(min = 240, max = 1920))]
    pub width: Option<u32>,
    /// Window height in CSS pixels (view_page; default 900)
    #[schemars(range(min = 240, max = 1920))]
    pub height: Option<u32>,
    /// How far down the page to look, in CSS pixels (view_page; default 0)
    pub top: Option<u32>,
    /// Page of a PDF to look at (view_page; default 1), or the page, slide or sheet of a PDF or
    /// Office file to read from (read_file), from 1
    #[schemars(range(min = 1))]
    pub page: Option<u32>,
    /// `modified_at` from your last completed `local_job_status` response for this path; required
    /// to replace an existing file (write_file)
    pub expected_modified_at: Option<String>,
    /// Destination folder relative to My Space root (create_folder or create_file); omit for root.
    pub parent: Option<String>,
    /// New folder or file name (create_folder, create_file); the kind's extension is added
    pub name: Option<String>,
    /// file (exact filename), canvas, slides, svg_frame (inside a canvas or page), song, video or doc (create_file)
    pub kind: Option<Kind>,
    /// Stable unique ID for retrying the same device job. Generated for local creation if omitted.
    pub operation_id: Option<String>,
    /// Optional wait in milliseconds for direct saves, `local_job_status` (default 3000) and `view_page`
    /// (default 10000). Cap 60000 for running renders, 10000 otherwise. Zero returns immediately.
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

    fn offered(&self, ctx: &ToolContext) -> bool {
        reaches_spaces(ctx)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        parse_action(args).is_some_and(|a| a.is_read_only())
    }

    fn allows_read_only(&self, args: &Value) -> bool {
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

/// The operator's Spaces stay out of turns started by an outside channel's message or fenced to
/// a server folder.
pub(super) fn reaches_spaces(ctx: &ToolContext) -> bool {
    let space_allowed = match ctx.space_binding {
        rushdino_agent::SpaceBinding::DesktopSpace { .. } | rushdino_agent::SpaceBinding::None => {
            true
        }
        rushdino_agent::SpaceBinding::LegacyPinnedFolder { .. } => false,
    };
    rushdino_agent::channel_turn::channel_of_context(ctx).is_none()
        && ctx.telegram_card_dm_id.is_none()
        && ctx.channel_receipt_id.is_none()
        && !ctx.channel_group
        && space_allowed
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

pub(super) fn attach_space_link(space_id: &str, job: &mut Value, include_link: bool) {
    job["spaceId"] = json!(space_id);
    // Bots took it for the operation_id, which every action asks for.
    if let Some(job) = job.as_object_mut() {
        job.remove("id");
    }
    if !include_link {
        return;
    }
    let is_done = job["state"] == "completed" && job["result"] != "failed";
    if !is_done || matches!(job["result"].as_str(), Some("changed" | "unavailable")) {
        return;
    }
    let job_path = match job["kind"].as_str() {
        // What there is to open is what was made of it, or nothing any more.
        Some("trash") if is_done => None,
        Some("move" | "copy") if is_done => job["result"].as_str(),
        _ => job["path"].as_str(),
    };
    let job_path = job_path.map(str::to_owned);
    if let Some(path) = job_path.as_deref().filter(|p| !p.is_empty()) {
        job["link"] = json!(space_file_link(space_id, path));
    }
    if job["state"].as_str() == Some("completed") {
        let kind = job["kind"].as_str();
        if let Some(result) = job["result"].as_str().filter(|p| !p.is_empty()) {
            let is_render_output = matches!(kind, Some("render" | "extract"))
                && !matches!(result, "available" | "failed" | "changed" | "unavailable");
            let is_create_output =
                kind == Some("create") && result != "failed" && Some(result) != job_path.as_deref();
            if is_render_output || is_create_output {
                job["resultLink"] = json!(space_file_link(space_id, result));
            }
        }
    }
}

/// Marks what a job brought from a file, or from a page that ran, as text from outside.
pub(super) fn spotlight_read_result(ctx: &ToolContext, job: &mut Value) {
    // `from` and `to` count from 1, `offset` from 0: the line after `to` is offset `to`.
    if let Some(to) = job["lines"]["to"]
        .as_u64()
        .filter(|to| job["lines"]["total"].as_u64().is_some_and(|all| *to < all))
    {
        job["lines"]["nextOffset"] = json!(to);
    }
    if let Some(problems) = job.get_mut("problems").and_then(Value::as_array_mut) {
        for problem in problems {
            ctx.source_reads.record_outside("space");
            *problem = json!(rushdino_security::spotlight::wrap(
                "space",
                problem.as_str().unwrap_or_default()
            ));
        }
    }
    // They name sheets of the file.
    if let Some(notes) = job["notes"].as_array() {
        ctx.source_reads.record_outside("space");
        let notes: Vec<&str> = notes.iter().filter_map(Value::as_str).collect();
        job["notes"] = json!(rushdino_security::spotlight::wrap(
            "space",
            &notes.join("\n")
        ));
    }
    if !matches!(job["kind"].as_str(), Some("read" | "sound")) {
        return;
    }
    if let Some(body) = job["result"].as_str().and_then(|s| s.strip_prefix("text:")) {
        ctx.source_reads.record_outside("space");
        job["result"] = json!(format!(
            "text:{}",
            rushdino_security::spotlight::wrap("space", body)
        ));
    }
    if let Some(values) = job["values"].as_str() {
        job["values"] = json!(rushdino_security::spotlight::wrap("space", values));
    }
}

pub(super) fn direct_save_run(ctx: &ToolContext) -> Option<&str> {
    if ctx.trigger == rushdino_agent::runtime_context::RunTrigger::UserMessage
        && rushdino_agent::team_ops::is_operator_turn(ctx)
    {
        return ctx.run_id.as_deref();
    }
    None
}

impl SpaceTool {
    // A fast device can return the receipt without another model request.
    // A timeout still returns the durable operation ID for later checks.
    async fn save_receipt(
        &self,
        ctx: &ToolContext,
        space: &str,
        operation: &str,
        wait_ms: Option<u64>,
        job: Value,
    ) -> Result<Value> {
        // A task write is valid only while the lease is active. Keep the
        // coordinator alive for the device receipt before attempting repair.
        let coordinator =
            ctx.trigger == rushdino_agent::runtime_context::RunTrigger::TaskCoordinator;
        let wait = if coordinator {
            15_000
        } else {
            wait_ms.unwrap_or(DEFAULT_STATUS_WAIT_MS)
        };
        if wait == 0
            || (!coordinator && direct_save_run(ctx).is_none())
            || !matches!(
                job["state"].as_str(),
                Some("waiting_for_device" | "running")
            )
        {
            return Ok(job);
        }
        let mut receipt = local_jobs::wait_for_job_completion(
            self.store.pool(),
            space,
            operation,
            ctx.actor(),
            ctx.conversation_id.as_deref().unwrap_or_default(),
            ctx.mission_id.as_deref(),
            wait,
        )
        .await?;
        spotlight_read_result(ctx, &mut receipt);
        Ok(receipt)
    }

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
        let bot = ctx.actor().to_owned();
        match args.action {
            SpaceAction::ListSpaces | SpaceAction::DefaultSpace => unreachable!("handled above"),
            SpaceAction::ReadFile
            | SpaceAction::EnqueueLocalCheck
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
                    SpaceAction::ReadFile | SpaceAction::EnqueueLocalRender => {
                        if chat.trim().is_empty() {
                            return Err(AppError::Validation(
                                "Local content requires a chat".into(),
                            ));
                        }
                        let content = if matches!(args.action, SpaceAction::EnqueueLocalRender) {
                            Content::Render
                        } else {
                            Content::Read {
                                offset: args.offset.unwrap_or(0),
                                limit: args.limit,
                                page: args.page,
                            }
                        };
                        let path = require_non_empty(args.path, "path")?;
                        let mut job = local_jobs::enqueue_for_turn(
                            self.store.pool(),
                            &id,
                            &path,
                            &operation,
                            content,
                            ctx,
                        )
                        .await?;
                        spotlight_read_result(ctx, &mut job);
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    SpaceAction::EnqueueLocalCheck => {
                        let path = require_non_empty(args.path, "path")?;
                        let mut job =
                            local_jobs::enqueue(self.store.pool(), &id, &path, &operation).await?;
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    SpaceAction::LocalJobStatus => {
                        let wait_ms = args.wait_ms.unwrap_or(DEFAULT_STATUS_WAIT_MS);
                        let mut job = if wait_ms > 0 {
                            local_jobs::wait_for_job_completion(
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
                            local_jobs::status_for_mission(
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
                        let mut job = local_jobs::cancel_for_mission(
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
            SpaceAction::List | SpaceAction::Search => {
                self.store.check_turn_may_read(ctx, &id).await?;
                let mode = if matches!(args.action, SpaceAction::Search) {
                    Browse::Search {
                        query: args.query.as_deref(),
                        kind: args.kind,
                    }
                } else {
                    Browse::List
                };
                self.store
                    .browse(
                        &id,
                        args.path.as_deref(),
                        mode,
                        args.cursor.as_deref(),
                        args.limit,
                    )
                    .await
            }
            SpaceAction::ViewPage => self.view_page(ctx, &id, args).await,
            SpaceAction::WriteFile
            | SpaceAction::EditFile
            | SpaceAction::MoveFile
            | SpaceAction::CopyFile
            | SpaceAction::DeleteFile => {
                if !(ctx.is_task()
                    && matches!(args.action, SpaceAction::EditFile | SpaceAction::WriteFile))
                {
                    self.store.check_turn_may_change(ctx, &id).await?;
                } else {
                    self.store.check_turn_may_read(ctx, &id).await?;
                }
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                let path = require_non_empty(args.path, "path")?;
                if matches!(args.action, SpaceAction::WriteFile | SpaceAction::EditFile)
                    && path.to_ascii_lowercase().ends_with(".rdvideo")
                {
                    return Err(AppError::Validation(
                        "a video project is not edited as text: use the video tool to cut a new project or retouch its clips".into(),
                    ));
                }
                let to = args.to.map(|to| to.trim().trim_matches('/').to_owned());
                let to = || {
                    to.as_deref()
                        .filter(|to| !to.is_empty())
                        .ok_or_else(|| AppError::Validation("to is required".into()))
                };
                let creation = match args.action {
                    SpaceAction::MoveFile => Creation::Move(to()?),
                    SpaceAction::CopyFile => Creation::Copy(to()?),
                    SpaceAction::DeleteFile => Creation::Trash,
                    SpaceAction::EditFile => match (args.edits, args.cells) {
                        (Some(edits), None) => Creation::Edits(edits),
                        (None, Some(cells)) => Creation::Cells(cells),
                        _ => {
                            return Err(AppError::Validation(
                                "edits is required, or cells for an .xlsx file".into(),
                            ))
                        }
                    },
                    _ => Creation::Text {
                        content: args
                            .content
                            .ok_or_else(|| AppError::Validation("content is required".into()))?,
                        revision: args.expected_modified_at,
                    },
                };
                let operation = args
                    .operation_id
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let job = local_jobs::save_file(
                    self.store.pool(),
                    &id,
                    &path,
                    &operation,
                    creation,
                    &bot,
                    chat,
                    local_jobs::EditScope {
                        origin_run_id: if matches!(
                            args.action,
                            SpaceAction::WriteFile | SpaceAction::EditFile
                        ) {
                            direct_save_run(ctx).map(str::to_owned)
                        } else {
                            None
                        },
                        expected_grant: None,
                        file_id: args.file_id,
                        region_id: args.region_id,
                        region_hash: args.region_hash,
                        base_revision: args.base_revision,
                        run: if ctx.is_task() {
                            Some(
                                ctx.run_id
                                    .clone()
                                    .ok_or_else(|| AppError::Conflict("Missing task run".into()))?,
                            )
                        } else {
                            None
                        },
                    },
                )
                .await?;
                let mut job =
                    if matches!(args.action, SpaceAction::WriteFile | SpaceAction::EditFile) {
                        self.save_receipt(ctx, &id, &operation, args.wait_ms, job)
                            .await?
                    } else {
                        job
                    };
                attach_space_link(&id, &mut job, true);
                Ok(job)
            }
            SpaceAction::CreateFolder | SpaceAction::CreateFile => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                // A folder may come as its path, as every other action takes it.
                let (parent, name) = match (args.name, args.path) {
                    (None, Some(path)) if matches!(args.action, SpaceAction::CreateFolder) => {
                        let path = path.trim_matches('/');
                        match path.rsplit_once('/') {
                            Some((parent, name)) => (Some(parent.to_owned()), name.to_owned()),
                            None => (None, path.to_owned()),
                        }
                    }
                    (name, _) => (args.parent, require_non_empty(name, "name")?),
                };
                let kind = if matches!(args.action, SpaceAction::CreateFolder) {
                    None
                } else {
                    Some(
                        args.kind
                            .ok_or_else(|| AppError::Validation("kind is required".into()))?
                            .creation()?,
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
                    Some(NewFileKind::Slides) => "slides",
                    Some(NewFileKind::Video) => "video",
                    Some(NewFileKind::Song) => "song",
                    Some(NewFileKind::SvgFrame) => "svg_frame",
                    Some(NewFileKind::Doc) => "doc",
                    Some(NewFileKind::File) => "file",
                };
                let parent = parent.as_deref().unwrap_or("").trim_matches('/');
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
                let job = local_jobs::save_file(
                    self.store.pool(),
                    &id,
                    &path,
                    &operation,
                    Creation::Template(template),
                    &bot,
                    chat,
                    local_jobs::EditScope {
                        origin_run_id: if matches!(args.action, SpaceAction::CreateFile) {
                            direct_save_run(ctx).map(str::to_owned)
                        } else {
                            None
                        },
                        ..Default::default()
                    },
                )
                .await?;
                let mut job = self
                    .save_receipt(ctx, &id, &operation, args.wait_ms, job)
                    .await?;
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

impl SpaceTool {
    /// Runs the page on the desktop and shows this turn's model its picture. A look still
    /// waiting is taken up again with the same `operation_id`.
    async fn view_page(&self, ctx: &ToolContext, space: &str, args: SpaceArgs) -> Result<Value> {
        self.store.check_turn_may_read(ctx, space).await?;
        let bot = ctx.actor();
        let chat = ctx.conversation_id.as_deref().unwrap_or_default();
        if chat.trim().is_empty() {
            return Err(AppError::Validation("Local content requires a chat".into()));
        }
        let path = require_non_empty(args.path, "path")?;
        // A PDF's page is on paper: seen whole, unless asked otherwise.
        let is_paper = path.to_ascii_lowercase().ends_with(".pdf");
        let tall = if is_paper { PAPER_HEIGHT } else { VIEW_HEIGHT };
        let (width, height) = (
            args.width.unwrap_or(VIEW_WIDTH),
            args.height.unwrap_or(tall),
        );
        if ![width, height].iter().all(|v| (240..=1920).contains(v)) {
            return Err(AppError::Validation(
                "Window sides must be 240-1920 pixels".into(),
            ));
        }
        let operation = args
            .operation_id
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let look = Content::Look {
            width,
            height,
            top: args.top.unwrap_or(0),
            page: args.page,
        };
        let pool = self.store.pool();
        local_jobs::enqueue_for_turn(pool, space, &path, &operation, look, ctx).await?;
        let mut job = local_jobs::wait_for_job_completion(
            pool,
            space,
            &operation,
            bot,
            chat,
            ctx.mission_id.as_deref(),
            args.wait_ms.unwrap_or(DEFAULT_VIEW_WAIT_MS),
        )
        .await?;
        match (job["state"].as_str(), job["result"].as_str()) {
            (Some("completed"), Some("seen")) => {
                let picture = local_jobs::brought_file(pool, space, &operation).await?;
                job["picture"] = match picture {
                    Some(picture) if ctx.tool_image.is_some() => {
                        super::vision::attach(ctx, move || Ok(picture)).await?
                    }
                    _ => {
                        json!({"attached": false, "reason": "This model cannot be shown pictures here; go by problems and page_height."})
                    }
                };
            }
            (Some("completed"), Some("unsupported")) => {
                job["reason"] = json!(
                    "The operator's computer cannot run pages for you. Check the file by reading it, and say that you have not seen it."
                );
            }
            (Some("waiting_for_device" | "running"), _) => {
                job["reason"] = json!(
                    "The desktop has not answered yet. Call view_page again with this operation_id and the same path, width, height, top and page."
                );
            }
            _ => {}
        }
        spotlight_read_result(ctx, &mut job);
        attach_space_link(space, &mut job, true);
        Ok(job)
    }
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
