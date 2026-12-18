//! Plain-words wake conditions on event triggers ("only when a customer is complaining"). A
//! tool-free model call sees the condition and one event, nothing else, and says whether that
//! event should wake the bot. An event that does not meet the condition costs one short call and
//! never starts a bot turn. When the check cannot run, the event goes through with a note, so a
//! broken check never silently drops events.
use std::sync::Arc;
use std::time::Duration;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatRequest, CliSandbox, ThinkingLevel};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    agent_manager::AgentManager,
    background_model::BackgroundModels,
    event_triggers::EventTrigger,
    tracing::{traced, Purpose, SpanOpener},
    usage_metrics_store::UsageMetricsStore,
};

const PROMPT: &str = include_str!("../../../catalog/prompts/jobs/trigger-condition.md");
/// The longest condition an operator can save.
pub const MAX_CONDITION_CHARS: usize = 500;
/// How long one check may take before the event goes through unchecked (the store applies it
/// to every judge).
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// The longest reason kept from the model's answer.
const MAX_REASON_CHARS: usize = 200;

/// Whether one event meets a trigger's condition, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConditionVerdict {
    pub wake: bool,
    pub reason: String,
}

/// Checks one event against a condition. The engine's judge asks the target bot's model; tests
/// supply their own.
#[async_trait::async_trait]
pub trait ConditionJudge: Send + Sync {
    async fn judge(
        &self,
        trigger: &EventTrigger,
        condition: &str,
        event_type: &str,
        payload: &str,
    ) -> Result<ConditionVerdict>;
}

pub type SharedConditionJudge = Arc<dyn ConditionJudge>;

/// The trimmed condition, `None` for an empty one, or an error past the length limit.
pub fn normalize_condition(raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_CONDITION_CHARS {
        return Err(AppError::Validation(format!(
            "condition must be at most {MAX_CONDITION_CHARS} characters"
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

/// The single user message the model reads: the condition and the event, as data.
pub(crate) fn check_input(condition: &str, event_type: &str, payload: &str) -> String {
    serde_json::json!({
        "condition": condition,
        "event": { "type": event_type.trim(), "payload": payload },
    })
    .to_string()
}

/// Reads `{"wake": bool, "reason": "..."}` from the answer (the first `{` to the last `}`), or
/// `None` when the answer is not that.
pub fn parse_verdict(answer: &str) -> Option<ConditionVerdict> {
    let start = answer.find('{')?;
    let end = answer.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(answer.get(start..=end)?).ok()?;
    let wake = value.get("wake")?.as_bool()?;
    let reason: String = value
        .get("reason")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REASON_CHARS)
        .collect();
    Some(ConditionVerdict { wake, reason })
}

/// Asks the trigger's target bot's current model, with tools and thinking off.
pub(crate) struct ModelConditionJudge {
    pub(crate) background: BackgroundModels,
    pub(crate) agent_manager: Arc<AgentManager>,
    pub(crate) usage_metrics: Arc<UsageMetricsStore>,
    pub(crate) spans: SpanOpener,
}

#[async_trait::async_trait]
impl ConditionJudge for ModelConditionJudge {
    async fn judge(
        &self,
        trigger: &EventTrigger,
        condition: &str,
        event_type: &str,
        payload: &str,
    ) -> Result<ConditionVerdict> {
        let bot = if self.agent_manager.is_main(&trigger.target_bot_id) {
            self.agent_manager.get_main()
        } else {
            self.agent_manager
                .get_by_id(&trigger.target_bot_id)
                .ok_or_else(|| AppError::NotFound(format!("bot {}", trigger.target_bot_id)))?
        };
        let choice = self.background.available_for_bot(&bot).await?;
        if !choice.provider.supports_isolated_no_tools() {
            return Err(AppError::Provider(
                "the bot's model cannot run a check without tools".into(),
            ));
        }
        let request = ChatRequest {
            model: Some(choice.model.clone()),
            messages: vec![
                Message::new(Uuid::new_v4().to_string(), Role::System, PROMPT),
                Message::new(
                    Uuid::new_v4().to_string(),
                    Role::User,
                    check_input(condition, event_type, payload),
                ),
            ],
            temperature: Some(0.0),
            max_tokens: Some(200),
            thinking_level: Some(ThinkingLevel::Off),
            cli_sandbox: CliSandbox::ChannelRestricted,
            ..Default::default()
        };
        let response = traced::chat(
            &choice.provider,
            request,
            Purpose::TriggerCheck,
            Some(&self.spans),
        )
        .await?;
        crate::engine::persist_usage_metric_from_execution(
            &self.usage_metrics,
            &crate::event_triggers::trigger_conversation_id(&trigger.id),
            &response,
            &choice.trace_identity(),
        )
        .await;
        if !response.tool_calls.is_empty() {
            return Err(AppError::Provider(
                "the condition check tried to use tools".into(),
            ));
        }
        parse_verdict(&response.content).ok_or_else(|| {
            AppError::Provider("the condition check gave no wake/reason answer".into())
        })
    }
}

#[cfg(test)]
#[path = "trigger_condition_tests.rs"]
mod tests;
