//! Device-backed Space operations. Only metadata and job receipts are durable.
use serde_json::{json, Value};

use crate::linked_files::{attach_space_link, spotlight_read_result};
use rushdino_agent::{runtime_context::RunTrigger, snake_case_keys, ToolContext};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::spaces::{
    browse::{Browse, Kind},
    kinds::NewFileKind,
    local_jobs::{self, CellEdit, Content, Creation, TextEdit},
    SpaceStore,
};

#[derive(Clone, Copy)]
pub(super) enum Action {
    CreateArtifact,
    EnqueueLocalCheck,
    LocalJobStatus,
    CancelLocalJob,
    ListSpaces,
    DefaultSpace,
    List,
    Search,
    ReadFile,
    WriteFile,
    EditFile,
    MoveFile,
    CopyFile,
    DeleteFile,
    ViewPage,
    CreateFolder,
    CreateFile,
}

/// Bounded wait for device receipts, including saves made in direct chat.
const DEFAULT_STATUS_WAIT_MS: u64 = 3_000;
/// `view_page` waits for the picture itself: it can only be shown with the call that asked.
const DEFAULT_VIEW_WAIT_MS: u64 = 10_000;
const VIEW_WIDTH: u32 = 1280;
const VIEW_HEIGHT: u32 = 900;
const PAPER_HEIGHT: u32 = 1920;

impl Action {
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
            Self::CreateArtifact
            | Self::WriteFile
            | Self::EditFile
            | Self::MoveFile
            | Self::CopyFile
            | Self::DeleteFile
            | Self::CreateFile
            | Self::CreateFolder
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

#[derive(Default)]
pub(super) struct FileOptions {
    pub space_id: Option<String>,
    pub path: Option<String>,
    pub query: Option<String>,
    pub cursor: Option<String>,
    pub content: Option<String>,
    pub edits: Option<Vec<TextEdit>>,
    pub file_id: Option<String>,
    pub region_id: Option<String>,
    pub region_hash: Option<String>,
    pub base_revision: Option<String>,
    pub cells: Option<Vec<CellEdit>>,
    pub to: Option<String>,
    pub offset: Option<u64>,
    pub limit: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub top: Option<u32>,
    pub page: Option<u32>,
    pub expected_modified_at: Option<String>,
    pub parent: Option<String>,
    pub name: Option<String>,
    pub kind: Option<Kind>,
    pub operation_id: Option<String>,
    pub wait_ms: Option<u64>,
}

pub(super) struct FileOps<'a> {
    pub store: &'a SpaceStore,
    pub plugin: &'static str,
}

