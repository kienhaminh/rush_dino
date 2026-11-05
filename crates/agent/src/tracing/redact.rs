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
        out.truncate(out.floor_char_boundary(max_bytes));
        (out, truncated)
    }
}

/// Check original strings before JSON escaping can disguise configured secrets.
pub(crate) fn json_strings_unchanged(
    value: &serde_json::Value,
    unchanged: &impl Fn(&str) -> bool,
) -> bool {
    match value {
        serde_json::Value::String(text) => unchanged(text),
        serde_json::Value::Array(values) => values
            .iter()
            .all(|value| json_strings_unchanged(value, unchanged)),
        serde_json::Value::Object(fields) => fields
            .iter()
            .all(|(key, value)| unchanged(key) && json_strings_unchanged(value, unchanged)),
        _ => true,
    }
}
