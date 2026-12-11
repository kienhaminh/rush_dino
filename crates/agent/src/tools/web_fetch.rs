use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use std::sync::Arc;

use rushdino_common::Result;
use rushdino_providers::Provider;

use crate::{
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    web_page::{PageBody, PageFetcher},
};

#[derive(Deserialize, JsonSchema)]
pub struct WebFetchArgs {
    /// HTTP or HTTPS URL to fetch.
    pub url: String,
    /// Maximum characters to return (truncates when exceeded).
    #[serde(alias = "maxChars")]
    #[schemars(range(min = 100))]
    pub max_chars: Option<u64>,
}

pub struct WebFetchTool {
    pub(crate) fetcher: PageFetcher,
}

impl WebFetchTool {
    pub fn new() -> Self {
        Self {
            fetcher: PageFetcher::new(),
        }
    }

    pub fn with_provider(self, provider: Arc<Provider>) -> Self {
        Self {
            fetcher: self.fetcher.with_provider(provider),
        }
    }

    pub fn with_allowed_hosts(self, hosts: Vec<String>) -> Self {
        Self {
            fetcher: self.fetcher.with_allowed_hosts(hosts),
        }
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
        let page = self.fetcher.fetch(ctx, &args.url, args.max_chars).await?;
        Ok(match page.body {
            PageBody::TooLarge(error) => json!({
                "url": args.url,
                "status": page.status,
                "content_type": page.content_type,
                "error": error,
                "truncated": true
            }),
            PageBody::Text { text, truncated } => json!({
                "url": args.url,
                "status": page.status,
                "content_type": page.content_type,
                "truncated": truncated,
                "length": text.len(),
                "text": text
            }),
        })
    }
}

#[cfg(test)]
#[path = "web_fetch_tests.rs"]
mod tests;
