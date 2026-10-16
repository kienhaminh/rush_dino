//! Server API calls that change credentials, delete data or release the kill switch.
//!
//! The CLI refuses them without `--yes`, and the shell detector asks the user before an agent sends
//! them. Every `DELETE` counts, so a new delete route is covered without being listed.

use serde_json::Value;

#[cfg(test)]
#[path = "api_danger_tests.rs"]
mod tests;

const CREDENTIALS: &str = "changes credentials";
const DELETES: &str = "deletes data";
const RELEASES: &str = "releases the kill switch";
const SECURITY: &str = "changes security settings";

const RULES: [(&str, &str, &str); 8] = [
    ("PATCH", "/api/credentials", CREDENTIALS),
    ("POST", "/api/profiles", CREDENTIALS),
    ("PUT", "/api/profiles/:id", CREDENTIALS),
    (
        "POST",
        "/api/providers/:id/connect-oauth/:step",
        CREDENTIALS,
    ),
    (
        "POST",
        "/api/providers/openrouter/connect/:step",
        CREDENTIALS,
    ),
    ("POST", "/api/telegram/pairing", CREDENTIALS),
    ("POST", "/api/epochs/retention", DELETES),
    ("POST", "/api/sessions/:id/reset", DELETES),
];

/// Why `method path` with `body` needs an explicit OK, or `None` when it does not. `body: None`
/// means the body is unknown, so a route whose danger depends on it counts as dangerous.
pub fn dangerous(method: &str, path: &str, body: Option<&str>) -> Option<&'static str> {
    let method = method.to_ascii_uppercase();
    let segments = segments(path);
    let is = |pattern: &str| matches(&segments, pattern);
    if method == "DELETE" {
        return Some(DELETES);
    }
    if let Some((_, _, reason)) = RULES
        .iter()
        .find(|(rule_method, pattern, _)| *rule_method == method && is(pattern))
    {
        return Some(reason);
    }
    let parsed = body.and_then(|body| serde_json::from_str::<Value>(body).ok());
    if method == "POST" && is("/api/system/kill-switch") {
        let engages = parsed.is_some_and(|v| v.get("engaged") == Some(&Value::Bool(true)));
        return (!engages).then_some(RELEASES);
    }
    if method == "PATCH" && is("/api/config") {
        let safe =
            parsed.is_some_and(|v| v.as_object().is_some_and(|o| !o.contains_key("security")));
        return (!safe).then_some(SECURITY);
    }
    None
}

fn matches(segments: &[String], pattern: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    pattern.len() == segments.len()
        && pattern
            .iter()
            .zip(segments)
            .all(|(want, got)| want.starts_with(':') || want == got)
}

fn segments(path: &str) -> Vec<String> {
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect()
}

fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
