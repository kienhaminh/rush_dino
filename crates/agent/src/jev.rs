use std::{collections::BTreeMap, time::Duration};

use reqwest::StatusCode;
use serde_json::{json, Value};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};

const DEFAULT_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub const MODEL: &str = "jev-latest";
const MAX_QUESTIONS: usize = 32;

pub fn feedback_questions() -> BTreeMap<String, Value> {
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

pub fn guidance_questions() -> BTreeMap<String, Value> {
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

pub fn faithfulness_questions() -> BTreeMap<String, Value> {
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelReplyScores {
    pub needs_bot_response: f64,
    pub allowed_by_agreements: f64,
    pub has_relevant_knowledge: f64,
    pub teammate_better_suited: Option<f64>,
}

pub fn channel_reply_questions(has_teammates: bool) -> BTreeMap<String, Value> {
    let mut questions = BTreeMap::from([
        (
            "needs_bot_response".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/channel-reply-needed.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/channel-reply-needed-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/channel-reply-needed-false.md")
                }
            }),
        ),
        (
            "allowed_by_agreements".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/channel-reply-agreements.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/channel-reply-agreements-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/channel-reply-agreements-false.md")
                }
            }),
        ),
        (
            "has_relevant_knowledge".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/channel-reply-knowledge.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/channel-reply-knowledge-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/channel-reply-knowledge-false.md")
                }
            }),
        ),
    ]);
    if has_teammates {
        questions.insert(
            "teammate_better_suited".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/channel-reply-teammate.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/channel-reply-teammate-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/channel-reply-teammate-false.md")
                }
            }),
        );
    }
    questions
}

/// How a group message fits the members that could act on it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupFit {
    /// The message splits into parts for different members.
    pub several: f64,
    /// Each member's own fit, in the order of the state's `members`.
    pub members: Vec<f64>,
}

fn group_member_question(index: usize) -> Value {
    json!({
        "type": "noul",
        "instructions": format!(include_str!("../../catalog/prompts/jobs/judge/group-member.md"), index = index),
        "criteria": {
            "true": include_str!("../../catalog/prompts/jobs/judge/group-member-true.md"),
            "false": include_str!("../../catalog/prompts/jobs/judge/group-member-false.md")
        }
    })
}

fn group_several_question() -> Value {
    json!({
        "type": "noul",
        "instructions": include_str!("../../catalog/prompts/jobs/judge/group-several.md"),
        "criteria": {
            "true": include_str!("../../catalog/prompts/jobs/judge/group-several-true.md"),
            "false": include_str!("../../catalog/prompts/jobs/judge/group-several-false.md")
        }
    })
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

    /// Judge whether a seated bot should reply to an ambient message in an external group chat.
    pub async fn judge_channel_reply(
        &self,
        state: Value,
        has_teammates: bool,
    ) -> Result<ChannelReplyScores> {
        let questions = channel_reply_questions(has_teammates);
        let body = self.evaluate_once(state, &questions).await?;
        let answers_val = body
            .get("answers")
            .filter(|v| v.is_object())
            .ok_or_else(|| AppError::Provider("TypeSafe response lacks answers".to_owned()))?;
        let scores = parse_noul_answers(answers_val, &questions)?;
        Ok(ChannelReplyScores {
            needs_bot_response: scores["needs_bot_response"],
            allowed_by_agreements: scores["allowed_by_agreements"],
            has_relevant_knowledge: scores["has_relevant_knowledge"],
            teammate_better_suited: scores.get("teammate_better_suited").copied(),
        })
    }

    /// Score every member of a group for a message, in one call for up to 31 members.
    pub async fn judge_group_message(&self, state: Value, members: usize) -> Result<GroupFit> {
        const BATCH: usize = MAX_QUESTIONS - 1;
        let mut fit = GroupFit {
            several: 0.0,
            members: Vec::with_capacity(members),
        };
        for first in (0..members).step_by(BATCH) {
            let batch = first..members.min(first + BATCH);
            let mut questions: BTreeMap<_, _> = batch
                .clone()
                .map(|index| (format!("member_{index}"), group_member_question(index)))
                .collect();
            if first == 0 {
                questions.insert("several".to_owned(), group_several_question());
            }
            let body = self.evaluate_once(state.clone(), &questions).await?;
            let scores = parse_noul_answers(&body["answers"], &questions)?;
            fit.several = scores.get("several").copied().unwrap_or(fit.several);
            fit.members
                .extend(batch.map(|index| scores[&format!("member_{index}")]));
        }
        Ok(fit)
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
        parse_noul_answers(&answers_val, questions)
    }
}

