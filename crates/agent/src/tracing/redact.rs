use std::sync::Arc;

use rushdino_security::guardrail::pattern_registry::PatternRegistry;

pub struct ExcerptRedactor {
    registry: Arc<PatternRegistry>,
    secrets: Vec<String>,
    max_bytes: usize,
}

impl ExcerptRedactor {
    pub fn new(secrets: Vec<String>, max_bytes: usize) -> Self {
        let mut secrets = secrets
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| s.len() >= 4)
            .collect::<Vec<_>>();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();
        Self {
            registry: Arc::new(PatternRegistry::default()),
            secrets,
            max_bytes,
        }
    }

    pub fn redact(&self, text: &str) -> String {
        self.redact_with_limit(text, self.max_bytes).0
    }

    pub fn redact_with_limit(&self, text: &str, max_bytes: usize) -> (String, bool) {
        let mut out = text.to_owned();
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "[REDACTED:credential]");
            }
        }
        out = self.registry.redact(&out);
        let truncated = out.len() > max_bytes;
        (truncate_bytes(&out, max_bytes), truncated)
    }
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
