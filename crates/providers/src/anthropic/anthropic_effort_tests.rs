use super::to_anthropic_body;
use crate::types::{ChatRequest, ThinkingLevel};

#[test]
fn current_claude_models_send_native_effort_instead_of_a_token_budget() {
    for model in [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-haiku-5-5",
    ] {
        for (level, expected) in [
            (ThinkingLevel::Low, "low"),
            (ThinkingLevel::Medium, "medium"),
            (ThinkingLevel::High, "high"),
            (ThinkingLevel::Xhigh, "xhigh"),
            (ThinkingLevel::Max, "max"),
        ] {
            let request = ChatRequest {
                messages: vec![],
                tools: None,
                temperature: None,
                max_tokens: None,
                model: None,
                thinking_level: Some(level),
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            };
            let body = to_anthropic_body(request, model.into(), true, false);
            assert_eq!(body["thinking"]["type"], "adaptive");
            assert!(body["thinking"].get("budget_tokens").is_none());
            assert_eq!(body["output_config"]["effort"], expected);
        }
    }
}

#[test]
fn legacy_adaptive_models_keep_the_existing_xhigh_mapping() {
    let request = ChatRequest {
        messages: vec![],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: Some(ThinkingLevel::Xhigh),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    let body = to_anthropic_body(request, "claude-opus-4-6".into(), true, false);
    assert_eq!(body["output_config"]["effort"], "high");
}
