use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use rushdino_common::{service_usage::ServiceUsageStore, Result};

use crate::{
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    web_search_client::{SearchClient, CALL_TIMEOUT},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchArgs {
    /// Search query string
    pub query: Option<String>,
    /// Several search queries run in one call, one per topic
    #[schemars(length(max = 5))]
    pub queries: Option<Vec<String>>,
    /// Maximum number of results per query (default 5, max 20)
    #[schemars(range(min = 1, max = 20))]
    pub max_results: Option<u64>,
}

pub struct WebSearchTool {
    client: SearchClient,
}

impl WebSearchTool {
    pub fn new(endpoint: String, api_key: Option<String>) -> Self {
        Self {
            client: SearchClient::new(endpoint, api_key),
        }
    }

    pub fn with_allowed_hosts(self, hosts: Vec<String>) -> Self {
        Self {
            client: self.client.with_allowed_hosts(hosts),
        }
    }

    pub fn with_usage_store(self, usage_store: Arc<ServiceUsageStore>) -> Self {
        Self {
            client: self.client.with_usage_store(usage_store),
        }
    }

    pub fn with_min_interval(self, interval: Duration) -> Self {
        Self {
            client: self.client.with_min_interval(interval),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_max_response_bytes(self, max_bytes: usize) -> Self {
        Self {
            client: self.client.with_max_response_bytes(max_bytes),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_request_timeout(self, timeout: Duration) -> Self {
        Self {
            client: self.client.with_request_timeout(timeout),
        }
    }
}

#[async_trait]
impl TypedTool for WebSearchTool {
    type Args = WebSearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "web_search"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::PublicOrCurrentChat
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("web_search", ToolCategory::Web)
            .with_concurrency_safe(true)
            .with_max_calls_per_turn(1)
            .with_timeout(CALL_TIMEOUT)
    }

    fn description(&self) -> &str {
        "Search the web via TinyFish Search API. Returns structured results with titles, URLs, \
         and snippets. Allowed once per turn: put every topic you need in `queries` \
         (up to 5) in that one call. If results are insufficient, use web_fetch to read \
         specific URLs rather than searching again."
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        self.client
            .run(args.query, args.queries, args.max_results)
            .await
    }
}

#[cfg(test)]
#[path = "web_search_tests.rs"]
mod tests;
