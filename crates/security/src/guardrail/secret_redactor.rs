//! Live-updatable shared secret redactor combining literal credential replacement with regex pattern detection.

use std::sync::Arc;

use arc_swap::ArcSwap;
use serde_json::Value;

use super::pattern_registry::PatternRegistry;

const CREDENTIAL_PLACEHOLDER: &[u8] = b"[REDACTED:credential]";

/// Thread-safe, atomically swappable redactor used across tracing and command output redaction.
pub struct SecretRedactor {
    registry: PatternRegistry,
    literals: ArcSwap<Vec<Vec<u8>>>,
}

impl SecretRedactor {
    pub fn new(secrets: Vec<String>) -> Self {
        Self {
            registry: PatternRegistry::default(),
            literals: ArcSwap::from_pointee(compile_literals(secrets)),
        }
    }

    pub fn update_secrets(&self, secrets: Vec<String>) {
        self.literals.store(Arc::new(compile_literals(secrets)));
    }

    pub fn redact(&self, text: &str) -> String {
        let literals = self.literals.load();
        let after_literals = if literals.is_empty() {
            text.to_owned()
        } else {
            let mut bytes = text.as_bytes().to_vec();
            for literal in literals.iter() {
                bytes = replace_bytes(&bytes, literal, CREDENTIAL_PLACEHOLDER);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        };
        self.registry.redact(&after_literals)
    }

    pub fn redact_with_limit(&self, text: &str, max_bytes: usize) -> (String, bool) {
        let mut out = self.redact(text);
        let truncated = out.len() > max_bytes;
        if truncated {
            out.truncate(out.floor_char_boundary(max_bytes));
        }
        (out, truncated)
    }

    pub fn redact_json(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                let redacted = self.redact(text);
                if redacted != *text {
                    *text = redacted;
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact_json(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.redact_json(item)),
            _ => {}
        }
    }
}

fn compile_literals(secrets: Vec<String>) -> Vec<Vec<u8>> {
    let mut literals: Vec<Vec<u8>> = secrets
        .into_iter()
        .map(|s| s.trim().as_bytes().to_vec())
        .filter(|s| s.len() >= 4)
        .collect();
    literals.sort_by_key(|s| std::cmp::Reverse(s.len()));
    literals.dedup();
    literals
}

fn replace_bytes(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            out.extend_from_slice(with);
            at += needle.len().max(1);
        } else {
            out.push(haystack[at]);
            at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::SecretRedactor;
    use serde_json::json;

    #[test]
    fn redacts_literals_patterns_json_and_respects_char_boundaries() {
        let redactor = SecretRedactor::new(vec!["  my-secret-value  ".into(), "abc".into()]);
        assert_eq!(redactor.redact("short abc"), "short abc");
        assert_eq!(
            redactor.redact("val=my-secret-value"),
            "val=[REDACTED:credential]"
        );

        let pattern_out = redactor.redact("key=sk-ant-api03-abcdefghijklmnopqrstuvwxyz123456");
        assert!(!pattern_out.contains("sk-ant-api03"));

        let mut payload = json!({
            "secret": "Bearer my-secret-value",
            "nested": ["my-secret-value", 42]
        });
        redactor.redact_json(&mut payload);
        assert_eq!(payload["secret"], "Bearer [REDACTED:credential]");
        assert_eq!(payload["nested"][0], "[REDACTED:credential]");
        assert_eq!(payload["nested"][1], 42);

        let (clipped, truncated) = redactor.redact_with_limit("hello 世界", 7);
        assert!(truncated);
        assert_eq!(clipped, "hello ");

        redactor.update_secrets(vec!["new-rotated-secret".into()]);
        assert_eq!(redactor.redact("old my-secret-value"), "old my-secret-value");
        assert_eq!(
            redactor.redact("rotated new-rotated-secret"),
            "rotated [REDACTED:credential]"
        );
    }
}
