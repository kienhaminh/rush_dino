use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};
use rushdino_security::validation::{validate_and_resolve_url_async, ValidationError};

use crate::tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool};

const DEFAULT_MAX_CHARS: usize = 50_000;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 2_000_000;
const DEFAULT_TIMEOUT_SECS: u64 = 30;
const LLM_INPUT_LIMIT: usize = 40_000;
const LLM_EXTRACT_MAX_TOKENS: u32 = 2048;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebFetchArgs {
    /// HTTP or HTTPS URL to fetch.
    pub url: String,
    /// Maximum characters to return (truncates when exceeded).
    #[schemars(range(min = 100))]
    pub max_chars: Option<u64>,
}

pub struct WebFetchTool {
    max_chars: usize,
    max_response_bytes: usize,
    timeout_secs: u64,
    allowed_external_hosts: Vec<String>,
    provider: Option<Arc<Provider>>,
}

impl WebFetchTool {
    pub fn new() -> Self {
        Self {
            max_chars: DEFAULT_MAX_CHARS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            allowed_external_hosts: Vec::new(),
            provider: None,
        }
    }

    pub fn with_provider(mut self, provider: Arc<Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    pub fn with_allowed_hosts(mut self, hosts: Vec<String>) -> Self {
        self.allowed_external_hosts = hosts;
        self
    }
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl TypedTool for WebFetchTool {
    type Args = WebFetchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "web_fetch"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::PublicOrCurrentChat
    }

    /// Returns web pages.
    fn returns_outside_content(&self, _args: &serde_json::Value) -> bool {
        true
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("web_fetch", ToolCategory::Web).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Fetch and extract readable content from a URL (HTML, JSON, or plain text). Use for lightweight page access without browser automation."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let url_str = args.url.as_str();
        let max_chars = args
            .max_chars
            .map(|n| n as usize)
            .unwrap_or(self.max_chars)
            .max(100)
            .min(self.max_chars);

        let mut current_url_str = args.url.clone();
        // A public link supplied in a group must stay on the public network at every hop.
        let from_channel = crate::channel_turn::channel_of_context(ctx).is_some();
        let allowed_hosts: &[String] = if from_channel {
            &[]
        } else {
            &self.allowed_external_hosts
        };
        let mut hops = 0usize;
        const MAX_REDIRECTS: usize = 3;

        let mut res = loop {
            let (url, resolved_addrs) =
                validate_and_resolve_url_async(&current_url_str, allowed_hosts)
                    .await
                    .map_err(|e: ValidationError| {
                        AppError::Validation(format!("web_fetch URL blocked: {e}"))
                    })?;

            if url.scheme() != "http" && url.scheme() != "https" {
                return Err(AppError::Validation("URL must be http or https".to_owned()));
            }

            let mut builder = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(self.timeout_secs))
                .redirect(reqwest::redirect::Policy::none());
            if let Some(host) = url.host_str() {
                let unbracketed = host.trim_start_matches('[').trim_end_matches(']');
                if !resolved_addrs.is_empty() && unbracketed.parse::<std::net::IpAddr>().is_err() {
                    builder = builder.resolve_to_addrs(unbracketed, &resolved_addrs);
                }
            }
            let client = builder
                .build()
                .map_err(|e| AppError::Agent(format!("http client build failed: {e}")))?;

            let res = client
                .get(url.as_str())
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                )
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
                )
                .send()
                .await
                .map_err(|e| {
                    AppError::ProviderFailed(rushdino_common::ProviderFailure::request(
                        &e,
                        std::time::Duration::from_secs(self.timeout_secs),
                    ))
                })?;

