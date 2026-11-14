//! Redaction of configured credentials from command results before they are returned.
use rushdino_common::commands::CommandResult;
use serde_json::Value;

const CREDENTIAL: &[u8] = b"[REDACTED:credential]";

pub struct Redactor {
    literals: Vec<Vec<u8>>,
}

impl Redactor {
    pub fn new(secrets: Vec<String>) -> Self {
        let mut literals: Vec<Vec<u8>> = secrets
            .into_iter()
            .map(|s| s.trim().as_bytes().to_vec())
            .filter(|s| s.len() >= 4)
            .collect();
        literals.sort_by_key(|s| std::cmp::Reverse(s.len()));
        literals.dedup();
        Self { literals }
    }

    /// Everything a result carries that a caller or command could echo.
    pub fn redact_result(&self, result: &mut CommandResult) {
        self.redact_value(&mut result.data);
        if let Some(error) = &mut result.error {
            let mut message = Value::String(std::mem::take(&mut error.message));
            self.redact_value(&mut message);
            error.message = message.as_str().unwrap_or_default().to_owned();
            self.redact_value(&mut error.details);
        }
    }

    fn redact_value(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                let redacted = self.redact_literals(text.as_bytes().to_vec());
                if redacted != text.as_bytes() {
                    *text = String::from_utf8_lossy(&redacted).into_owned();
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact_value(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.redact_value(item)),
            _ => {}
        }
    }

    fn redact_literals(&self, mut bytes: Vec<u8>) -> Vec<u8> {
        for literal in &self.literals {
            bytes = replace(&bytes, literal, CREDENTIAL);
        }
        bytes
    }
}

/// Replaces each occurrence of `needle`.
fn replace(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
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
#[path = "redaction_tests.rs"]
mod tests;
