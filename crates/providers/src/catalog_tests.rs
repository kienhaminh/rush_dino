use super::*;

#[test]
fn a_smaller_model_window_is_the_budget() {
    assert_eq!(context_budget("gpt-4o", DEFAULT_CONTEXT_CAP), 128_000);
}

#[test]
fn a_larger_model_window_is_capped() {
    assert_eq!(context_window_for_model("gpt-6-astra"), Some(1_050_000));
    assert_eq!(
        context_budget("gpt-6-astra", DEFAULT_CONTEXT_CAP),
        DEFAULT_CONTEXT_CAP
    );
}

#[test]
fn an_unknown_model_uses_the_cap() {
    assert_eq!(context_budget("local-llama", DEFAULT_CONTEXT_CAP), 272_000);
    assert_eq!(context_budget("local-llama", 12_000), 12_000);
}
