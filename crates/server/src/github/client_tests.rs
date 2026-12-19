use serde_json::json;

use super::*;

#[test]
fn pull_links_name_their_api_paths() {
    let pull = PullRef::parse("https://github.com/acme-labs/my_repo.rs/pull/42").unwrap();
    assert_eq!(pull.label(), "acme-labs/my_repo.rs#42");
    assert_eq!(pull.rest_path(), "/repos/acme-labs/my_repo.rs/pulls/42");
    assert_eq!(pull.issue_path(), "/repos/acme-labs/my_repo.rs/issues/42");
    assert_eq!(PullRef::parse("https://github.com/a/b/pull/007"), None);
    assert_eq!(
        PullRef::parse("https://github.com/a/b/pull/99999999999999999999999"),
        None
    );
}

#[test]
fn refusals_carry_only_githubs_one_line_reason() {
    let own = failure(
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({"message": "Unprocessable Entity", "errors": ["Review Can not approve your own pull request"],
                "documentation_url": "https://docs.github.com/x"}),
    );
    assert!(matches!(own, AppError::Conflict(_)));
    assert_eq!(
        own.to_string(),
        "conflict: GitHub declined: Unprocessable Entity (Review Can not approve your own pull request)"
    );
    let object = failure(
        StatusCode::CONFLICT,
        &json!({"message": "Head branch was modified.\nReview and try the merge again.\u{7}"}),
    );
    assert_eq!(
        object.to_string(),
        "conflict: GitHub declined: Head branch was modified. Review and try the merge again."
    );
    let nested = failure(
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({"errors": [{"resource": "PullRequest", "message": "expected_head_sha mismatch"}]}),
    );
    assert_eq!(
        nested.to_string(),
        "conflict: GitHub declined: expected_head_sha mismatch"
    );
    let long = failure(StatusCode::FORBIDDEN, &json!({"message": "x".repeat(1000)}));
    assert!(long.to_string().chars().count() < 400);
    assert!(matches!(
        failure(
            StatusCode::UNAUTHORIZED,
            &json!({"message": "Bad credentials"})
        ),
        AppError::Refused {
            code: "github_signed_out",
            ..
        }
    ));
    assert!(matches!(
        failure(StatusCode::NOT_FOUND, &Value::Null),
        AppError::NotFound(_)
    ));
    let other = failure(
        StatusCode::BAD_GATEWAY,
        &json!({"message": "<html>private</html>"}),
    );
    assert_eq!(
        other.to_string(),
        "provider error: GitHub answered 502. Try again in a moment."
    );
}
