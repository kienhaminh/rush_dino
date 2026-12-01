use super::*;

#[test]
fn modern_gpt_tool_calls_use_responses() {
    assert!(OpenAIHybridProvider::use_responses_for_model("gpt-6.1-sol"));
    assert!(OpenAIHybridProvider::use_responses_for_model(
        "gpt-6.1-terra"
    ));
    assert!(!OpenAIHybridProvider::use_responses_for_model("gpt-4.1"));
}