impl FileOps<'_> {
    async fn check_path(
        &self,
        path: &str,
        to: Option<&str>,
        operation: Option<&str>,
    ) -> Result<()> {
        if local_jobs::operation_owner(
            self.store.pool(),
            crate::spaces::PERSONAL_SPACE_ID,
            path,
            to,
            operation,
        )
        .await?
            != self.plugin
        {
            return Err(AppError::Validation(
                "This file belongs to another plugin.".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn execute(
        &self,
        ctx: &ToolContext,
        action: Action,
        args: FileOptions,
    ) -> Result<Value> {
        crate::linked_files::check_access(ctx)?;
        if ctx.read_only && !action.is_read_only() {
            return Err(AppError::Validation("Read-only file access.".into()));
        }
        if ctx.is_task() {
            let allowed = match ctx.trigger {
                RunTrigger::TaskCoordinator => {
                    self.plugin == "space" && matches!(action, Action::CreateArtifact)
                }
                _ => {
                    matches!(action, Action::ReadFile | Action::LocalJobStatus)
                        || (self.plugin == "space"
                            && matches!(action, Action::WriteFile | Action::EditFile))
                }
            };
            if !allowed || args.space_id.is_some() {
                return Err(AppError::Validation(
                    "This file operation is unavailable in tasks.".into(),
                ));
            }
        }
        crate::spaces::access::require(self.store.pool(), self.plugin, None).await?;
        match action {
            Action::LocalJobStatus
            | Action::CancelLocalJob
            | Action::CreateFile
            | Action::CreateFolder => (),
            Action::List | Action::Search | Action::ListSpaces | Action::DefaultSpace => {
                if args
                    .path
                    .as_deref()
                    .and_then(crate::spaces::access::file_plugin)
                    .is_some()
                {
                    return Err(AppError::Validation("Choose a regular folder.".into()));
                }
            }
            _ => {
                let path = args.path.as_deref().unwrap_or_default().trim();
                let to = matches!(action, Action::MoveFile | Action::CopyFile)
                    .then_some(args.to.as_deref())
                    .flatten()
                    .map(str::trim);
                let operation = if matches!(action, Action::CreateArtifact) {
                    None
                } else {
                    args.operation_id.as_deref()
                };
                self.check_path(path, to, operation).await?;
            }
        }
        if matches!(action, Action::CreateArtifact) {
            if args.space_id.is_some() {
                return Err(AppError::Validation(
                    "Use the current My Space for a new document".into(),
                ));
            }
            return super::artifact::ArtifactTool::new(self.store.clone())
                .call(
                    ctx,
                    super::artifact::ArtifactArgs {
                        path: require_non_empty(args.path, "path")?,
                        content: args
                            .content
                            .ok_or_else(|| AppError::Validation("content is required".into()))?,
                    },
                )
                .await;
        }
        // Spaces and entries are HTTP records, serialized in camelCase.
        self.run(ctx, action, args).await.map(snake_case_keys)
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

impl FileOps<'_> {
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

    async fn run(&self, ctx: &ToolContext, action: Action, args: FileOptions) -> Result<Value> {
        if matches!(action, Action::ListSpaces) {
            return Ok(json!({ "items": self.store.spaces_for_turn(ctx).await? }));
        }
        if matches!(action, Action::DefaultSpace) {
            return Ok(json!({ "space": self.store.default_space_for_turn(ctx).await? }));
        }
        let id = crate::linked_files::space_for_turn(ctx, args.space_id.clone())?;
        let bot = ctx.actor().to_owned();
        match action {
            Action::CreateArtifact | Action::ListSpaces | Action::DefaultSpace => {
                unreachable!("handled above")
            }
            Action::ReadFile
            | Action::EnqueueLocalCheck
            | Action::LocalJobStatus
            | Action::CancelLocalJob => {
                if matches!(action, Action::CancelLocalJob) {
                    crate::linked_files::check_turn_may_change(ctx, &id)?;
                } else {
                    crate::linked_files::check_turn_may_read(ctx, &id)?;
                }
                let operation = if matches!(action, Action::ReadFile) {
                    args.operation_id
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
                } else {
                    require_non_empty(args.operation_id, "operation_id")?
                };
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if matches!(action, Action::LocalJobStatus | Action::CancelLocalJob) {
                    local_jobs::check_job_owner(
                        self.store.pool(),
                        &id,
                        &operation,
                        self.plugin,
                        ctx,
                        args.path.as_deref(),
                    )
                    .await?;
                }
                match action {
                    Action::ReadFile => {
                        if chat.trim().is_empty() {
                            return Err(AppError::Validation(
                                "Local content requires a chat".into(),
                            ));
                        }
                        let content = Content::Read {
                            offset: args.offset.unwrap_or(0),
                            limit: args.limit,
                            page: args.page,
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
                    Action::EnqueueLocalCheck => {
                        let path = require_non_empty(args.path, "path")?;
                        let mut job =
                            local_jobs::enqueue(self.store.pool(), &id, &path, &operation).await?;
                        attach_space_link(&id, &mut job, true);
                        Ok(job)
                    }
                    Action::LocalJobStatus => {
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
                    Action::CancelLocalJob => {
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
            Action::List | Action::Search => {
                crate::linked_files::check_turn_may_read(ctx, &id)?;
                let mode = if matches!(action, Action::Search) {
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
                        self.plugin,
                        args.cursor.as_deref(),
                        args.limit,
                    )
                    .await
            }
            Action::ViewPage => self.view_page(ctx, &id, args).await,
            Action::WriteFile
            | Action::EditFile
            | Action::MoveFile
            | Action::CopyFile
            | Action::DeleteFile => {
                if !(ctx.is_task() && matches!(action, Action::EditFile | Action::WriteFile)) {
                    crate::linked_files::check_turn_may_change(ctx, &id)?;
                } else {
                    crate::linked_files::check_turn_may_read(ctx, &id)?;
                }
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                let path = require_non_empty(args.path, "path")?;
                if matches!(action, Action::WriteFile | Action::EditFile)
                    && path.to_ascii_lowercase().ends_with(".rdvideo")
                {
                    return Err(AppError::Validation(
                        "a video project is not edited as text: use the video tool to cut a new project or retouch its clips".into(),
                    ));
                }
                let to = args.to.map(|to| to.trim().to_owned());
                let to = || {
                    to.as_deref()
                        .filter(|to| !to.is_empty())
                        .ok_or_else(|| AppError::Validation("to is required".into()))
                };
                let creation = match action {
                    Action::MoveFile => Creation::Move(to()?),
                    Action::CopyFile => Creation::Copy(to()?),
                    Action::DeleteFile => Creation::Trash,
                    Action::EditFile => match (args.edits, args.cells) {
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
                        origin_run_id: if matches!(action, Action::WriteFile | Action::EditFile) {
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
                let mut job = if matches!(action, Action::WriteFile | Action::EditFile) {
                    self.save_receipt(ctx, &id, &operation, args.wait_ms, job)
                        .await?
                } else {
                    job
                };
                attach_space_link(&id, &mut job, true);
                Ok(job)
            }
            Action::CreateFolder | Action::CreateFile => {
                crate::linked_files::check_turn_may_change(ctx, &id)?;
                let chat = ctx.conversation_id.as_deref().unwrap_or_default();
                if chat.trim().is_empty() {
                    return Err(AppError::Validation("Local content requires a chat".into()));
                }
                // A folder may come as its path, as every other action takes it.
                let (parent, name) = match (args.name, args.path) {
                    (None, Some(path)) if matches!(action, Action::CreateFolder) => {
                        let path = path.trim_end_matches('/');
                        match path.rsplit_once('/') {
                            Some((parent, name)) => (Some(parent.to_owned()), name.to_owned()),
                            None => (None, path.to_owned()),
                        }
                    }
                    (name, _) => (args.parent, require_non_empty(name, "name")?),
                };
                let kind = if matches!(action, Action::CreateFolder) {
                    None
                } else {
                    Some(
                        args.kind
                            .ok_or_else(|| AppError::Validation("kind is required".into()))?
                            .creation()?,
                    )
                };
                if parent.as_deref().is_some_and(|p| p.starts_with('/'))
                    || name.contains(['/', '\\'])
                    || name.starts_with('.')
                {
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
                let parent = parent.as_deref().unwrap_or("").trim_end_matches('/');
                let leaf = kind.map_or_else(
                    || name.clone(),
                    |k| crate::spaces::kinds::with_extension(&name, k),
                );
                let path = if parent.is_empty() {
                    leaf
                } else {
                    format!("{parent}/{leaf}")
                };
                self.check_path(&path, None, args.operation_id.as_deref())
                    .await?;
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
                        origin_run_id: if matches!(action, Action::CreateFile) {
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
                attach_space_link(&id, &mut job, matches!(action, Action::CreateFile));
                Ok(job)
            }
        }
    }
}

impl FileOps<'_> {
    /// Runs the page on the desktop and shows this turn's model its picture. A look still
    /// waiting is taken up again with the same `operation_id`.
    async fn view_page(&self, ctx: &ToolContext, space: &str, args: FileOptions) -> Result<Value> {
        crate::linked_files::check_turn_may_read(ctx, space)?;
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
