//! OpenAI Decisions evaluation client used by Dreaming and wired through AgentEngine.
use std::{collections::BTreeMap, time::Duration};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};
use serde_json::{json, Value};

const DECISIONS_ENDPOINT: &str = "https://api.openai.com/v1/decisions";

/// OpenAI Decisions uses an API key, independently of any chat login.
#[derive(Clone)]
pub struct DecisionsClient {
    http: reqwest::Client,
    api_key: String,
    endpoint: reqwest::Url,
    usage_store: Option<std::sync::Arc<ServiceUsageStore>>,
}

impl DecisionsClient {
    pub fn new(api_key: impl Into<String>) -> Result<Self> {
        Self::with_endpoint(api_key, DECISIONS_ENDPOINT)
    }

    /// Override the endpoint for an explicitly configured compatible service or a local mock.
    pub fn with_endpoint(api_key: impl Into<String>, endpoint: impl AsRef<str>) -> Result<Self> {
        let api_key = api_key.into();
        if api_key.trim().is_empty()
            || reqwest::header::HeaderValue::from_str(&format!("Bearer {api_key}")).is_err()
        {
            return Err(AppError::Validation("invalid OpenAI API key".into()));
        }
        let endpoint = reqwest::Url::parse(endpoint.as_ref())
            .map_err(|_| AppError::Validation("invalid Decisions endpoint".into()))?;
        if !matches!(endpoint.scheme(), "http" | "https")
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
        {
            return Err(AppError::Validation("invalid Decisions endpoint".into()));
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| AppError::Provider("Decisions client setup failed".into()))?;
        Ok(Self {
            http,
            api_key,
            endpoint,
            usage_store: None,
        })
    }

    pub fn with_usage_store(mut self, usage_store: std::sync::Arc<ServiceUsageStore>) -> Self {
        self.usage_store = Some(usage_store);
        self
    }

    pub async fn evaluate(
        &self,
        state: &Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<BTreeMap<String, f64>> {
        let predicates: Vec<_> = questions
            .iter()
            .map(|(name, question)| {
                let instructions = format!(
                    include_str!("../../../catalog/prompts/jobs/judge/predicate.md"),
                    question["instructions"].as_str().unwrap_or_default(),
                    question["criteria"]["true"].as_str().unwrap_or_default(),
                    question["criteria"]["false"].as_str().unwrap_or_default()
                );
                json!({"name": name, "type": "predicate", "instructions": instructions})
            })
            .collect();
        let body = json!({
            "model": "gpt-6-luna",
            "input": [{"role": "user", "content": [{"type": "input_json", "data": state}]}],
            "questions": predicates,
        });
        if let Some(usage) = &self.usage_store {
            usage.record("openai", "decisions.create", None).await;
        }
        let response = self
            .http
            .post(self.endpoint.clone())
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|_| AppError::Provider("Decisions request failed".into()))?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "Decisions returned HTTP {}",
                response.status().as_u16()
            )));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| AppError::Provider("Decisions returned invalid JSON".into()))?;
        let answers = body
            .get("answers")
            .and_then(Value::as_array)
            .ok_or_else(unscored)?;
        let mut scores = BTreeMap::new();
        for answer in answers {
            let Some(name) = answer.get("name").and_then(Value::as_str) else {
                continue;
            };
            if !questions.contains_key(name) {
                continue;
            }
            if answer.get("type").and_then(Value::as_str) != Some("predicate") {
                return Err(unscored());
            }
            let score = probability(&answer["probability"]).ok_or_else(unscored)?;
            if scores.insert(name.to_owned(), score).is_some() {
                return Err(unscored());
            }
        }
        if scores.len() != questions.len() {
            return Err(unscored());
        }
        Ok(scores)
    }
}

fn unscored() -> AppError {
    AppError::Provider("Judge returned incomplete or invalid scores".into())
}

fn probability(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}
