use rushdino_common::models::{Message, Role};
use rushdino_providers::types::ChatRequest;

pub fn prepare_chat_request(req: &mut ChatRequest) {
    if req.system_layers.is_none() {
        if let Some(sys_msg) = req.messages.iter().find(|m| m.role == Role::System) {
            if let Some(layers) = &sys_msg.system_layers {
                req.system_layers = Some(layers.clone());
            }
        }
    }
    if req.prompt_cache_key.is_none() {
        if let Some(ctx) = crate::tools::bash::current_tool_execution_context() {
            req.prompt_cache_key = ctx.conversation_id.or(ctx.session_id);
        }
    }
}

pub fn mark_last_persisted_message(messages: &mut [Message]) {
    if let Some(last) = messages.last_mut() {
        last.cache_breakpoint = Some(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_system_layers_from_system_message() {
        let mut msg = Message::new("1", Role::System, "sys");
        msg.system_layers = Some(vec!["layer1".into(), "layer2".into()]);
        let mut req = ChatRequest {
            messages: vec![msg],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: None,
        };
        prepare_chat_request(&mut req);
        assert_eq!(
            req.system_layers,
            Some(vec!["layer1".into(), "layer2".into()])
        );
    }

    #[test]
    fn marks_last_persisted_message() {
        let mut msgs = vec![
            Message::new("1", Role::User, "hi"),
            Message::new("2", Role::Assistant, "hello"),
        ];
        mark_last_persisted_message(&mut msgs);
        assert_eq!(msgs[0].cache_breakpoint, None);
        assert_eq!(msgs[1].cache_breakpoint, Some(true));
    }
}
