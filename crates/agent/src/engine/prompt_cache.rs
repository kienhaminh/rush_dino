use rushdino_providers::types::ChatRequest;

use crate::runtime_context::ToolExecutionContext;

pub fn prepare_chat_request(req: &mut ChatRequest, ctx: Option<&ToolExecutionContext>) {
    crate::runtime_context::stamp_user_message_times(req);
    if req.prompt_cache_key.is_none() {
        if let Some(ctx) = ctx {
            req.prompt_cache_key = ctx
                .prompt_cache_key_override
                .clone()
                .or_else(|| ctx.conversation_id.clone())
                .or_else(|| ctx.session_id.clone());
        }
    }
}
