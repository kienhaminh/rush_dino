use rushdino_providers::types::ChatRequest;

use crate::runtime_context::ToolExecutionContext;

pub fn prepare_chat_request(req: &mut ChatRequest, ctx: Option<&ToolExecutionContext>) {
    crate::runtime_context::stamp_user_message_times(req);
    if req.prompt_cache_key.is_none() {
        if let Some(ctx) = ctx {
            let computer = req
                .messages
                .iter()
                .rev()
                .take_while(|message| !matches!(message.role, rushdino_common::models::Role::User))
                .find_map(|message| message.tool_calls.as_deref())
                .is_some_and(|calls| {
                    !calls.is_empty() && calls.iter().all(|call| call.name == "computer_use")
                });
            req.prompt_cache_key = computer
                .then(|| computer_session(ctx))
                .flatten()
                .or_else(|| {
                    ctx.conversation_id
                        .clone()
                        .filter(|id| !id.starts_with("computer-use:"))
                })
                .or_else(|| {
                    ctx.session_id
                        .clone()
                        .filter(|id| !id.starts_with("computer-use:"))
                });
        }
    }
}

/// Per-run scope for computer decisions. Reviews use a separate connection.
pub(crate) fn computer_session(ctx: &ToolExecutionContext) -> Option<String> {
    if !ctx.desktop_turn {
        return None;
    }
    ctx.run_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| format!("computer-use:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::models::{Message, Role, ToolCall};
    #[test]
    fn ordinary_sessions_cannot_opt_into_fast_by_name() {
        let ctx = ToolExecutionContext {
            desktop_turn: true,
            session_id: Some("computer-use:fake".into()),
            run_id: Some("run".into()),
            ..Default::default()
        };
        let mut req = ChatRequest::default();
        prepare_chat_request(&mut req, Some(&ctx));
        assert!(req.prompt_cache_key.is_none());
    }

    #[test]
    fn computer_use_cache_key_is_scoped_to_active_desktop_actions() {
        let ctx = ToolExecutionContext {
            desktop_turn: true,
            run_id: Some("run1".into()),
            conversation_id: Some("chat".into()),
            ..Default::default()
        };
        let mut msg = Message::new("s", Role::Assistant, "");
        msg.tool_calls = Some(vec![ToolCall {
            id: "1".into(),
            name: "computer_use".into(),
            arguments: serde_json::json!({"action":"background","live":true}),
        }]);
        let mut req = ChatRequest {
            messages: vec![msg],
            ..Default::default()
        };
        prepare_chat_request(&mut req, Some(&ctx));
        assert_eq!(req.prompt_cache_key.as_deref(), Some("computer-use:run1"));
        req.prompt_cache_key = None;
        req.messages.push(Message::new("u", Role::User, "next"));
        prepare_chat_request(&mut req, Some(&ctx));
        assert_eq!(req.prompt_cache_key.as_deref(), Some("chat"));
    }
}
