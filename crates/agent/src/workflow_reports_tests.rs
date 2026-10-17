use super::*;

#[test]
fn the_prompt_carries_the_request_the_goal_and_the_result() {
    let prompt = report_prompt(
        WorkflowOutcome::Completed,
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
fn each_unfinished_outcome_is_reported_without_an_invented_result() {
    for (outcome, event) in [
        (WorkflowOutcome::Failed, "did not complete successfully"),
        (
            WorkflowOutcome::Cancelled,
            "was cancelled before it finished",
        ),
        (
            WorkflowOutcome::Uncertain,
            "its outcome could not be confirmed",
        ),
        (WorkflowOutcome::Paused, "is paused and needs the user"),
    ] {
        let prompt = report_prompt(
            outcome,
            "So sánh Bun và Node",
            "The run reached its budget limit.",
            Some("Làm giúp tôi nhé"),
        );
        assert!(prompt.contains(event), "{outcome:?}: {prompt}");
        assert!(prompt.contains("Làm giúp tôi nhé"));
        assert!(prompt.contains("So sánh Bun và Node"));
        assert!(prompt.contains("What is known:\nThe run reached its budget limit."));
        assert!(prompt.contains("Do not invent a result"));
        assert!(prompt.contains("same language as the user's latest message"));
        assert!(!prompt.contains("include it itself"));
    }
}

#[test]
fn long_results_are_shortened_before_the_model_sees_them() {
    let prompt = report_prompt(
        WorkflowOutcome::Completed,
        "Goal",
        &"x".repeat(MAX_DRAFT_CHARS * 2),
        None,
    );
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
