use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use rushdino_common::{
    error::RefusalKind,
    provider_failure::{ProviderErrorKind, ProviderFailure},
    service_usage::ServiceUsageStore,
    AppError, Result,
};
use rushdino_security::validation::validate_url;

use crate::{tool_call_metrics::NOT_CONFIGURED, tool_registry::Tool};

const MAX_QUERIES: usize = 5;
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Brave's free plan allows one request per second.
const BRAVE_MIN_INTERVAL: Duration = Duration::from_millis(1100);

pub struct WebSearchTool {
    endpoint: String,
    api_key: Option<String>,
    usage_store: Option<Arc<ServiceUsageStore>>,
    /// Hosts explicitly allowed even if they resolve to private IPs (empty = public IPs only).
    allowed_external_hosts: Vec<String>,
    min_interval: Duration,
    last_request: Mutex<Option<Instant>>,
}

impl WebSearchTool {
    pub fn new(endpoint: String, api_key: Option<String>) -> Self {
        Self {
            endpoint: endpoint.trim().to_owned(),
            api_key: api_key.map(|k| k.trim().to_owned()),
            usage_store: None,
            allowed_external_hosts: Vec::new(),
            min_interval: BRAVE_MIN_INTERVAL,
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

    /// `query` first, then `queries`, trimmed and deduplicated.
    fn queries(args: &Value) -> Result<Vec<String>> {
        let mut queries: Vec<String> = Vec::new();
        let listed = args.get("queries").and_then(Value::as_array);
        let candidates = args
            .get("query")
            .into_iter()
            .chain(listed.into_iter().flatten());
        for candidate in candidates {
            let Some(query) = candidate.as_str().map(str::trim) else {
                continue;
            };
            if !query.is_empty() && !queries.iter().any(|q| q == query) {
                queries.push(query.to_owned());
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
        let mut last = self.last_request.lock().await;
        if let Some(previous) = *last {
            let wait = self.min_interval.saturating_sub(previous.elapsed());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        let response = reqwest::Client::new()
            .get(endpoint.clone())
            .header("x-subscription-token", api_key)
            .query(&[("q", query), ("count", &max_results.to_string())])
            .send()
            .await;
        *last = Some(Instant::now());
        drop(last);

        let response = match response {
            Ok(response) if response.status().is_success() => {
                if let Some(usage_store) = &self.usage_store {
                    let cost = is_canonical_brave_endpoint(endpoint).then_some(0.005);
                    usage_store.record("brave", "web_search", cost).await;
                }
                response
            }
            Ok(response) => {
                let status = response.status();
                let body: String = response
                    .text()
                    .await
                    .unwrap_or_default()
                    .chars()
                    .take(300)
                    .collect();
                return Err(AppError::ProviderFailed(ProviderFailure::http(
                    status, &body,
                )));
            }
            Err(error) => {
                if let Some(usage_store) = &self.usage_store {
                    usage_store.record("brave", "web_search", None).await;
                }
                return Err(AppError::ProviderFailed(ProviderFailure::request(
                    &error,
                    CALL_TIMEOUT,
                )));
            }
        };

        let payload: Value = response
            .json()
            .await
            .map_err(|e| AppError::Agent(format!("web search parse error: {e}")))?;

        let results: Vec<Value> = payload
            .pointer("/web/results")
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
                        let description = item
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let age = item.get("age").and_then(Value::as_str).unwrap_or_default();
                        let mut result = json!({
                            "title": title,
                            "url": url,
                        });
                        if !description.is_empty() {
                            result["description"] = json!(description);
                        }
                        if !age.is_empty() {
                            result["age"] = json!(age);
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

fn is_canonical_brave_endpoint(endpoint: &reqwest::Url) -> bool {
    endpoint.scheme() == "https"
        && endpoint.host_str() == Some("api.search.brave.com")
        && endpoint.port_or_known_default() == Some(443)
        && endpoint.path() == "/res/v1/web/search"
        && endpoint.username().is_empty()
        && endpoint.password().is_none()
        && endpoint.query().is_none()
        && endpoint.fragment().is_none()
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "web_search"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Search the web via Brave Search API. Returns structured results with titles, URLs, \
         and descriptions. Allowed once per turn: put every topic you need in `queries` \
         (up to 5) in that one call. If results are insufficient, use web_fetch to read \
         specific URLs rather than searching again."
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        Some(1)
    }

    fn timeout(&self) -> Option<Duration> {
        Some(CALL_TIMEOUT)
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query string"
                },
                "queries": {
                    "type": "array",
                    "items": {"type": "string"},
                    "maxItems": MAX_QUERIES,
                    "description": "Several search queries run in one call, one per topic"
                },
                "maxResults": {
                    "type": "integer",
                    "description": "Maximum number of results per query (default 5, max 20)",
                    "minimum": 1,
                    "maximum": 20
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let queries = Self::queries(&args)?;

        let max_results = args
            .get("maxResults")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .min(20) as usize;

        let api_key = self
            .api_key
            .as_deref()
            .filter(|x| !x.is_empty())
            .ok_or_else(|| AppError::Refused {
                kind: RefusalKind::Invalid,
                code: NOT_CONFIGURED,
                message: "no Brave Search API key is configured; add it in Settings".to_owned(),
            })?;

        // SSRF guard: validate the search endpoint URL before issuing the request.
        // This prevents an operator misconfiguration from routing requests to internal IPs.
        let endpoint_url = validate_url(&self.endpoint, &self.allowed_external_hosts)
            .map_err(|e| AppError::Validation(format!("web_search endpoint blocked: {e}")))?;

        let batched = args.get("queries").is_some();
        let mut searches = Vec::with_capacity(queries.len());
        let mut first_failure = None;
        for query in &queries {
            let search = self
                .search(&endpoint_url, api_key, query, max_results)
                .await;
            if !batched {
                let output = search?;
                return serde_json::to_string_pretty(&output)
                    .map_err(|e| AppError::Agent(format!("json serialization failed: {e}")));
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

        serde_json::to_string_pretty(&json!({"searches": searches}))
            .map_err(|e| AppError::Agent(format!("json serialization failed: {e}")))
    }
}

#[cfg(test)]
#[path = "web_search_tests.rs"]
mod tests;
