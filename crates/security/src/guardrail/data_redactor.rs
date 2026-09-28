use std::sync::Arc;

use super::pattern_registry::PatternRegistry;

/// Input filter that redacts secrets and PII before content enters the LLM context.
/// Does NOT block — only transforms content.
pub struct DataRedactor {
    registry: Arc<PatternRegistry>,
}

impl DataRedactor {
    pub fn new(registry: Arc<PatternRegistry>) -> Self {
        Self { registry }
    }

    /// Direct redaction — always returns the (possibly unchanged) text.
    pub fn redact(&self, text: &str) -> String {
        self.registry.redact(text)
    }
}