fn parse_noul_answers(
    answers_val: &Value,
    questions: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, f64>> {
    let answers = answers_val
        .as_object()
        .ok_or_else(|| AppError::Provider("TypeSafe response lacks answers".to_owned()))?;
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

fn typesafe_estimated_cost(body: &Value) -> Option<f64> {
    if body.get("model")?.as_str()? != "jev-1.13.0" {
        return None;
    }
    let input_tokens = body.pointer("/usage/input_tokens")?.as_u64()?;
    Some(input_tokens as f64 * 0.042 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{extract::State, routing::post, Json, Router};

    use super::*;

    #[test]
    fn channel_reply_questions_include_teammate_question_only_when_teammates_exist() {
        let solo = channel_reply_questions(false);
        assert_eq!(solo.len(), 3);
        assert!(solo.contains_key("needs_bot_response"));
        assert!(solo.contains_key("allowed_by_agreements"));
        assert!(solo.contains_key("has_relevant_knowledge"));

        let group = channel_reply_questions(true);
        assert_eq!(group.len(), 4);
        assert!(group.contains_key("teammate_better_suited"));
        for spec in group.values() {
            assert_eq!(spec["type"], "noul");
            assert!(!spec["instructions"].as_str().unwrap_or("").is_empty());
            assert!(!spec["criteria"]["true"].as_str().unwrap_or("").is_empty());
            assert!(!spec["criteria"]["false"].as_str().unwrap_or("").is_empty());
        }
    }

    #[tokio::test]
    async fn judge_channel_reply_parses_scores_and_rejects_malformed_answers() {
        let mode = Arc::new(Mutex::new("ok"));
        let app = Router::new()
            .route(
                "/jev",
                post({
                    let mode = Arc::clone(&mode);
                    move |State(_): State<()>, Json(_): Json<Value>| {
                        let mode = Arc::clone(&mode);
                        async move {
                            match *mode.lock().unwrap() {
                                "ok" => Json(json!({
                                    "model": "jev-latest",
                                    "answers": {
                                        "needs_bot_response": { "type": "noul", "noul": 0.92 },
                                        "allowed_by_agreements": { "type": "noul", "noul": 0.85 },
                                        "has_relevant_knowledge": { "type": "noul", "noul": 0.78 },
                                        "teammate_better_suited": { "type": "noul", "noul": 0.18 }
                                    }
                                })),
                                _ => Json(json!({
                                    "model": "jev-latest",
                                    "answers": {
                                        "needs_bot_response": { "type": "noul", "noul": 1.5 }
                                    }
                                })),
                            }
                        }
                    }
                }),
            )
            .with_state(());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = JevClient::with_endpoint("test-key", format!("http://{addr}/jev")).unwrap();

        let scores = client
            .judge_channel_reply(json!({"current_message": {"text": "hi"}}), true)
            .await
            .unwrap();
        assert_eq!(
            scores,
            ChannelReplyScores {
                needs_bot_response: 0.92,
                allowed_by_agreements: 0.85,
                has_relevant_knowledge: 0.78,
                teammate_better_suited: Some(0.18),
            }
        );

        *mode.lock().unwrap() = "malformed";
        assert!(client
            .judge_channel_reply(json!({"current_message": {"text": "hi"}}), false)
            .await
            .is_err());

        server.abort();
    }

    #[tokio::test]
    async fn a_group_message_is_scored_for_every_member_in_order() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new().route(
            "/jev",
            post({
                let calls = Arc::clone(&calls);
                move |Json(request): Json<Value>| {
                    let questions = request["questions"].as_object().unwrap().clone();
                    calls.lock().unwrap().push(questions.len());
                    async move {
                        let answers: serde_json::Map<_, _> = questions
                            .keys()
                            .map(|name| {
                                let score = name
                                    .strip_prefix("member_")
                                    .map_or(0.9, |index| index.parse::<f64>().unwrap() / 100.0);
                                (name.clone(), json!({"type": "noul", "noul": score}))
                            })
                            .collect();
                        Json(json!({"model": MODEL, "answers": answers}))
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = JevClient::with_endpoint("test-key", format!("http://{addr}/jev")).unwrap();

        let fit = client
            .judge_group_message(json!({"message": "hi"}), 40)
            .await
            .unwrap();
        assert_eq!(fit.several, 0.9);
        assert_eq!(
            fit.members,
            (0..40).map(|i| f64::from(i) / 100.0).collect::<Vec<_>>()
        );
        assert_eq!(*calls.lock().unwrap(), [32, 9]);
        server.abort();
    }
}
