use super::output_scanner::*;
use super::pattern_registry::PatternRegistry;
use std::sync::Arc;

#[test]
fn redacts_every_secret_in_command_output() {
    let scanner = OutputScanner::new(Arc::new(PatternRegistry::default()));
    let result =
        scanner.scan("Connection string: postgres://user:sk-abc123def456ghi789jkl012@host/db");
    assert!(!result.contains("sk-abc123"));
    assert!(result.contains("[REDACTED:api_key:sha256:"));

    let result = scanner
        .scan("KEY1=sk-abc123def456ghi789jkl012\nKEY2=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef12");
    assert!(!result.contains("sk-abc123"));
    assert!(!result.contains("ghp_ABCDEF"));
}
