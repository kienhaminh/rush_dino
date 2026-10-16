use super::Redactor;
use serde_json::Value;

#[test]
fn json_redaction_preserves_structure_and_is_idempotent() {
    let redactor = Redactor::new(vec!["known-credential-value".to_owned()]);
    let source = br#"{ "token": "short", "message": "token:longsecretvalue trailing", "configured": "known-credential-value", "safe": [1, "plain"] }"#;

    let (first, changed) = redactor.redact_json_bytes(source).expect("valid JSON");
    assert!(changed);
    let parsed: Value = serde_json::from_slice(&first).expect("redacted JSON remains valid");
    assert_eq!(parsed["token"], "[REDACTED:credential]");
    assert!(parsed["message"]
        .as_str()
        .unwrap()
        .starts_with("[REDACTED:password:sha256:"));
    assert_eq!(parsed["configured"], "[REDACTED:credential]");
    assert_eq!(parsed["safe"], serde_json::json!([1, "plain"]));

    let (second, changed_again) = redactor
        .redact_json_bytes(&first)
        .expect("redacted JSON remains valid");
    assert!(!changed_again);
    assert_eq!(second, first);

    let untouched = br#" { "safe": "plain" } "#;
    let (same, did_change) = redactor.redact_json_bytes(untouched).expect("valid JSON");
    assert!(!did_change);
    assert_eq!(same, untouched);
}

#[test]
fn execution_input_bytes_preserve_patterns_and_reject_configured_secrets() {
    let redactor = Redactor::new(vec!["known-credential-value".to_owned()]);
    let source = br#"return {token: "token: an ordinary script value"};"#.to_vec();

    assert_eq!(
        redactor.execution_input_bytes(source.clone()).unwrap(),
        source
    );
    assert!(redactor
        .execution_input_bytes(b"input: known-credential-value".to_vec())
        .is_err());
}
