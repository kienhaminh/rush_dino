use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use rushdino_common::security::validation::validate_and_resolve_url_async;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    constants::{
        WEB_FETCH_DEFAULT_MAX_CHARS as DEFAULT_MAX_CHARS,
        WEB_FETCH_DEFAULT_TIMEOUT as DEFAULT_TIMEOUT,
        WEB_FETCH_MAX_ALLOWED_CHARS as MAX_ALLOWED_CHARS, WEB_FETCH_MAX_REDIRECTS as MAX_REDIRECTS,
        WEB_FETCH_MAX_RESPONSE_BYTES as MAX_RESPONSE_BYTES,
        WEB_FETCH_MIN_MAX_CHARS as MIN_MAX_CHARS,
    },
    helpers::html::strip_html,
    react_loop::ToolOutput,
    sandbox::{AccessDecision, TurnSandbox},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebFetchArgs {
    url: String,
    #[serde(default)]
    max_chars: Option<usize>,
}

/// Fetches an HTTP or HTTPS resource with SSRF validation via `rushdino-common::security` and extracts
/// readable plain text for HTML responses.
pub struct WebFetchTool {
    timeout: Duration,
    allowed_hosts: Vec<String>,
    default_max_chars: usize,
    max_response_bytes: usize,
    sandbox: Option<TurnSandbox>,
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

impl WebFetchTool {
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            allowed_hosts: Vec::new(),
            default_max_chars: DEFAULT_MAX_CHARS,
            max_response_bytes: MAX_RESPONSE_BYTES,
            sandbox: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_allowed_hosts(mut self, hosts: Vec<String>) -> Self {
        self.allowed_hosts = hosts;
        self
    }

    pub fn with_sandbox(mut self, sandbox: TurnSandbox) -> Self {
        self.sandbox = Some(sandbox);
        self
    }

    async fn fetch_following_redirects(
        &self,
        initial_url: &str,
    ) -> Result<(reqwest::Url, reqwest::Response), String> {
        let mut current = initial_url.trim().to_owned();
        let mut hops = 0usize;

        loop {
            if let Some(sandbox) = &self.sandbox
                && let Ok(parsed_url) = reqwest::Url::parse(&current)
                && matches!(parsed_url.scheme(), "http" | "https")
                && let Some(host) = parsed_url.host_str()
            {
                match sandbox.check_host(host) {
                    AccessDecision::Allow => {}
                    AccessDecision::Deny { reason, .. } => {
                        return Err(format!(
                            "URL rejected (Net Zone 0 SSRF/sandbox deny): {reason}"
                        ));
                    }
                    AccessDecision::NeedsGrant {
                        kind,
                        value,
                        reason,
                    } => {
                        let _ = sandbox.record_pending(kind, &value, &reason).await;
                        return Err(format!(
                            "Sandbox blocked outbound request to '{value}': {reason}. \
                             A pending approval request was recorded. Ask the Operator to allow \
                             '{value}' in Settings › Sandbox or by naming the URL in chat."
                        ));
                    }
                }
            }

            let (url, addrs) = validate_and_resolve_url_async(&current, &self.allowed_hosts)
                .await
                .map_err(|e| format!("URL rejected: {e}"))?;

            let mut builder = reqwest::Client::builder()
                .timeout(self.timeout)
                .redirect(reqwest::redirect::Policy::none());
            if !addrs.is_empty()
                && let Some(host) = url.host_str()
            {
                let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
                builder = builder.resolve_to_addrs(host_unbracketed, &addrs);
            }
            let client = builder
                .build()
                .map_err(|e| format!("failed to build HTTP client: {e}"))?;

            let response = client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| format!("request failed: {e}"))?;

            if response.status().is_redirection() {
                if hops >= MAX_REDIRECTS {
                    return Err(format!("too many redirects (max {MAX_REDIRECTS})"));
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| "redirect response missing Location header".to_owned())?;
                let next = url
                    .join(location)
                    .map_err(|e| format!("invalid redirect URL '{location}': {e}"))?;
                current = next.to_string();
                hops += 1;
                continue;
            }

            return Ok((url, response));
        }
    }
}

#[async_trait]
impl Tool for WebFetchTool {
    fn name(&self) -> &str {
        "web_fetch"
    }

    fn description(&self) -> &str {
        "Fetch an http/https URL and return its text content (HTML tags are stripped)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "HTTP or HTTPS URL to fetch."
                },
                "max_chars": {
                    "type": "integer",
                    "minimum": MIN_MAX_CHARS,
                    "maximum": MAX_ALLOWED_CHARS,
                    "description": "Maximum number of characters to return (default 20000, clamped to 100..=50000)."
                }
            },
            "required": ["url"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: WebFetchArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };

        let (url, response) = match self.fetch_following_redirects(&parsed.url).await {
            Ok(pair) => pair,
            Err(msg) => return ToolOutput::err(msg),
        };
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();

        let mut body = Vec::new();
        let mut truncated = false;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(b) => b,
                Err(e) => return ToolOutput::err(format!("failed reading response body: {e}")),
            };
            let remaining = self.max_response_bytes.saturating_sub(body.len());
            if bytes.len() > remaining {
                body.extend_from_slice(&bytes[..remaining]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&bytes);
        }

        let raw_text = String::from_utf8_lossy(&body);
        let text = if content_type.to_ascii_lowercase().contains("html") {
            strip_html(&raw_text)
        } else {
            raw_text.into_owned()
        };

        let max_chars = parsed
            .max_chars
            .unwrap_or(self.default_max_chars)
            .clamp(MIN_MAX_CHARS, MAX_ALLOWED_CHARS);
        let final_text = truncate_chars(&text, max_chars);
        let truncated = truncated || final_text.len() < text.len();

        let payload = json!({
            "url": url.as_str(),
            "status": status.as_u16(),
            "content_type": content_type,
            "truncated": truncated,
            "text": final_text,
        })
        .to_string();

        if status.as_u16() >= 400 {
            ToolOutput::err(payload)
        } else {
            ToolOutput::ok(payload)
        }
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> &str {
    text.char_indices()
        .nth(max_chars)
        .map_or(text, |(end, _)| &text[..end])
}
