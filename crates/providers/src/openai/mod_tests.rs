use super::*;

#[test]
fn modern_gpt_tool_calls_use_responses() {
    assert!(OpenAIHybridProvider::use_responses_for_model("gpt-6.1-sol"));
    assert!(OpenAIHybridProvider::use_responses_for_model(
        "gpt-6.1-terra"
    ));
    assert!(!OpenAIHybridProvider::use_responses_for_model("gpt-4.1"));
}

#[test]
fn non_reasoning_model_does_not_receive_inherited_effort() {
    let provider = OpenAIHybridProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-4.1".into(),
        OpenAIAuth::ApiKey {
            api_key: "test".into(),
        },
    );
    let request = ChatRequest {
        messages: vec![],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: Some(crate::types::ThinkingLevel::High),
        prompt_cache_key: None,
        system_layers: None,
    };
    assert!(provider.prepare_request(request).thinking_level.is_none());
}
