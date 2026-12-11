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
        (
            "GITHUB_PAT=github_pat_11ABCDEFGH0123456789_abcdefghijklmnopqrstuvwxyz",
            SecretType::ApiKey,
            "github_pat_",
        ),
        (
            "ANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            SecretType::ApiKey,
            "sk-ant-",
        ),
        (
            "OPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz",
            SecretType::ApiKey,
            "sk-proj-",
        ),
        (
            "GOOGLE_API_KEY=AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGt123",
            SecretType::ApiKey,
            "AIza",
        ),
        (
            "TG_BOT_KEY=123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw1",
            SecretType::ApiKey,
            "123456789:",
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

#[test]
fn redact_hides_credentials_in_database_urls() {
    let registry = PatternRegistry::default();
    let input = "createdb failed for postgres://app:hunter2secret@127.0.0.1:5432/rushdino_env_ab12";
    let redacted = registry.redact(input);
    assert!(!redacted.contains("hunter2secret"), "{redacted}");
    assert!(
        redacted.contains("[REDACTED:password:sha256:"),
        "{redacted}"
    );
    assert!(
        redacted.contains("127.0.0.1:5432/rushdino_env_ab12"),
        "{redacted}"
    );
    // A URL without a password is not a secret.
    assert!(registry.scan("postgres://127.0.0.1:5432/app").is_empty());
}

#[test]
fn redact_hides_rushdino_caller_tokens_at_every_sensitivity() {
    let token = format!("rdct_{}", "0f".repeat(32));
    let input = format!("caller {token} used");
    for sensitivity in [
        Sensitivity::Relaxed,
        Sensitivity::Standard,
        Sensitivity::Strict,
    ] {
        let redacted = PatternRegistry::with_sensitivity(sensitivity).redact(&input);
        assert!(!redacted.contains(&token), "{redacted}");
        assert!(
            redacted.starts_with("caller [REDACTED:api_key:sha256:"),
            "{redacted}"
        );
    }
    // Short or non-hex look-alikes are left alone.
    assert!(PatternRegistry::default().scan("rdct_short").is_empty());
}
