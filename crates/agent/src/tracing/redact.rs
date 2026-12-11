use std::sync::Arc;

use rushdino_security::SecretRedactor;

pub struct ExcerptRedactor {
    redactor: Arc<SecretRedactor>,
    max_bytes: usize,
}

impl ExcerptRedactor {
    pub fn new(secrets: Vec<String>, max_bytes: usize) -> Self {
        Self::from_shared(Arc::new(SecretRedactor::new(secrets)), max_bytes)
    }

    pub fn from_shared(redactor: Arc<SecretRedactor>, max_bytes: usize) -> Self {
        Self {
            redactor,
            max_bytes,
        }
    }

    pub(crate) fn secret_redactor(&self) -> Arc<SecretRedactor> {
        self.redactor.clone()
    }

    pub fn redact(&self, text: &str) -> String {
        self.redact_with_limit(text, self.max_bytes).0
    }

    pub fn redact_with_limit(&self, text: &str, max_bytes: usize) -> (String, bool) {
        self.redactor.redact_with_limit(text, max_bytes)
    }
}
