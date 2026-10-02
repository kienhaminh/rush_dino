use super::data_redactor::*;
use super::pattern_registry::PatternRegistry;
use std::sync::Arc;

#[test]
fn redacts_secrets_and_keeps_surrounding_text() {
    let redactor = DataRedactor::new(Arc::new(PatternRegistry::default()));
    for (input, gone, placeholder, kept) in [
        (
            "Run: curl -H 'Authorization: Bearer sk-abc123def456ghi789jkl012' https://api.openai.com",
            "sk-abc123",
            "[REDACTED:api_key:sha256:",
            &["https://api.openai.com"][..],
        ),
        (
            "Config:\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIB...\n-----END RSA PRIVATE KEY-----\nDone",
            "BEGIN RSA PRIVATE KEY",
            "[REDACTED:private_key:sha256:",
            &["Config:", "Done"][..],
        ),
    ] {
        let output = redactor.redact(input);
        assert!(!output.contains(gone), "{output}");
        assert!(output.contains(placeholder), "{output}");
        for text in kept {
            assert!(output.contains(text), "{output}");
        }
    }
}
#[test]
fn preserves_text_without_secrets() {
    let registry = Arc::new(PatternRegistry::default());
    let redactor = DataRedactor::new(registry);
    let input = "Hello world, just normal code here. let x = 42;";
    let output = redactor.redact(input);
    assert_eq!(output, input);
}

#[test]
fn same_secret_produces_same_hash() {
    let registry = Arc::new(PatternRegistry::default());
    let redactor = DataRedactor::new(registry);
    let input1 = "key=sk-abc123def456ghi789jkl012";
    let input2 = "other=sk-abc123def456ghi789jkl012";
    let out1 = redactor.redact(input1);
    let out2 = redactor.redact(input2);
    let hash1 = out1
        .split("sha256:")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .unwrap_or("");
    let hash2 = out2
        .split("sha256:")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .unwrap_or("");
    assert!(!hash1.is_empty(), "hash1 should not be empty");
    assert_eq!(hash1, hash2, "same secret should produce same hash");
}
