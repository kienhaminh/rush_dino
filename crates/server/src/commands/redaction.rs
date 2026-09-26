//! Redaction of configured credentials, task tokens and secret patterns
//! before command output or artifact bytes are persisted.
use rushdino_common::commands::CommandResult;
use rushdino_security::{grants::TASK_TOKEN_PREFIX, guardrail::pattern_registry::PatternRegistry};
use serde_json::Value;

const CREDENTIAL: &[u8] = b"[REDACTED:credential]";
const TOKEN: &[u8] = b"[REDACTED:task_token]";

pub struct Redactor {
    literals: Vec<Vec<u8>>,
    patterns: PatternRegistry,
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
        Self {
            literals,
            patterns: PatternRegistry::default(),
        }
    }

    /// Credentials and task tokens anywhere in the bytes, then secret
    /// patterns when the bytes are text.
    pub fn redact_bytes(&self, bytes: Vec<u8>) -> (Vec<u8>, bool) {
        let mut out = self.redact_literals(bytes.clone());
        if let Ok(text) = std::str::from_utf8(&out) {
            let redacted = self.patterns.redact(text);
            if redacted != text {
                out = redacted.into_bytes();
            }
        }
        let changed = out != bytes;
        (out, changed)
    }

    /// Credentials and task tokens in every string of a result.
    pub fn redact_value(&self, value: &mut Value) {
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

    fn redact_literals(&self, mut bytes: Vec<u8>) -> Vec<u8> {
        for literal in &self.literals {
            bytes = replace(&bytes, literal, |_| literal.len(), CREDENTIAL);
        }
        let prefix = TASK_TOKEN_PREFIX.as_bytes();
        replace(
            &bytes,
            prefix,
            |rest| {
                prefix.len()
                    + rest[prefix.len()..]
                        .iter()
                        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'-' || **b == b'_')
                        .count()
            },
            TOKEN,
        )
    }
}

/// Replaces each occurrence of `needle`; `span` gives the matched length
/// from the start of the occurrence.
fn replace(haystack: &[u8], needle: &[u8], span: impl Fn(&[u8]) -> usize, with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            out.extend_from_slice(with);
            at += span(&haystack[at..]).max(1);
        } else {
            out.push(haystack[at]);
            at += 1;
        }
    }
    out
}
