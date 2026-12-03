//! Redaction of configured credentials and known secret patterns from command results before they are returned.
use std::sync::Arc;

use rushdino_common::commands::CommandResult;
use rushdino_security::SecretRedactor;
use serde_json::Value;

pub struct Redactor {
    inner: Arc<SecretRedactor>,
}

impl Redactor {
    #[cfg(test)]
    pub fn new(secrets: Vec<String>) -> Self {
        Self::from_shared(Arc::new(SecretRedactor::new(secrets)))
    }

    pub fn from_shared(inner: Arc<SecretRedactor>) -> Self {
        Self { inner }
    }

    /// Everything a result carries that a caller or command could echo.
    pub fn redact_result(&self, result: &mut CommandResult) {
        self.inner.redact_json(&mut result.data);
        if let Some(error) = &mut result.error {
            let mut message = Value::String(std::mem::take(&mut error.message));
            self.inner.redact_json(&mut message);
            error.message = message.as_str().unwrap_or_default().to_owned();
            self.inner.redact_json(&mut error.details);
        }
    }
}

#[cfg(test)]
#[path = "redaction_tests.rs"]
mod tests;
