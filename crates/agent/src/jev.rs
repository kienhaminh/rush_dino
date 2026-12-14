use std::{collections::BTreeMap, time::Duration};

use reqwest::StatusCode;
use serde_json::{json, Value};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};

const DEFAULT_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub const MODEL: &str = "jev-latest";
const MAX_QUESTIONS: usize = 32;

pub(crate) fn feedback_questions() -> BTreeMap<String, Value> {
    BTreeMap::from([(
        "feedback".to_owned(),
        json!({
            "type": "noul",
            "instructions": include_str!("../../catalog/prompts/jobs/judge/feedback.md"),
            "criteria": {
                "true": include_str!("../../catalog/prompts/jobs/judge/feedback-true.md"),
                "false": include_str!("../../catalog/prompts/jobs/judge/feedback-false.md")
            }
        }),
    )])
}

pub(crate) fn guidance_questions() -> BTreeMap<String, Value> {
    BTreeMap::from([
        (
            "opportunity".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/opportunity.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/opportunity-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/opportunity-false.md")
                }
            }),
        ),
        (
            "complied".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/complied.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/complied-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/complied-false.md")
                }
            }),
        ),
    ])
}

pub(crate) fn faithfulness_questions() -> BTreeMap<String, Value> {
    BTreeMap::from([(
        "faithful".to_owned(),
        json!({
            "type": "noul",
            "instructions": include_str!("../../catalog/prompts/jobs/judge/faithful.md"),
            "criteria": {
                "true": include_str!("../../catalog/prompts/jobs/judge/faithful-true.md"),
                "false": include_str!("../../catalog/prompts/jobs/judge/faithful-false.md")
            }
        }),
    )])
}

#[derive(Clone)]
pub struct JevClient {
    http: reqwest::Client,
    api_key: String,
    endpoint: String,
    usage_store: Option<std::sync::Arc<ServiceUsageStore>>,
}

