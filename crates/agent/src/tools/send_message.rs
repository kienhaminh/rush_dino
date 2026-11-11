use std::sync::Arc;

use crate::{
    caller::Turn,
    system_broker::{SharedSystemBroker, UserMessageRequest},
    tool_registry::Tool,
    tools::{bash::current_tool_execution_context, present_message::PresentMessageResult},
};
use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{AppError, Result, RichContent};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

pub struct SendMessageTool {
    broker: SharedSystemBroker,
}
impl SendMessageTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

pub struct SendUserTool {
    broker: SharedSystemBroker,
    pool: Option<Arc<SqlitePool>>,
}
impl SendUserTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker, pool: None }
    }

    pub fn with_pool(broker: SharedSystemBroker, pool: Arc<SqlitePool>) -> Self {
        Self {
            broker,
            pool: Some(pool),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    text: String,
}
#[async_trait]
impl Tool for SendMessageTool {
    fn name(&self) -> &str {
        "send_message"
    }
    fn description(&self) -> &str {
        "Send a meaningful progress update, blocker, or milestone to the current private Telegram conversation. Use sparingly, not for preambles or a repetitive final answer."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object", "additionalProperties":false, "required":["text"], "properties":{"text":{"type":"string", "minLength":1, "maxLength":2000}}})
    }
    fn max_calls_per_turn(&self) -> Option<usize> {
        Some(3)
    }
    async fn execute(&self, args: Value) -> Result<String> {
        let args: Args =
            serde_json::from_value(args).map_err(|e| AppError::Validation(e.to_string()))?;
        let text = args.text.trim();
        if text.is_empty() || text.chars().count() > 2000 {
            return Err(AppError::Validation(
                "text must contain 1 to 2000 characters".into(),
            ));
        }
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Agent("send_message requires an active Main run".into()))?;
        if context.turn != Turn::Main || context.actor_id != "main" || context.delegation_depth != 0
        {
            return Err(AppError::Agent(
                "send_message is available only to Main".into(),
            ));
        }
        let conversation_id = context
            .conversation_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_message requires a conversation".into()))?;
        let run_id = context
            .run_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_message requires an active run".into()))?;
        let id = self
            .broker
            .send_user_message(UserMessageRequest {
                conversation_id,
                run_id,
                text: text.to_owned(),
            })
            .await?;
        Ok(json!({"message_id":id}).to_string())
    }
}

#[async_trait]
impl Tool for SendUserTool {
    fn name(&self) -> &str {
        "send_user"
    }
    fn description(&self) -> &str {
        "Send a message directly to the user in the active Main conversation (such as an immediate brief acknowledgement when starting multi-step work, a meaningful progress update or blocker, or the final answer)."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object", "additionalProperties":false, "required":["text"], "properties":{"text":{"type":"string", "minLength":1, "maxLength":20000}}})
    }
    async fn execute(&self, args: Value) -> Result<String> {
        let args: Args =
            serde_json::from_value(args).map_err(|e| AppError::Validation(e.to_string()))?;
        let text = args.text.trim();
        if text.is_empty() || text.chars().count() > 20000 {
            return Err(AppError::Validation(
                "text must contain 1 to 20000 characters".into(),
            ));
        }
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Agent("send_user requires an active Main run".into()))?;
        if context.turn != Turn::Main || context.actor_id != "main" || context.delegation_depth != 0
        {
            return Err(AppError::Agent(
                "send_user is available only to Main".into(),
            ));
        }
        let conversation_id = context
            .conversation_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_user requires a conversation".into()))?;
        let run_id = context
            .run_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_user requires an active run".into()))?;
        let id = if let Some(pool) = &self.pool {
            let source: Option<String> =
                sqlx::query_scalar("SELECT source FROM conversations WHERE id=?")
                    .bind(&conversation_id)
                    .fetch_optional(pool.as_ref())
                    .await?;
            if source.as_deref() == Some("telegram") {
                self.broker
                    .send_user_message(UserMessageRequest {
                        conversation_id,
                        run_id,
                        text: text.to_owned(),
                    })
                    .await?
            } else {
                let id = format!("send_user:{run_id}:{}", Uuid::new_v4());
                sqlx::query(
                    "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
                     VALUES(?,?,?,'progress',?,?)",
                )
                .bind(&id)
                .bind(&conversation_id)
                .bind(&run_id)
                .bind(text)
                .bind(Utc::now().to_rfc3339())
                .execute(pool.as_ref())
                .await?;
                id
            }
        } else {
            self.broker
                .send_user_message(UserMessageRequest {
                    conversation_id,
                    run_id,
                    text: text.to_owned(),
                })
                .await?
        };
        let output = json!({"message_id": id, "status": "sent"}).to_string();
        PresentMessageResult::with_output(output, RichContent::from_markdown(text.to_owned()))
            .encode()
    }
}
#[cfg(test)]
#[path = "send_message_tests.rs"]
mod tests;
