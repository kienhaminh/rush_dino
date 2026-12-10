use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use rushdino_common::{
    error::RefusalKind,
    provider_failure::{ProviderErrorKind, ProviderFailure},
    service_usage::ServiceUsageStore,
    AppError, Result,
};
use rushdino_security::validation::validate_url;

use crate::{
    tool_call_metrics::NOT_CONFIGURED,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

const MAX_QUERIES: usize = 5;
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 4 * 1024;
/// Gentle spacing between batched TinySearch requests (Hobby plan allows 30 req/min).
const TINYFISH_MIN_INTERVAL: Duration = Duration::from_millis(250);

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
    client: reqwest::Client,
    endpoint: String,
    api_key: Option<String>,
    usage_store: Option<Arc<ServiceUsageStore>>,
    /// Hosts explicitly allowed even if they resolve to private IPs (empty = public IPs only).
    allowed_external_hosts: Vec<String>,
    min_interval: Duration,
    max_response_bytes: usize,
    last_request: Mutex<Option<Instant>>,
}

impl WebSearchTool {
    pub fn new(endpoint: String, api_key: Option<String>) -> Self {
        Self::with_timeout(endpoint, api_key, CALL_TIMEOUT)
    }

    fn with_timeout(endpoint: String, api_key: Option<String>, timeout: Duration) -> Self {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            endpoint: endpoint.trim().to_owned(),
            api_key: api_key.map(|k| k.trim().to_owned()),
            usage_store: None,
            allowed_external_hosts: Vec::new(),
            min_interval: TINYFISH_MIN_INTERVAL,
            max_response_bytes: MAX_RESPONSE_BYTES,
            last_request: Mutex::new(None),
        }
    }

    pub fn with_allowed_hosts(mut self, hosts: Vec<String>) -> Self {
        self.allowed_external_hosts = hosts;
        self
    }

    pub fn with_usage_store(mut self, usage_store: Arc<ServiceUsageStore>) -> Self {
        self.usage_store = Some(usage_store);
        self
    }

    pub fn with_min_interval(mut self, interval: Duration) -> Self {
        self.min_interval = interval;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_max_response_bytes(mut self, max_bytes: usize) -> Self {
        self.max_response_bytes = max_bytes;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        self
    }

    /// `query` first, then `queries`, trimmed and deduplicated.
    fn collect_queries(query: Option<String>, listed: Option<Vec<String>>) -> Result<Vec<String>> {
        let mut queries: Vec<String> = Vec::new();
        for candidate in query.into_iter().chain(listed.into_iter().flatten()) {
            let trimmed = candidate.trim();
            if !trimmed.is_empty() && !queries.iter().any(|q| q == trimmed) {
                queries.push(trimmed.to_owned());
            }
        }
        if queries.is_empty() {
            return Err(AppError::Validation(
                "query or queries is required".to_owned(),
            ));
        }
        if queries.len() > MAX_QUERIES {
            return Err(AppError::Validation(format!(
                "at most {MAX_QUERIES} queries per call, got {}; keep the most useful ones",
                queries.len()
            )));
        }
        Ok(queries)
    }

    async fn search(
        &self,
        endpoint: &reqwest::Url,
        api_key: &str,
        query: &str,
        max_results: usize,
    ) -> Result<Value> {
        let trace = crate::tracing::scope::current();
        {
            let mut last = self.last_request.lock().await;
            if let Some(previous) = *last {
                let wait = self.min_interval.saturating_sub(previous.elapsed());
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
            }
            *last = Some(Instant::now());
        }

        let response = self
            .client
            .get(endpoint.clone())
            .header("X-API-Key", api_key)
            .query(&[("query", query)])
            .send()
            .await;

        if let Some(trace) = trace {
            trace.record_bot_service("service:tinyfish").await;
        }

        let response = match response {
            Ok(response) if response.status().is_success() => {
                if let Some(usage_store) = &self.usage_store {
                    let cost = is_canonical_tinyfish_endpoint(endpoint).then_some(0.005);
                    usage_store.record("tinyfish", "web_search", cost).await;
                }
                response
            }
            Ok(response) => {
                let status = response.status();
                let body = read_error_snippet(response, MAX_ERROR_BODY_BYTES).await;
                return Err(AppError::ProviderFailed(ProviderFailure::http(
                    status, &body,
                )));
            }
            Err(error) => {
                if let Some(usage_store) = &self.usage_store {
                    usage_store.record("tinyfish", "web_search", None).await;
                }
                return Err(AppError::ProviderFailed(ProviderFailure::request(
                    &error,
                    CALL_TIMEOUT,
                )));
            }
        };

        let body = read_bounded_body(response, self.max_response_bytes).await?;
        let payload: Value = serde_json::from_slice(&body)
            .map_err(|e| AppError::Agent(format!("web search parse error: {e}")))?;

        let results: Vec<Value> = payload
            .get("results")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .take(max_results)
                    .map(|item| {
                        let title = item
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let url = item.get("url").and_then(Value::as_str).unwrap_or_default();
                        let snippet = item
                            .get("snippet")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let date = item.get("date").and_then(Value::as_str).unwrap_or_default();
                        let mut result = json!({
                            "title": title,
                            "url": url,
                        });
                        if !snippet.is_empty() {
                            result["snippet"] = json!(snippet);
                        }
                        if !date.is_empty() {
                            result["date"] = json!(date);
                        }
                        result
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(json!({
            "query": query,
            "count": results.len(),
            "results": results,
        }))
    }
}

fn is_canonical_tinyfish_endpoint(endpoint: &reqwest::Url) -> bool {
    endpoint.scheme() == "https"
        && endpoint.host_str() == Some("api.search.tinyfish.ai")
        && endpoint.port_or_known_default() == Some(443)
        && matches!(endpoint.path(), "" | "/")
        && endpoint.username().is_empty()
        && endpoint.password().is_none()
        && endpoint.query().is_none()
        && endpoint.fragment().is_none()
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

    /// Returns search results.
    fn returns_outside_content(&self, _args: &serde_json::Value) -> bool {
        true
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
        let batched = args.queries.is_some();
        let queries = Self::collect_queries(args.query, args.queries)?;

        let max_results = args.max_results.unwrap_or(5).min(20) as usize;

        let api_key = self
            .api_key
            .as_deref()
            .filter(|x| !x.is_empty())
            .ok_or_else(|| AppError::Refused {
                kind: RefusalKind::Invalid,
                code: NOT_CONFIGURED,
                message: "no TinyFish API key is configured; add it in Settings".to_owned(),
            })?;

        // SSRF guard: validate the search endpoint URL before issuing the request.
        // This prevents an operator misconfiguration from routing requests to internal IPs.
        let endpoint_url = validate_url(&self.endpoint, &self.allowed_external_hosts)
            .map_err(|e| AppError::Validation(format!("web_search endpoint blocked: {e}")))?;

        let mut searches = Vec::with_capacity(queries.len());
        let mut first_failure = None;
        for query in &queries {
            let search = self
                .search(&endpoint_url, api_key, query, max_results)
                .await;
            if !batched {
                return search;
            }
            match search {
                Ok(output) => searches.push(output),
                Err(err) => {
                    let rate_limited = matches!(&err, AppError::ProviderFailed(failure)
                        if failure.kind == ProviderErrorKind::RateLimited);
                    searches.push(json!({"query": query, "error": err.to_string()}));
                    first_failure.get_or_insert(err);
                    if rate_limited {
                        break;
                    }
                }
            }
        }
        if searches.iter().all(|search| search.get("error").is_some()) {
            if let Some(err) = first_failure {
                return Err(err);
            }
        }

        Ok(json!({"searches": searches}))
    }
}

async fn read_bounded_body(mut response: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>> {
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err(AppError::Agent(format!(
                "web search response exceeded max {max_bytes} bytes ({len} bytes)"
            )));
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| AppError::Agent(format!("web search body error: {e}")))?
    {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::Agent(format!(
                "web search response exceeded max {max_bytes} bytes"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn read_error_snippet(mut response: reqwest::Response, max_bytes: usize) -> String {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let remaining = max_bytes.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if body.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&body).chars().take(300).collect()
}

#[cfg(test)]
#[path = "web_search_tests.rs"]
mod tests;
