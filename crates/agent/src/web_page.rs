//! Fetching one web page for a bot: the address and every redirect checked against private
//! networks (a turn from an outside chat gets no allowed private hosts), the body bounded,
//! and an HTML page reduced to its readable text. A model condenses a page that is longer than
//! what the bot takes in, when one is available.

use std::sync::Arc;

use serde_json::Value;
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

use crate::tool_contract::ToolContext;

const DEFAULT_MAX_CHARS: usize = 50_000;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 2_000_000;
const DEFAULT_TIMEOUT_SECS: u64 = 30;
/// An HTML page up to this length goes to the bot as it is, unless the bot asks for another
/// length. A model takes longer to condense a page than the bot takes to read it.
const PLAIN_PAGE_CHARS: usize = 20_000;
const LLM_INPUT_LIMIT: usize = 40_000;
const LLM_EXTRACT_MAX_TOKENS: u32 = 2048;

pub(crate) struct PageFetcher {
    max_chars: usize,
    pub(crate) max_response_bytes: usize,
    timeout_secs: u64,
    allowed_external_hosts: Vec<String>,
    provider: Option<Arc<Provider>>,
}

pub(crate) struct FetchedPage {
    pub status: u16,
    pub content_type: String,
    pub body: PageBody,
}

pub(crate) enum PageBody {
    /// The body was larger than allowed; holds why it was not read.
    TooLarge(String),
    Text {
        text: String,
        truncated: bool,
    },
}

impl PageFetcher {
    pub(crate) fn new() -> Self {
        Self {
            max_chars: DEFAULT_MAX_CHARS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            allowed_external_hosts: Vec::new(),
            provider: None,
        }
    }

    pub(crate) fn with_provider(mut self, provider: Arc<Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    pub(crate) fn with_allowed_hosts(mut self, hosts: Vec<String>) -> Self {
        self.allowed_external_hosts = hosts;
        self
    }

    /// Fetches `url`, following at most 3 redirects. The text is cut at `max_chars`
    /// characters, kept between 100 and 50,000 (the default).
    pub(crate) async fn fetch(
        &self,
        ctx: &ToolContext,
        url: &str,
        max_chars: Option<u64>,
    ) -> Result<FetchedPage> {
        let url_str = url;
        let asked_chars = max_chars.map(|n| n as usize);
        let max_chars = max_chars
            .map(|n| n as usize)
            .unwrap_or(self.max_chars)
            .max(100)
            .min(self.max_chars);

        let mut current_url_str = url.to_owned();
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
                return Ok(FetchedPage {
                    status: status.as_u16(),
                    content_type,
                    body: PageBody::TooLarge(format!(
                        "Response body truncated: {len} bytes (max {})",
                        self.max_response_bytes
                    )),
                });
            }
        }

        let mut body = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|e| AppError::Agent(format!("web fetch body error: {e}")))?
        {
            if body.len().saturating_add(chunk.len()) > self.max_response_bytes {
                return Ok(FetchedPage {
                    status: status.as_u16(),
                    content_type,
                    body: PageBody::TooLarge(format!(
                        "Response body truncated: exceeded max {} bytes",
                        self.max_response_bytes
                    )),
                });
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
                .filter(|_| needs_condensing(&plain, asked_chars))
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

        Ok(FetchedPage {
            status: status.as_u16(),
            content_type,
            body: PageBody::Text {
                text: extracted,
                truncated,
            },
        })
    }
}

/// Whether the page is longer than what the bot takes in as it is.
fn needs_condensing(plain: &str, asked_chars: Option<usize>) -> bool {
    plain
        .chars()
        .nth(asked_chars.unwrap_or(PLAIN_PAGE_CHARS))
        .is_some()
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

    let system_instructions = include_str!("../../catalog/prompts/jobs/web-page-system.md");

    let user_prompt = format!(
        include_str!("../../catalog/prompts/jobs/web-page-user.md"),
        url = url,
        truncated_text = truncated_text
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
        tools_off: false,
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
#[path = "web_page_tests.rs"]
mod tests;
