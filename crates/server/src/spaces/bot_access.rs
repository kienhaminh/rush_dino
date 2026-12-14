//! What a bot's turn may do with Spaces: which Spaces it sees, which one it means when it names
//! none, and whether it may change files there. A turn started by an outside channel's message
//! never uses Spaces; a background session only reads; a turn fenced to one Space folder (a
//! file's team chat) sees and changes only that Space. A bot lists only the Results its own chat
//! delivered.

use std::path::{Path, PathBuf};

use rushdino_agent::{caller::Turn, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};

use super::{NewResult, Space, SpaceResult, SpaceStore};

/// What a bot asks to list as a Result of a Space.
pub(crate) struct ResultRequest {
    pub title: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub summary: Option<String>,
    /// More files of the Space published with `path` as one project.
    pub manifest_paths: Vec<String>,
    /// The bot's key for this delivery: a retry with the same key returns the same Result.
    pub operation_id: Option<String>,
}

impl SpaceStore {
    /// The Spaces the turn sees: a fenced turn only its own.
    pub(crate) async fn spaces_for_turn(&self, ctx: &ToolContext) -> Result<Vec<Space>> {
        match self.pinned_space(ctx).await? {
            Some(id) => Ok(vec![self.get(&id).await?]),
            None => self.list().await,
        }
    }

    pub(crate) async fn default_space_for_turn(&self, ctx: &ToolContext) -> Result<Space> {
        if let Some(id) = self.pinned_space(ctx).await? {
            return self.get(&id).await;
        }
        self.check_turn_may_change(ctx, super::store::PERSONAL_SPACE_ID)
            .await?;
        self.personal().await
    }

    /// `space_id`, or for a fenced turn the Space it works in; a fenced turn may name no other.
    pub(crate) async fn space_for_turn(
        &self,
        ctx: &ToolContext,
        space_id: Option<String>,
    ) -> Result<String> {
        let requested = space_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        match (self.pinned_space(ctx).await?, requested) {
            (Some(pinned), Some(requested)) if pinned != requested => Err(AppError::forbidden(
                "outside_turn_space",
                "this turn may use only the Space it works in",
            )),
            (Some(pinned), _) => Ok(pinned),
            (None, Some(requested)) => Ok(requested),
            (None, None) => Err(AppError::Validation("space_id is required".into())),
        }
    }

    /// The Space a fenced turn works in; none for a turn that may use every Space.
    async fn pinned_space(&self, ctx: &ToolContext) -> Result<Option<String>> {
        if channel_of_context(ctx).is_some() {
            return Err(AppError::forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot use Spaces",
            ));
        }
        if !ctx.workspace_fenced {
            return Ok(None);
        }
        let folder = ctx.workspace_override.as_deref().ok_or_else(|| {
            AppError::forbidden("outside_turn_space", "this turn has no Space folder")
        })?;
        self.id_for_folder(folder).await.map(Some)
    }

    /// The Results of Space `id` that the turn's chat delivered. A Space holds deliveries from
    /// many chats, and a bot may not list another chat's titles, paths, manifests or sources.
    pub(crate) async fn results_for_turn(
        &self,
        ctx: &ToolContext,
        id: &str,
    ) -> Result<Vec<SpaceResult>> {
        match result_chat(ctx) {
            Some(chat) => self.matching_results(id, Some(&chat), None).await,
            None => Ok(Vec::new()),
        }
    }

    /// Publishes a file of Space `id` (with any `manifest_paths`), or a link, as a Result of the
    /// turn's chat, and records the published files as delivered by the run.
    pub(crate) async fn save_result_for_turn(
        &self,
        ctx: &ToolContext,
        id: &str,
        request: ResultRequest,
    ) -> Result<SpaceResult> {
        self.check_turn_may_change(ctx, id).await?;
        let title = request
            .title
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("title is required".into()))?;
        let mut paths = request.manifest_paths;
        if let Some(path) = &request.path {
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        let input = NewResult {
            title,
            path: request.path,
            url: request.url,
            summary: request.summary.unwrap_or_default(),
            bot_id: Some(ctx.actor_or_main().to_owned()),
            conversation_id: result_chat(ctx),
        };
        let operation_id = match request.operation_id {
            Some(key) => Some(key.trim().to_owned())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("operation_id is required".into()))?,
            None => {
                // Older callers did not provide a publication key. A replay of their
                // invocation must resolve to the same receipt.
                let call = ctx.tool_call_id.as_deref().ok_or_else(|| {
                    AppError::Validation("provide operation_id outside a tool invocation".into())
                })?;
                let identity = serde_json::to_vec(&(
                    id,
                    &input.bot_id,
                    &input.conversation_id,
                    &ctx.run_id,
                    call,
                ))
                .map_err(|e| AppError::Agent(e.to_string()))?;
                format!("call-{}", rushdino_common::digest::sha256_hex(identity))
            }
        };
        let result = self
            .publish_result(
                id,
                input,
                paths,
                &operation_id,
                ctx.run_id.as_deref(),
                ctx.source_reads.snapshot(),
            )
            .await?;
        for entry in result.manifest.iter().flatten() {
            ctx.source_reads
                .record_delivered(&entry.source_id, &entry.path);
        }
        Ok(result)
    }

    /// Refuses a change from a turn that only reads, and a change outside the Space folder a
    /// fenced turn is pinned to.
    pub(crate) async fn check_turn_may_change(
        &self,
        ctx: &ToolContext,
        space_id: &str,
    ) -> Result<()> {
        if ctx.turn == Turn::Background {
            return Err(AppError::forbidden(
                "background_turn_read_only",
                "a background session cannot change Space files",
            ));
        }
        if channel_of_context(ctx).is_some() {
            return Err(AppError::forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot change Space files; ask the operator",
            ));
        }
        if !ctx.workspace_fenced {
            return Ok(());
        }
        let space = self.get(space_id).await?;
        let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let fenced = ctx.workspace_override.as_deref().map(canonical);
        if fenced.as_deref() != Some(canonical(&PathBuf::from(&space.path)).as_path()) {
            return Err(AppError::forbidden(
                "outside_turn_space",
                "this turn may change files only in the Space it works in",
            ));
        }
        Ok(())
    }
}

/// The chat a turn delivers Results to: the operator's chat it serves, else the chat that
/// started its work.
fn result_chat(ctx: &ToolContext) -> Option<String> {
    ctx.operator_chat_id
        .clone()
        .or_else(|| ctx.root_chat.as_ref().map(|r| r.conversation_id.clone()))
        .or_else(|| ctx.conversation_id.clone())
}
