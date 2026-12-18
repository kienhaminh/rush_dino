//! Evaluation backends for Dreaming. An unavailable or malformed answer is never a score.
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::Duration,
};

use rushdino_common::{
    models::{Message, Role},
    AppError, ProviderErrorKind, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ChatResponse, ThinkingLevel},
    Provider,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

pub use rushdino_agent::engine::decisions::DecisionsClient;
use rushdino_agent::jev::JevClient;

const MODEL_JUDGE_TIMEOUT: Duration = Duration::from_secs(60);
const MODEL_OUTAGE_LIMIT: u8 = 2;

fn unscored() -> AppError {
    AppError::Provider("Judge returned incomplete or invalid scores".into())
}
fn probability(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn unavailable_status(message: &str, prefix: &str) -> bool {
    message
        .strip_prefix(prefix)
        .and_then(|s| s.parse::<u16>().ok())
        .is_some_and(|status| matches!(status, 401 | 403 | 404 | 408 | 429) || status >= 500)
}

/// Uses Jev, then Decisions, then the active provider. Each call returns an error if no backend scores it.
pub struct DreamJudge<'a> {
    jev: Option<&'a JevClient>,
    decisions: Option<&'a DecisionsClient>,
    provider: &'a Provider,
    model: &'a str,
    budget: Option<(&'a SqlitePool, &'a str, u64)>,
    jev_unavailable: AtomicBool,
    decisions_unavailable: AtomicBool,
    consecutive_model_failures: AtomicU8,
}

impl<'a> DreamJudge<'a> {
    pub fn new(
        jev: Option<&'a JevClient>,
        decisions: Option<&'a DecisionsClient>,
        provider: &'a Provider,
        model: &'a str,
    ) -> Self {
        Self {
            jev,
            decisions,
            provider,
            model,
            budget: None,
            jev_unavailable: AtomicBool::new(false),
            decisions_unavailable: AtomicBool::new(false),
            consecutive_model_failures: AtomicU8::new(0),
        }
    }

    /// Account fallback model calls against the current dream's shared token budget.
    pub fn with_budget(mut self, pool: &'a SqlitePool, dream_id: &'a str, tokens: u64) -> Self {
        self.budget = Some((pool, dream_id, tokens));
        self
    }

    pub async fn feedback_chance(&self, reply: &str, follow_up: &str) -> Result<f64> {
        let questions = rushdino_agent::jev::feedback_questions();
        Ok(self
            .evaluate(json!({"reply":reply,"follow_up":follow_up}), &questions)
            .await?["feedback"])
    }

    pub async fn guidance_use_chances(
        &self,
        item: &str,
        request: &str,
        reply: &str,
    ) -> Result<(f64, f64)> {
        let questions = rushdino_agent::jev::guidance_questions();
        let scores = self
            .evaluate(
                json!({"item":item,"request":request,"reply":reply}),
                &questions,
            )
            .await?;
        Ok((scores["opportunity"], scores["complied"]))
    }

    pub async fn faithful_chance(&self, text: &str, sources: &[String]) -> Result<f64> {
        let questions = rushdino_agent::jev::faithfulness_questions();
        Ok(self
            .evaluate(json!({"text":text,"sources":sources}), &questions)
            .await?["faithful"])
    }

