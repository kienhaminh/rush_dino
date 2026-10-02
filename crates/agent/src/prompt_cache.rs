use rushdino_common::models::Role;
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

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::models::Message;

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
}
