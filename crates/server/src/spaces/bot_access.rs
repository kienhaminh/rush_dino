//! My Space is unavailable to outside channels and server-folder missions.
use rushdino_agent::{caller::Turn, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};

use super::{NewResult, Space, SpaceResult, SpaceStore};

/// What a bot asks to list as a Result of a Space.
pub(crate) struct ResultRequest {
    pub title: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub summary: Option<String>,
    /// The bot's key for this delivery: a retry with the same key returns the same Result.
    pub operation_id: Option<String>,
}

impl SpaceStore {
    pub(crate) async fn spaces_for_turn(&self, ctx: &ToolContext) -> Result<Vec<Space>> {
        check_access(ctx)?;
        self.list().await
    }

    pub(crate) async fn default_space_for_turn(&self, ctx: &ToolContext) -> Result<Space> {
        check_access(ctx)?;
        self.personal().await
    }

    pub(crate) async fn space_for_turn(
        &self,
        ctx: &ToolContext,
        space_id: Option<String>,
    ) -> Result<String> {
        check_access(ctx)?;
        if let Some(id) = space_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            super::require_personal(id)?;
        }
        Ok(super::PERSONAL_SPACE_ID.into())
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

    /// Publish a desktop path or link in the turn's own chat.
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
        self.publish_result(
            id,
            input,
            &operation_id,
            ctx.run_id.as_deref(),
            ctx.source_reads.snapshot(),
        )
        .await
    }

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
        super::require_personal(space_id)?;
        check_access(ctx)
    }
}

fn check_access(ctx: &ToolContext) -> Result<()> {
    if channel_of_context(ctx).is_some() {
        return Err(AppError::forbidden(
            "channel_turn_forbidden",
            "a turn from an outside channel cannot use My Space",
        ));
    }
    if ctx.workspace_fenced {
        return Err(AppError::forbidden(
            "outside_turn_space",
            "server folders cannot access My Space",
        ));
    }
    Ok(())
}

/// The chat a turn delivers Results to: the operator's chat it serves, else the chat that
/// started its work.
fn result_chat(ctx: &ToolContext) -> Option<String> {
    ctx.operator_chat_id
        .clone()
        .or_else(|| ctx.root_chat.as_ref().map(|r| r.conversation_id.clone()))
        .or_else(|| ctx.conversation_id.clone())
}
