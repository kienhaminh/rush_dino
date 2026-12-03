use rushdino_common::commands::{CommandError, CommandResult};
use serde_json::json;

use super::Redactor;

#[test]
fn a_configured_secret_never_leaves_in_data_or_errors() {
    let redactor = Redactor::new(vec!["known-credential-value".to_owned(), "ab".to_owned()]);
    let mut result = CommandResult::failed(
        None,
        None,
        None,
        CommandError::invalid("bad known-credential-value")
            .with_details(json!({"echo": ["known-credential-value"]})),
    );
    result.data = json!({"nested": {"key": "x known-credential-value y"}, "short": "abab"});
    redactor.redact_result(&mut result);
    let text = serde_json::to_string(&result).unwrap();
    assert!(!text.contains("known-credential-value"), "{text}");
    assert!(text.contains("[REDACTED:credential]"), "{text}");
    assert_eq!(
        result.data["short"], "abab",
        "secrets under 4 bytes are not redacted"
    );
}

#[test]
fn pattern_matched_secrets_are_redacted_even_when_not_in_literals() {
    let redactor = Redactor::new(vec![]);
    let leaked = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
    let mut result = CommandResult::failed(
        None,
        None,
        None,
        CommandError::invalid(format!("upstream echoed {leaked}")),
    );
    result.data = json!({ "trace": format!("Authorization: Bearer {leaked}") });
    redactor.redact_result(&mut result);
    let text = serde_json::to_string(&result).unwrap();
    assert!(!text.contains(leaked), "{text}");
}
