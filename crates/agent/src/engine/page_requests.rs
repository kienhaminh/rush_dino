//! What a running page of My Space asks of Main's model: an answer to a question, and whether an
//! action it wants to take with a connected account is what the operator meant by their click.
//! Both are single model calls without tools or memory, so a page's words can start nothing.
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatRequest, CliSandbox};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{background_model::BackgroundChoice, AgentEngine};
use crate::{
    boundary_review::{self, Review},
    tracing::{traced, Purpose},
};

const ANSWER: &str = include_str!("../../../catalog/prompts/jobs/page-answer.md");
const REVIEWER: &str = include_str!("../../../catalog/prompts/jobs/authorization/page.md");
/// The usage of a page's questions is counted under this name.
const USAGE: &str = "page";
/// The longest text of one argument the reviewer reads; it is told how much was left out.
const SHOWN: usize = 2000;
/// The largest review input; a larger one is not reviewed.
const MAX_REVIEW: usize = 24 * 1024;

impl AgentEngine {
    async fn page_model(&self) -> Result<BackgroundChoice> {
        self.safety.check_spend_budget().await?;
        let main = self.agent_manager.get_main();
        let choice = self.background.available_for_bot(&main).await?;
        if !choice.provider.supports_isolated_no_tools() {
            return Err(AppError::Provider(
                "Main's current model cannot be asked without tools; choose another one for it"
                    .into(),
            ));
        }
        Ok(choice)
    }

    /// Main's answer to a question a page asks.
    pub async fn answer_page(&self, question: &str) -> Result<String> {
        let choice = self.page_model().await?;
        let request = ChatRequest {
            model: Some(choice.model.clone()),
            messages: vec![
                Message::new(Uuid::new_v4().to_string(), Role::System, ANSWER),
                Message::new(Uuid::new_v4().to_string(), Role::User, question),
            ],
            cli_sandbox: CliSandbox::ChannelRestricted,
            ..Default::default()
        };
        let spans = self.background_spans();
        let response = traced::chat(&choice.provider, request, Purpose::Page, Some(&spans)).await?;
        super::persist_usage_metric_from_execution(
            &self.usage_metrics,
            USAGE,
            &response,
            &choice.trace_identity(),
        )
        .await;
        Ok(response.content.trim().to_owned())
    }

    /// Whether the exact call in `action` is what the operator meant by `act`: the control of
    /// the page they used and the text around it. Only [`Review::Allow`] lets it run, because
    /// nobody asked for it in words and a page may come from outside.
    pub async fn review_page_action(&self, act: &Value, action: &Value) -> Result<Review> {
        let input =
            json!({ "human_request": shortened(act), "action": shortened(action) }).to_string();
        if input.len() > MAX_REVIEW || boundary_review::holds_secret(&input) {
            return Ok(Review::Uncertain);
        }
        let choice = self.page_model().await?;
        let model = Some(choice.model.clone());
        Ok(boundary_review::judge(&choice.provider, model, REVIEWER, input, 120).await)
    }
}

/// `value` with its long texts cut, each saying how much is missing.
fn shortened(value: &Value) -> Value {
    match value {
        Value::String(text) if text.chars().count() > SHOWN => {
            let start: String = text.chars().take(SHOWN).collect();
            let left = text.chars().count() - SHOWN;
            Value::String(format!("{start}… ({left} more characters)"))
        }
        Value::Array(items) => items.iter().map(shortened).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name.clone(), shortened(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        let long = "ệ".repeat(SHOWN + 5);
        let cut = shortened(&json!({ "body": [long], "to": "a@b.example", "n": 3 }));
        assert_eq!(cut["to"], "a@b.example");
        assert_eq!(cut["n"], 3);
        let body = cut["body"][0].as_str().unwrap();
        assert!(body.ends_with("… (5 more characters)"), "{body}");
        assert_eq!(body.matches('ệ').count(), SHOWN);
    }
}
