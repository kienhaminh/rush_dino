//! Preserve this run's public web references for the coordinator, even when
//! the source bot's only response after delegation was the Board receipt.
use crate::tool_router::ToolTimingRecord;
use rushdino_security::{spotlight, validation::validate_url};
use serde_json::{json, Value};

const MAX_SOURCES: usize = 8;
const MAX_BYTES: usize = 4_800;

pub(super) fn private_draft(mut draft: String, timing: &[ToolTimingRecord]) -> Option<String> {
    if draft.trim() == super::BOARD_ACK {
        draft.clear();
    }
    let mut sources = String::new();
    let mut seen = Vec::<String>::new();
    // Reserve the budget for pages actually read before listing search hits.
    for tool in ["web_fetch", "web_search"] {
        for call in timing.iter().filter(|r| !r.is_error && r.tool_name == tool) {
            if seen.len() == MAX_SOURCES {
                break;
            }
            let Some(output) = tool_json(&call.result) else {
                continue;
            };
            let mut append = |item: &Value, label: &str| {
                let Some(url) = item["url"].as_str().filter(|s| public_link(s)) else {
                    return;
                };
                if seen.len() == MAX_SOURCES || seen.iter().any(|s| s == url) {
                    return;
                }
                let label: String = label.trim().chars().take(180).collect();
                let line = json!({"source":tool,"url":url,"preview":label}).to_string();
                if sources.len() + line.len() < MAX_BYTES {
                    sources.push_str(&line);
                    sources.push('\n');
                    seen.push(url.to_owned());
                }
            };
            if tool == "web_fetch" {
                if !matches!(output["status"].as_u64(), Some(200..=299))
                    || output.get("error").is_some()
                {
                    continue;
                }
                if let Some(text) = output["text"].as_str().filter(|s| !s.trim().is_empty()) {
                    append(&output, text);
                }
            } else {
                let searches = output["searches"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| std::slice::from_ref(&output));
                for search in searches.iter().filter(|s| s.get("error").is_none()) {
                    for item in search["results"].as_array().into_iter().flatten() {
                        append(item, item["title"].as_str().unwrap_or_default());
                    }
                }
            }
        }
    }
    if !sources.is_empty() {
        if !draft.trim().is_empty() {
            draft.push_str("\n\n");
        }
        draft.push_str(&spotlight::wrap("web_sources", sources.trim_end()));
    }
    (!draft.trim().is_empty()).then_some(draft)
}

// The router stores the redacted spotlight envelope, including the warning
// line. Parse the complete JSON only, never scan page text or tool arguments.
fn tool_json(output: &str) -> Option<Value> {
    let body = if output.starts_with("<outside-content ") {
        output
            .splitn(3, '\n')
            .nth(2)?
            .rsplit_once("\n</outside-content ")?
            .0
    } else {
        output
    };
    serde_json::from_str(body).ok()
}

fn public_link(raw: &str) -> bool {
    let Ok(url) = validate_url(raw, &[]) else {
        return false;
    };
    matches!(url.scheme(), "https" | "http")
        && !raw.contains(char::is_whitespace)
        && !url
            .fragment()
            .is_some_and(|fragment| fragment.contains('='))
        && url.username().is_empty()
        && url.password().is_none()
        && url.domain().is_some_and(|domain| {
            let host = domain.trim_end_matches('.');
            host.contains('.')
                && ![".localhost", ".internal", ".local", ".lan"]
                    .iter()
                    .any(|suffix| host.ends_with(suffix))
        })
        && !url.query_pairs().any(|(key, _)| {
            let key = key.to_ascii_lowercase();
            matches!(
                key.as_str(),
                "sig" | "auth" | "access_code" | "code" | "pwd"
            ) || [
                "token",
                "secret",
                "key",
                "signature",
                "password",
                "authorization",
                "session",
                "credential",
            ]
            .iter()
            .any(|part| key.contains(part))
        })
}

#[cfg(test)]
#[path = "board_sources_tests.rs"]
mod tests;
