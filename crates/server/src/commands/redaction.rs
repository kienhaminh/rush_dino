//! Redaction of configured credentials, task tokens and secret patterns
//! before command output or artifact bytes are persisted.
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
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

    /// Redacts JSON strings without applying text patterns to JSON syntax.
    /// Returns `None` for non-JSON bytes so callers can retain normal text
    /// redaction for those artifacts. Unchanged JSON is returned byte for
    /// byte, preserving its original formatting and digest.
    pub fn redact_json_bytes(&self, bytes: &[u8]) -> Option<(Vec<u8>, bool)> {
        let mut value: Value = serde_json::from_slice(bytes).ok()?;
        let mut changed = false;
        self.redact_json_value(&mut value, &mut changed);
        if !changed {
            return Some((bytes.to_vec(), false));
        }
        serde_json::to_vec(&value)
            .ok()
            .map(|redacted| (redacted, true))
    }

    /// Returns whether raw executable input contains a configured credential
    /// or task token. Callers that store executable input must reject it
    /// rather than rewriting source or data through heuristic redaction.
    pub fn contains_credential_or_task_token(&self, bytes: &[u8]) -> bool {
        self.literals
            .iter()
            .any(|literal| bytes.windows(literal.len()).any(|window| window == literal))
            || bytes
                .windows(TASK_TOKEN_PREFIX.len())
                .any(|window| window == TASK_TOKEN_PREFIX.as_bytes())
    }

    /// Keeps executable input exact while refusing known credentials and
    /// task tokens before those bytes are persisted.
    pub fn execution_input_bytes(&self, bytes: Vec<u8>) -> Result<Vec<u8>, CommandError> {
        if self.contains_credential_or_task_token(&bytes) {
            return Err(CommandError::new(
                ErrorCode::InvalidArguments,
                "script source or input contains a configured secret and cannot be persisted",
            ));
        }
        Ok(bytes)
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

    fn redact_json_value(&self, value: &mut Value, changed: &mut bool) {
        match value {
            Value::String(text) => {
                let (redacted, did_change) = self.redact_json_string(text);
                if did_change {
                    *text = redacted;
                    *changed = true;
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.redact_json_value(item, changed);
                }
            }
            Value::Object(map) => {
                let entries = std::mem::take(map);
                for (key, mut item) in entries {
                    let (mut safe_key, key_changed) = self.redact_json_string(&key);
                    if key_changed {
                        *changed = true;
                    }

                    if key_carries_secret(&key) {
                        let already_redacted = item.as_str().is_some_and(is_redaction_marker);
                        if !item.is_null()
                            && (!already_redacted
                                || item.as_str().is_some_and(|text| {
                                    self.contains_credential_or_task_token(text.as_bytes())
                                }))
                        {
                            item = Value::String("[REDACTED:credential]".to_owned());
                            *changed = true;
                        }
                    } else {
                        self.redact_json_value(&mut item, changed);
                    }

                    // Redacted keys can collide with an existing key. Keep
                    // both values while ensuring the output key stays safe.
                    let base = safe_key.clone();
                    let mut suffix = 2usize;
                    while map.contains_key(&safe_key) {
                        safe_key = format!("{base}_{suffix}");
                        suffix += 1;
                    }
                    map.insert(safe_key, item);
                }
            }
            _ => {}
        }
    }

    fn redact_json_string(&self, text: &str) -> (String, bool) {
        let mut output = String::with_capacity(text.len());
        let mut cursor = 0;
        let mut search = 0;
        let mut changed = false;
        while let Some(relative) = text[search..].find("[REDACTED:") {
            let start = search + relative;
            let Some(end) = redaction_marker_end(text, start) else {
                search = start + "[REDACTED:".len();
                continue;
            };
            let (prefix, did_change) = self.redact_bytes(text.as_bytes()[cursor..start].to_vec());
            output.push_str(&String::from_utf8_lossy(&prefix));
            changed |= did_change;
            let marker = &text[start..end];
            if self.contains_credential_or_task_token(marker.as_bytes()) {
                let (redacted, did_change) = self.redact_bytes(marker.as_bytes().to_vec());
                output.push_str(&String::from_utf8_lossy(&redacted));
                changed |= did_change;
            } else {
                output.push_str(marker);
            }
            cursor = end;
            search = end;
        }
        let (suffix, did_change) = self.redact_bytes(text.as_bytes()[cursor..].to_vec());
        output.push_str(&String::from_utf8_lossy(&suffix));
        changed |= did_change;
        (output, changed)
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

fn key_carries_secret(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    ["password", "passwd", "secret", "credential", "credentials"]
        .iter()
        .any(|suffix| normalized.ends_with(*suffix))
        || ["token", "apikey", "accesskey", "privatekey", "clientkey"]
            .iter()
            .any(|name| normalized == *name || normalized.ends_with(*name))
        || ["accesstokens", "authtokens", "bearertokens", "clienttokens"]
            .iter()
            .any(|name| normalized == *name)
        || matches!(
            normalized.as_str(),
            "authorization" | "cookie" | "setcookie"
        )
}

fn is_redaction_marker(text: &str) -> bool {
    redaction_marker_end(text, 0) == Some(text.len())
}

fn redaction_marker_end(text: &str, start: usize) -> Option<usize> {
    let rest = text.get(start..)?.strip_prefix("[REDACTED:")?;
    let close = rest.find(']')?;
    let marker = &rest[..close];
    if matches!(marker, "credential" | "task_token") {
        return Some(start + "[REDACTED:".len() + close + 1);
    }
    let (kind, hash) = marker.split_once(":sha256:")?;
    if !matches!(
        kind,
        "private_key" | "api_key" | "password" | "credit_card" | "ssn" | "pii"
    ) || hash.len() != 16
        || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(start + "[REDACTED:".len() + close + 1)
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

#[cfg(test)]
#[path = "redaction_tests.rs"]
mod tests;
