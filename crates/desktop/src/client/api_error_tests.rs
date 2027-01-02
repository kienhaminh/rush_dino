use super::ApiError;

#[test]
fn parse_error_message_extracts_strips_prefixes_truncates_and_rejects_invalid_bodies() {
    for (body, expected) in [
        (
            br#"{"error":"validation error: Telegram rejected the token"}"#.as_slice(),
            Some("Telegram rejected the token"),
        ),
        (
            br#"{"error":"TypeSafe is required for Auto Review"}"#,
            Some("TypeSafe is required for Auto Review"),
        ),
        (
            br#"{"error":"connect_code_invalid: This connect code is wrong, used or expired.","code":"connect_code_invalid","retryable":false}"#,
            Some("This connect code is wrong, used or expired."),
        ),
        (
            br#"{"error":"agent_paused: The bot is paused.","code":"agent_paused"}"#,
            Some("The bot is paused."),
        ),
        (
            br#"{"error":"conflict: Name taken by another bot","code":"conflict"}"#,
            Some("Name taken by another bot"),
        ),
        (br#"{"message":"Server is busy"}"#, Some("Server is busy")),
        (br#"{"error":"conversation_resync_required"}"#, None),
        (b"<html>Bad Gateway</html>", None),
        (br#"{"error":"   "}"#, None),
        (br#"{"error":42}"#, None),
    ] {
        assert_eq!(ApiError::parse_error_message(body).as_deref(), expected);
    }

    let long = format!(r#"{{"error":"{}"}}"#, "word ".repeat(100));
    let message = ApiError::parse_error_message(long.as_bytes()).expect("sentence");
    assert!(message.chars().count() <= 240, "{}", message.len());
    assert!(message.ends_with('…'));
}

#[test]
fn parses_explicit_code_and_retryable_flag() {
    for (body, expected_code, expected_retryable) in [
        (
            br#"{"error":"provider error: HTTP 429","code":"rate_limited","retryable":true}"#
                .as_slice(),
            Some("rate_limited"),
            true,
        ),
        (
            br#"{"error":"not found: run x","code":"not_found","retryable":false}"#,
            Some("not_found"),
            false,
        ),
    ] {
        assert_eq!(ApiError::parse_error_code(body).as_deref(), expected_code);
        assert_eq!(ApiError::parse_retryable(body), expected_retryable);
    }
}