    pub(super) async fn team_lesson_chance(&self, rule: &str, sources: &[String]) -> Result<f64> {
        let questions = BTreeMap::from([(
            "team_lesson".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/team-lesson.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/team-lesson-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/team-lesson-false.md")
                }
            }),
        )]);
        Ok(self
            .evaluate(json!({"rule": rule, "sources": sources}), &questions)
            .await?["team_lesson"])
    }

    /// A single bot may nominate portable wording for Main's separate team review.
    pub(super) async fn team_nomination_chance(
        &self,
        rule: &str,
        sources: &[String],
    ) -> Result<f64> {
        let questions = BTreeMap::from([(
            "team_nomination".to_owned(),
            json!({
                "type": "noul",
                "instructions": include_str!("../../catalog/prompts/jobs/judge/team-nomination.md"),
                "criteria": {
                    "true": include_str!("../../catalog/prompts/jobs/judge/team-nomination-true.md"),
                    "false": include_str!("../../catalog/prompts/jobs/judge/team-nomination-false.md")
                }
            }),
        )]);
        Ok(self
            .evaluate(json!({"rule": rule, "sources": sources}), &questions)
            .await?["team_nomination"])
    }

    async fn evaluate(
        &self,
        state: Value,
        questions: &BTreeMap<String, Value>,
    ) -> Result<BTreeMap<String, f64>> {
        if !self.jev_unavailable.load(Ordering::Relaxed) {
            if let Some(jev) = self.jev {
                match jev.evaluate_once(state.clone(), questions).await {
                    Ok(body) => {
                        if let Ok(scores) = parse_jev(&body, questions) {
                            return Ok(scores);
                        }
                    }
                    Err(AppError::Provider(message))
                        if message.starts_with("TypeSafe request failed:")
                            || unavailable_status(&message, "TypeSafe returned HTTP ") =>
                    {
                        self.jev_unavailable.store(true, Ordering::Relaxed);
                    }
                    Err(_) => {}
                }
            }
        }
        if !self.decisions_unavailable.load(Ordering::Relaxed) {
            if let Some(decisions) = self.decisions {
                match decisions.evaluate(&state, questions).await {
                    Ok(scores) => return Ok(scores),
                    Err(AppError::Provider(message))
                        if message == "Decisions request failed"
                            || unavailable_status(&message, "Decisions returned HTTP ") =>
                    {
                        self.decisions_unavailable.store(true, Ordering::Relaxed);
                    }
                    Err(_) => {}
                }
            }
        }
        if let Some((pool, id, limit)) = self.budget {
            if super::runs::spent(pool, id).await? >= limit {
                return Err(AppError::Provider("Dream token budget exhausted".into()));
            }
        }
        let evidence = json!({"evidence": state, "questions": questions}).to_string();
        let instructions = include_str!("../../catalog/prompts/jobs/judge/system.md");
        let request = ChatRequest {
            messages: vec![
                Message::new(Uuid::new_v4().to_string(), Role::System, instructions),
                Message::new(Uuid::new_v4().to_string(), Role::User, evidence.clone()),
            ],
            tools: None,
            temperature: Some(0.0),
            max_tokens: Some(250),
            model: Some(self.model.to_owned()),
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
            mcp_bridge: None,
            cli_sandbox: Default::default(),
            tools_off: false,
        };
        let response = self.ask_model(request).await?;
        if let Some((pool, id, _)) = self.budget {
            let tokens = super::gather::tokens_of(&response, &[instructions.to_owned(), evidence]);
            let mut tx = pool.begin().await?;
            super::runs::count(&mut tx, id, 0, i64::try_from(tokens).unwrap_or(i64::MAX)).await?;
            tx.commit().await?;
        }
        if !response.tool_calls.is_empty()
            || matches!(
                response.finish_reason.as_str(),
                "length" | "max_tokens" | "incomplete" | "content_filter" | "refusal"
            )
        {
            return Err(unscored());
        }
        let body: Value = serde_json::from_str(&response.content).map_err(|_| unscored())?;
        if !body.is_object() || body.get("refusal").is_some() {
            return Err(unscored());
        }
        let mut scores = BTreeMap::new();
        for name in questions.keys() {
            scores.insert(name.clone(), probability(&body[name]).ok_or_else(unscored)?);
        }
        Ok(scores)
    }

    /// Give a later item a chance after a transient failure. Repeated outages wait for a new dream.
    async fn ask_model(&self, request: ChatRequest) -> Result<ChatResponse> {
        if self.consecutive_model_failures.load(Ordering::Relaxed) >= MODEL_OUTAGE_LIMIT {
            return Err(AppError::Provider(
                "Dream model unavailable for this run".into(),
            ));
        }
        let call = crate::telemetry::chat(self.provider, request, "judge", None);
        match tokio::time::timeout(MODEL_JUDGE_TIMEOUT, call).await {
            Ok(Err(AppError::ProviderFailed(failure)))
                if failure.kind.is_retryable()
                    || matches!(failure.http_status, Some(401 | 403 | 404))
                    || matches!(
                        failure.kind,
                        ProviderErrorKind::AccountVerificationRequired
                            | ProviderErrorKind::FreeTierRestricted
                    ) =>
            {
                self.consecutive_model_failures
                    .fetch_add(1, Ordering::Relaxed);
                Err(AppError::ProviderFailed(failure))
            }
            Ok(result) => {
                self.consecutive_model_failures.store(0, Ordering::Relaxed);
                result
            }
            Err(_) => {
                self.consecutive_model_failures
                    .fetch_add(1, Ordering::Relaxed);
                Err(AppError::Provider("Dream judgment timed out".into()))
            }
        }
    }
}

fn parse_jev(body: &Value, questions: &BTreeMap<String, Value>) -> Result<BTreeMap<String, f64>> {
    let mut scores = BTreeMap::new();
    for name in questions.keys() {
        let answer = &body["answers"][name];
        if answer["type"] != "noul" {
            return Err(unscored());
        }
        scores.insert(
            name.clone(),
            probability(&answer["noul"]).ok_or_else(unscored)?,
        );
    }
    Ok(scores)
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
