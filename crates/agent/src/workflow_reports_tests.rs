use super::*;

#[test]
fn the_prompt_carries_the_request_the_goal_and_the_result() {
    let prompt = report_prompt(
        "Bun hay Node?",
        "Result:\n\n- Bun khởi động nhanh",
        Some("Báo tôi kết quả khi xong."),
    );
    assert!(prompt.contains("Báo tôi kết quả khi xong."));
    assert!(prompt.contains("Bun hay Node?"));
    assert!(prompt.contains("- Bun khởi động nhanh"));
    assert!(prompt.contains("same language as the user's latest message"));
    assert!(prompt.contains("include it itself rather than saying it was written"));
}

#[test]
fn long_results_are_shortened_before_the_model_sees_them() {
    let prompt = report_prompt("Goal", &"x".repeat(MAX_DRAFT_CHARS * 2), None);
    assert!(prompt.len() < MAX_DRAFT_CHARS + 2_000);
}

#[test]
fn the_report_drops_a_markdown_fence_and_blank_replies() {
    assert_eq!(
        clean_report("```markdown\nXong rồi.\n```"),
        Some("Xong rồi.".to_owned())
    );
    assert_eq!(
        clean_report("  Xong rồi.  \n"),
        Some("Xong rồi.".to_owned())
    );
    assert_eq!(clean_report(" \n "), None);
}