impl JevClient {
    pub fn new(api_key: impl Into<String>) -> Result<Self> {
        let endpoint = std::env::var("TYPESAFE_ENDPOINT")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned());
        Self::with_endpoint(api_key, endpoint)
    }

    pub fn with_endpoint(api_key: impl Into<String>, endpoint: impl Into<String>) -> Result<Self> {
        let api_key = api_key.into();
        if api_key.trim().is_empty() {
            return Err(AppError::Validation("TypeSafe API key is empty".to_owned()));
        }
        let endpoint = endpoint.into();
        reqwest::Url::parse(&endpoint)
            .map_err(|err| AppError::Validation(format!("invalid TypeSafe endpoint: {err}")))?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|err| AppError::Provider(format!("TypeSafe client setup failed: {err}")))?;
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

    pub async fn rank(&self, query: &str, candidates: &[String]) -> Result<Vec<f64>> {
        self.rank_candidates(query, candidates).await
    }

    pub async fn judge_tool_call(&self, state: Value) -> Result<BTreeMap<String, f64>> {
        let questions = BTreeMap::from([
            (
                "relevance".to_owned(),
                json!({
                    "type": "noul",
                    "instructions": include_str!("../../catalog/prompts/jobs/judge/relevance.md"),
                    "criteria": {
                        "true": include_str!("../../catalog/prompts/jobs/judge/relevance-true.md"),
                        "false": include_str!("../../catalog/prompts/jobs/judge/relevance-false.md")
                    }
                }),
            ),
            (
                "arguments".to_owned(),
                json!({
                    "type": "noul",
                    "instructions": include_str!("../../catalog/prompts/jobs/judge/arguments.md"),
                    "criteria": {
                        "true": include_str!("../../catalog/prompts/jobs/judge/arguments-true.md"),
                        "false": include_str!("../../catalog/prompts/jobs/judge/arguments-false.md")
                    }
                }),
            ),
            (
                "usefulness".to_owned(),
                json!({
                    "type": "noul",
                    "instructions": include_str!("../../catalog/prompts/jobs/judge/usefulness.md"),
                    "criteria": {
                        "true": include_str!("../../catalog/prompts/jobs/judge/usefulness-true.md"),
                        "false": include_str!("../../catalog/prompts/jobs/judge/usefulness-false.md")
                    }
                }),
            ),
        ]);
        self.evaluate(state, &questions).await
    }

    async fn rank_candidates(&self, query: &str, candidates: &[String]) -> Result<Vec<f64>> {
        let mut scores = Vec::with_capacity(candidates.len());
        for batch in candidates.chunks(MAX_QUESTIONS) {
            let questions: BTreeMap<_, _> = batch
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    (
                        format!("candidate_{index}"),
                        json!({
                            "type": "noul",
                            "instructions": format!(include_str!("../../catalog/prompts/jobs/judge/candidate.md"), index = index),
                            "criteria": {
                                "true": include_str!("../../catalog/prompts/jobs/judge/candidate-true.md"),
                                "false": include_str!("../../catalog/prompts/jobs/judge/candidate-false.md")
                            }
                        }),
                    )
                })
                .collect();
            let answers = self
                .evaluate(json!({"query": query, "candidates": batch}), &questions)
                .await?;
            for index in 0..batch.len() {
                scores.push(answers[&format!("candidate_{index}")]);
            }
        }
        Ok(scores)
    }

    async fn evaluate_raw(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<Value> {
        let body = self.evaluate_response(state, questions).await?;
        body["answers"]
            .as_object()
            .cloned()
            .map(Value::Object)
            .ok_or_else(|| AppError::Provider("TypeSafe response lacks answers".to_owned()))
    }

    /// Evaluate typed questions while retaining serving-model and usage metadata.
    pub async fn evaluate_response(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<Value> {
        self.evaluate_attempts(state, questions, 3).await
    }

    /// One attempt for deadline-bound decisions; the caller owns cancellation.
    pub async fn evaluate_once(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<Value> {
        self.evaluate_attempts(state, questions, 1).await
    }

    async fn evaluate_attempts(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
        attempts: usize,
    ) -> Result<Value> {
        let request = json!({"state": state, "model": MODEL, "questions": questions});
        for attempt in 0..attempts {
            let response = self
                .http
                .post(&self.endpoint)
                .bearer_auth(&self.api_key)
                .json(&request)
                .send()
                .await;
            let response = match response {
                Ok(response) => response,
                Err(err) => {
                    if let Some(usage_store) = &self.usage_store {
                        usage_store.record("typesafe", "jev.evaluate", None).await;
                    }
                    return Err(AppError::Provider(format!(
                        "TypeSafe request failed: {err}"
                    )));
                }
            };
            let status = response.status();
            if (status == StatusCode::TOO_MANY_REQUESTS || status.as_u16() == 529)
                && attempt + 1 < attempts
            {
                tokio::time::sleep(Duration::from_millis(200 * (1 << attempt))).await;
                continue;
            }
            if !status.is_success() {
                return Err(AppError::Provider(format!(
                    "TypeSafe returned HTTP {}",
                    status.as_u16()
                )));
            }
            let usage_id = if let Some(usage_store) = &self.usage_store {
                Some(usage_store.record_pending("typesafe", "jev.evaluate").await)
            } else {
                None
            };
            let body: Value = response.json().await.map_err(|err| {
                AppError::Provider(format!("TypeSafe returned invalid JSON: {err}"))
            })?;
            if let (Some(usage_store), Some(usage_id)) = (&self.usage_store, usage_id) {
                usage_store
                    .set_estimated_cost(usage_id, typesafe_estimated_cost(&body))
                    .await;
            }
            return Ok(body);
        }
        Err(AppError::Provider(
            "TypeSafe retry limit reached".to_owned(),
        ))
    }

    async fn evaluate(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<BTreeMap<String, f64>> {
        let answers_val = self.evaluate_raw(state, questions).await?;
        let answers = answers_val.as_object().unwrap();
        let mut result = BTreeMap::new();
        for key in questions.keys() {
            let answer = answers.get(key).ok_or_else(|| {
                AppError::Provider(format!("TypeSafe response lacks answer for {key}"))
            })?;
            let probability = answer["noul"].as_f64().filter(|v| (0.0..=1.0).contains(v));
            if answer["type"] != "noul" || probability.is_none() {
                return Err(AppError::Provider(format!(
                    "TypeSafe response lacks valid Noul for {key}"
                )));
            }
            result.insert(key.clone(), probability.expect("validated probability"));
        }
        Ok(result)
    }
}

fn typesafe_estimated_cost(body: &Value) -> Option<f64> {
    if body.get("model")?.as_str()? != "jev-1.13.0" {
        return None;
    }
    let input_tokens = body.pointer("/usage/input_tokens")?.as_u64()?;
    Some(input_tokens as f64 * 0.042 / 1_000_000.0)
}
