use super::pattern_registry::*;
use super::types::{SecretType, Sensitivity};

#[test]
fn detects_each_secret_kind() {
    let registry = PatternRegistry::default();
    for (input, kind, prefix) in [
        (
            "export OPENAI_API_KEY=sk-abc123def456ghi789jkl012",
            SecretType::ApiKey,
            "sk-",
        ),
        (
            "-----BEGIN RSA PRIVATE KEY-----\nMIIE...\n-----END RSA PRIVATE KEY-----",
            SecretType::PrivateKey,
            "-----BEGIN",
        ),
        (
            "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE",
            SecretType::ApiKey,
            "AKIA",
        ),
        (
            "GITHUB_TOKEN=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef12",
            SecretType::ApiKey,
            "ghp_",
        ),
    ] {
        let matches = registry.scan(input);
        assert_eq!(matches.len(), 1, "{input}");
        assert_eq!(matches[0].pattern_type, kind, "{input}");
        assert!(matches[0].matched_text.starts_with(prefix), "{input}");
    }
}

#[test]
fn redact_replaces_only_the_secret() {
    let registry = PatternRegistry::default();
    let input =
        "export NAME=hello\nexport OPENAI_API_KEY=sk-abc123def456ghi789jkl012\nexport FOO=bar";
    let redacted = registry.redact(input);
    assert!(redacted.contains("export NAME=hello"));
    assert!(redacted.contains("export FOO=bar"));
    assert!(!redacted.contains("sk-abc123"));
    assert!(redacted.contains("[REDACTED:api_key:sha256:"));
}
#[test]
fn sensitivity_strict_catches_email() {
    let registry = PatternRegistry::with_sensitivity(Sensitivity::Strict);
    let input = "contact: user@example.com";
    let matches = registry.scan(input);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].pattern_type, SecretType::Pii);
}