            if res.status().is_redirection() {
                if hops >= MAX_REDIRECTS {
                    return Err(AppError::Validation(
                        "web_fetch exceeded maximum redirects (3)".to_owned(),
                    ));
                }
                let Some(location) = res.headers().get("location").and_then(|v| v.to_str().ok())
                else {
                    break res;
                };
                let next_url = url.join(location).map_err(|e| {
                    AppError::Validation(format!("web_fetch invalid redirect target: {e}"))
                })?;
                current_url_str = next_url.into();
                hops += 1;
                continue;
            }
            break res;
        };

        let status = res.status();
        let content_type = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        if let Some(len) = res.content_length() {
            if len > self.max_response_bytes as u64 {
                return Ok(json!({
                    "url": url_str,
                    "status": status.as_u16(),
                    "contentType": content_type,
                    "error": format!("Response body truncated: {len} bytes (max {})", self.max_response_bytes),
                    "truncated": true
                }));
            }
        }

        let mut body = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|e| AppError::Agent(format!("web fetch body error: {e}")))?
        {
            if body.len().saturating_add(chunk.len()) > self.max_response_bytes {
                return Ok(json!({
                    "url": url_str,
                    "status": status.as_u16(),
                    "contentType": content_type,
                    "error": format!(
                        "Response body truncated: exceeded max {} bytes",
                        self.max_response_bytes
                    ),
                    "truncated": true
                }));
            }
            body.extend_from_slice(&chunk);
        }

        let text = String::from_utf8_lossy(&body).to_string();
        let mut extracted = text;

        if content_type.contains("application/json") {
            if let Ok(parsed) = serde_json::from_str::<Value>(&extracted) {
                extracted =
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| extracted.clone());
            }
        } else if content_type.contains("text/html") {
            let scoped = extract_main_content(&extracted);
            let plain = strip_html(&scoped);
            let provider = ctx
                .turn_provider
                .clone()
                .or_else(|| self.provider.clone())
                .filter(|provider| !(from_channel && provider.is_cli_headless()));
            extracted = if let Some(provider) = provider {
                match extract_with_llm(&provider, url_str, &plain, ctx).await {
                    Ok(summary) => summary,
                    Err(e) => {
                        tracing::warn!(url = url_str, error = %e, "LLM extraction failed, falling back to stripped text");
                        plain
                    }
                }
            } else {
                plain
            };
        }

        let truncated = extracted.len() > max_chars;
        if truncated {
            let boundary = extracted
                .char_indices()
                .take(max_chars)
                .last()
                .map(|(i, _)| i)
                .unwrap_or(0);
            extracted = format!(
                "{}\n…(truncated, {} chars total)…",
                &extracted[..boundary],
                extracted.len()
            );
        }

        Ok(json!({
            "url": url_str,
            "status": status.as_u16(),
            "contentType": content_type,
            "truncated": truncated,
            "length": extracted.len(),
            "text": extracted
        }))
    }
}

fn extract_main_content(html: &str) -> String {
    let lower = html.to_ascii_lowercase();

    if let Some(content) = extract_tag_content(html, &lower, "main") {
        return content;
    }
    if let Some(content) = extract_tag_content(html, &lower, "body") {
        return content;
    }
    html.to_owned()
}

fn extract_tag_content(html: &str, lower: &str, tag: &str) -> Option<String> {
    let open_pattern = format!("<{tag}");
    let close_pattern = format!("</{tag}>");

    let open_start = lower.find(&open_pattern)?;
    let after_open = lower[open_start..].find('>')? + open_start + 1;
    let close_start = lower[after_open..].find(&close_pattern)? + after_open;
    Some(html[after_open..close_start].to_owned())
}

fn strip_html(html: &str) -> String {
    let html_lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 3);
    let mut i = 0;

    while i < html.len() {
        if html.as_bytes()[i] != b'<' {
            let ch = html[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        let rest_lower = &html_lower[i..];

        let block_end = if rest_lower.starts_with("<script") {
            html_lower[i..].find("</script>").map(|e| i + e + 9)
        } else if rest_lower.starts_with("<style") {
            html_lower[i..].find("</style>").map(|e| i + e + 8)
        } else {
            None
        };

        if let Some(new_i) = block_end {
            i = new_i;
            out.push('\n');
            continue;
        }

        if let Some(end) = html[i..].find('>') {
            let tag_snippet = &html_lower[i..i + end + 1];
            let is_block = [
                "<div", "<p>", "<p ", "<br", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<li",
                "<tr", "<td", "<th", "<section", "<article", "<header", "<footer", "<main", "<nav",
                "</div", "</p", "</h1", "</h2", "</h3", "</h4", "</h5", "</h6", "</li", "</tr",
            ]
            .iter()
            .any(|t| tag_snippet.starts_with(t));
            i += end + 1;
            if is_block {
                out.push('\n');
            } else {
                out.push(' ');
            }
        } else {
            i += 1;
        }
    }

    let out = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…");

    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

async fn extract_with_llm(
    provider: &Provider,
    url: &str,
    text: &str,
    ctx: &ToolContext,
) -> Result<String> {
    let truncated_text = if text.len() > LLM_INPUT_LIMIT {
        let boundary = text
            .char_indices()
            .take(LLM_INPUT_LIMIT)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0);
        &text[..boundary]
    } else {
        text
    };

    let system_instructions = "You are a web content extraction assistant. \
         Extract the key information from web pages. \
         Remove navigation menus, headers, footers, ads, cookie notices, and other boilerplate. \
         Keep the main article or page content. \
         Preserve important facts, data, dates, and details. \
         Write in clean, readable prose. \
         Be comprehensive but concise.";

    let user_prompt = format!(
        "Extract the key information from this web page.\n\
         URL: {url}\n\n\
         Page content:\n{truncated_text}"
    );

    let request = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                system_instructions.to_owned(),
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, user_prompt),
        ],
        tools: None,
        temperature: Some(0.1),
        max_tokens: Some(LLM_EXTRACT_MAX_TOKENS),
        model: None,
        thinking_level: Some(ThinkingLevel::Off),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
    };

    let response = crate::tracing::traced::chat_with_context(
        provider,
        request,
        crate::tracing::Purpose::WebFetch,
        None,
        Some(ctx),
    )
    .await?;
    Ok(response.content)
}

#[cfg(test)]
#[path = "web_fetch_tests.rs"]
mod tests;
