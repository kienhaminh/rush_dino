//! Live-updatable shared secret redactor combining literal credential replacement with regex pattern detection.

use std::{borrow::Cow, sync::Arc};

use aho_corasick::{AhoCorasick, MatchKind};
use arc_swap::ArcSwap;
use serde_json::Value;

use super::{pattern_registry::PatternRegistry, types::Sensitivity};

const CREDENTIAL_PLACEHOLDER: &[u8] = b"[REDACTED:credential]";
const REDACT_SCAN_MARGIN: usize = 4096;

/// Thread-safe, atomically swappable redactor used across tracing and command output redaction.
pub struct SecretRedactor {
    registry: &'static PatternRegistry,
    matcher: ArcSwap<Option<AhoCorasick>>,
}

impl SecretRedactor {
    pub fn new(secrets: Vec<String>) -> Self {
        Self {
            registry: PatternRegistry::shared(Sensitivity::Standard),
            matcher: ArcSwap::from_pointee(compile_matcher(secrets)),
        }
    }

    pub fn update_secrets(&self, secrets: Vec<String>) {
        self.matcher.store(Arc::new(compile_matcher(secrets)));
    }

    /// Detect configured credentials and recognizable plaintext secrets in outgoing bytes.
    pub fn contains_secret(&self, bytes: &[u8]) -> bool {
        self.matcher
            .load()
            .as_ref()
            .as_ref()
            .is_some_and(|matcher| matcher.is_match(bytes))
            || self.registry.contains_secret(bytes)
    }

    /// Redacts secrets in `text`, borrowing `text` with zero allocations when clean.
    pub fn redact_cow<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let matcher = self.matcher.load();
        let after_literals: Cow<'a, str> = match matcher.as_ref() {
            Some(ac) => {
                let bytes = text.as_bytes();
                let mut matches = ac.find_iter(bytes);
                if let Some(first) = matches.next() {
                    let mut out = Vec::with_capacity(bytes.len());
                    out.extend_from_slice(&bytes[..first.start()]);
                    out.extend_from_slice(CREDENTIAL_PLACEHOLDER);
                    let mut last = first.end();
                    for m in matches {
                        out.extend_from_slice(&bytes[last..m.start()]);
                        out.extend_from_slice(CREDENTIAL_PLACEHOLDER);
                        last = m.end();
                    }
                    out.extend_from_slice(&bytes[last..]);
                    let s = String::from_utf8(out)
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                    Cow::Owned(s)
                } else {
                    Cow::Borrowed(text)
                }
            }
            None => Cow::Borrowed(text),
        };

        match after_literals {
            Cow::Borrowed(s) => self.registry.redact_cow(s),
            Cow::Owned(s) => match self.registry.redact_cow(&s) {
                Cow::Borrowed(_) => Cow::Owned(s),
                Cow::Owned(redacted) => Cow::Owned(redacted),
            },
        }
    }

    pub fn redact(&self, text: &str) -> String {
        self.redact_cow(text).into_owned()
    }

    pub fn redact_with_limit(&self, text: &str, max_bytes: usize) -> (String, bool) {
        let scan_limit = max_bytes.saturating_add(REDACT_SCAN_MARGIN);
        if text.len() > scan_limit {
            let scan_end = text.ceil_char_boundary(scan_limit);
            let mut out = self.redact(&text[..scan_end]);
            if out.len() > max_bytes {
                out.truncate(out.floor_char_boundary(max_bytes));
                return (out, true);
            }
            if scan_end < text.len() {
                let mut full = self.redact(text);
                let truncated = full.len() > max_bytes;
                if truncated {
                    full.truncate(full.floor_char_boundary(max_bytes));
                }
                return (full, truncated);
            }
            return (out, false);
        }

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
                if let Cow::Owned(redacted) = self.redact_cow(text) {
                    *text = redacted;
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact_json(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.redact_json(item)),
            _ => {}
        }
    }
}

fn compile_matcher(secrets: Vec<String>) -> Option<AhoCorasick> {
    let mut literals: Vec<Vec<u8>> = secrets
        .into_iter()
        .map(|s| s.trim().as_bytes().to_vec())
        .filter(|s| s.len() >= 4)
        .collect();
    if literals.is_empty() {
        return None;
    }
    literals.sort();
    literals.dedup();
    AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .build(&literals)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::SecretRedactor;
    use serde_json::json;
    use std::borrow::Cow;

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
        assert_eq!(
            redactor.redact("old my-secret-value"),
            "old my-secret-value"
        );
        assert_eq!(
            redactor.redact("rotated new-rotated-secret"),
            "rotated [REDACTED:credential]"
        );
    }

    #[test]
    fn clean_text_fast_path_borrows_without_allocation() {
        let redactor = SecretRedactor::new(vec!["top-secret-token".into()]);
        assert!(matches!(
            redactor.redact_cow("just a completely normal log line"),
            Cow::Borrowed("just a completely normal log line")
        ));

        let empty_redactor = SecretRedactor::new(Vec::new());
        assert!(matches!(
            empty_redactor.redact_cow("another clean message"),
            Cow::Borrowed("another clean message")
        ));
    }

    #[test]
    fn redacts_multiple_and_overlapping_literals_leftmost_longest() {
        let redactor = SecretRedactor::new(vec![
            "tok_1234".into(),
            "tok_1234_extended".into(),
            "other-secret".into(),
        ]);
        let out = redactor
            .redact("a=tok_1234_extended b=other-secret c=sk-abc123def456ghi789jkl012 d=tok_1234");
        assert!(out.contains("a=[REDACTED:credential]"), "{out}");
        assert!(out.contains("b=[REDACTED:credential]"), "{out}");
        assert!(out.contains("c=[REDACTED:api_key:sha256:"), "{out}");
        assert!(out.contains("d=[REDACTED:credential]"), "{out}");
        assert!(!out.contains("extended"), "{out}");
    }

    #[test]
    fn redact_with_limit_bounds_large_input_and_redacts_boundary_secrets() {
        let redactor = SecretRedactor::new(vec!["super-secret-boundary-token".into()]);
        let prefix = "x".repeat(100);
        let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz123456";
        let tail = "y".repeat(20_000);
        let full = format!("{prefix}{secret}{tail}");

        let (clipped, truncated) = redactor.redact_with_limit(&full, 128);
        assert!(truncated);
        assert!(clipped.len() <= 128);
        assert!(!clipped.contains("sk-ant-api03"), "{clipped}");
        assert!(clipped.contains("[REDACTED:"), "{clipped}");

        // Large clean output truncates cleanly on multi-byte char boundaries.
        let utf8_big = "🦀".repeat(5_000);
        let (utf8_clipped, utf8_truncated) = redactor.redact_with_limit(&utf8_big, 10);
        assert!(utf8_truncated);
        assert_eq!(utf8_clipped, "🦀🦀");
    }
}
