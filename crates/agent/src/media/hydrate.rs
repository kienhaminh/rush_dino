//! Turn-level hydration of transient multimodal attachments onto the current `Role::User` message.
use async_trait::async_trait;
use rushdino_common::models::UserAttachment;
use rushdino_providers::Provider;

use crate::runtime_context::ToolExecutionContext;

/// Multimodal content and compact text notes resolved for the current user message right before
/// the first LLM call of a turn. Neither is persisted back into conversation history.
#[derive(Debug, Default)]
pub struct HydratedAttachments {
    pub attachments: Vec<UserAttachment>,
    pub text_notes: Vec<String>,
}

/// Resolves images, native PDFs, video frames, Office text, and audio metadata/transcripts referenced
/// in the current user message before the model loop begins.
#[async_trait]
pub trait AttachmentHydrator: Send + Sync {
    async fn hydrate_user_message(
        &self,
        ctx: &ToolExecutionContext,
        provider: &Provider,
        message_text: &str,
    ) -> HydratedAttachments;
}
