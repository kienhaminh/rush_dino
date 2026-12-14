use super::ApiError;

#[test]
fn server_sentence_replaces_the_bare_status() {
    let body = br#"{"error":"validation error: Telegram rejected the token"}"#;
    assert_eq!(
        ApiError::parse_error_message(body).as_deref(),
        Some("Telegram rejected the token")
    );
    let body = br#"{"error":"TypeSafe is required for Auto Review"}"#;
    assert_eq!(
        ApiError::parse_error_message(body).as_deref(),
        Some("TypeSafe is required for Auto Review")
    );
}

#[test]
fn the_code_in_front_of_the_sentence_is_left_out() {
    let body = br#"{"error":"connect_code_invalid: This connect code is wrong, used or expired.","code":"connect_code_invalid","retryable":false}"#;
    assert_eq!(
        ApiError::parse_error_message(body).as_deref(),
        Some("This connect code is wrong, used or expired.")
    );
    let body = br#"{"error":"agent_paused: The bot is paused.","code":"agent_paused"}"#;
    assert_eq!(
        ApiError::parse_error_message(body).as_deref(),
        Some("The bot is paused.")
    );
    // A sentence that merely starts like the code keeps its words.
    let body = br#"{"error":"conflict: Name taken by another bot","code":"conflict"}"#;
    assert_eq!(
        ApiError::parse_error_message(body).as_deref(),
        Some("Name taken by another bot")
    );
}

#[test]
fn bare_codes_and_odd_bodies_keep_the_status_fallback() {
    assert_eq!(
        ApiError::parse_error_message(br#"{"error":"conversation_resync_required"}"#),
        None
    );
    assert_eq!(
        ApiError::parse_error_message(b"<html>Bad Gateway</html>"),
        None
    );
    assert_eq!(ApiError::parse_error_message(br#"{"error":"   "}"#), None);
    assert_eq!(ApiError::parse_error_message(br#"{"error":42}"#), None);
}

#[test]
fn a_message_field_is_used_and_long_sentences_are_cut() {
    assert_eq!(
        ApiError::parse_error_message(br#"{"message":"Server is busy"}"#).as_deref(),
        Some("Server is busy")
    );
    let long = format!(r#"{{"error":"{}"}}"#, "word ".repeat(100));
    let message = ApiError::parse_error_message(long.as_bytes()).expect("sentence");
    assert!(message.chars().count() <= 240, "{}", message.len());
    assert!(message.ends_with('…'));
}

#[test]
fn parses_explicit_code_and_retryable_flag() {
    let body = br#"{"error":"provider error: HTTP 429","code":"rate_limited","retryable":true}"#;
    assert_eq!(
        ApiError::parse_error_code(body).as_deref(),
        Some("rate_limited")
    );
    assert!(ApiError::parse_retryable(body));

    let fatal = br#"{"error":"not found: run x","code":"not_found","retryable":false}"#;
    assert_eq!(
        ApiError::parse_error_code(fatal).as_deref(),
        Some("not_found")
    );
    assert!(!ApiError::parse_retryable(fatal));
}
