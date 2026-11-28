use rushdino_providers::types::ChatRequest;

pub fn prepare_chat_request(req: &mut ChatRequest) {
    crate::runtime_context::stamp_user_message_times(req);
    if req.prompt_cache_key.is_none() {
        if let Some(ctx) = crate::runtime_context::current_tool_execution_context() {
            req.prompt_cache_key = ctx.conversation_id.or(ctx.session_id);
        }
    }
}
