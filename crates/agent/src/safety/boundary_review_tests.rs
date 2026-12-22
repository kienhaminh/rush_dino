use super::*;

#[test]
fn the_verdict_is_the_first_word_and_a_denial_keeps_its_reason() {
    assert_eq!(parse("ALLOW"), Review::Allow);
    assert_eq!(parse(" ALLOW\n"), Review::Allow);
    assert_eq!(parse("ALLOW."), Review::Allow);
    assert_eq!(parse("ALLOW!"), Review::Allow);
    assert_eq!(parse("`ALLOW`"), Review::Allow);
    assert_eq!(parse("**ALLOW**"), Review::Allow);
    assert_eq!(parse("`ALLOW`."), Review::Allow);
    assert_eq!(
        parse("DENY: writing ~/.zshrc is not part of fixing the test"),
        Review::Deny("writing ~/.zshrc is not part of fixing the test".to_owned())
    );
    assert_eq!(parse("DENY"), Review::Deny(String::new()));
    assert_eq!(parse("UNCERTAIN"), Review::Uncertain);
    assert_eq!(parse("allow"), Review::Uncertain);
    assert_eq!(parse("ALLOW only after confirmation"), Review::Uncertain);
    assert_eq!(parse("ALLOW or DENY"), Review::Uncertain);
    assert_eq!(parse("Sure, ALLOW"), Review::Uncertain);
    assert_eq!(parse(""), Review::Uncertain);
    let long = format!("DENY {}", "x".repeat(1000));
    assert!(matches!(parse(&long), Review::Deny(reason) if reason.len() == MAX_REASON));
}

#[tokio::test]
async fn without_a_request_or_a_model_the_review_is_uncertain() {
    let ctx = ToolContext::default();
    assert_eq!(
        review(&ctx, "system", serde_json::json!({}), 16).await,
        Review::Uncertain
    );
}
