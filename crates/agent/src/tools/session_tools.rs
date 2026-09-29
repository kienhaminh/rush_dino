use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use rushdino_providers::types::ChatResponse;

use crate::{
    conversation::ConversationManager,
    tool_registry::Tool,
    tools::agent_turn::{run_agent_turn, AgentTurnCtx},
    tracing::{Attribution, SpanKind, SpanStart},
};

async fn run_session_turn(
    ctx: &AgentTurnCtx,
    conversation_id: &str,
    input: &str,
) -> Result<ChatResponse> {
    if matches!(
        crate::project_scope::current(),
        Some(crate::project_scope::ProjectScope::Project(_))
    ) {
        return Err(AppError::Validation(
            "Use delegate for work within this Project".into(),
        ));
    }
    let project_agent: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_pm WHERE agent_id=? UNION ALL SELECT 1 FROM project_team_members WHERE agent_id=?)")
        .bind(conversation_id).bind(conversation_id).fetch_one(ctx.conversation.pool().as_ref()).await?;
    if project_agent {
        return Err(AppError::Validation(
            "Use project dispatch for assigned Project agents".into(),
        ));
    }
    if conversation_id == DESKTOP_CONVERSATION_ID {
        return Err(AppError::Validation(
            "cannot send to the desktop conversation from a tool; reply directly instead"
                .to_owned(),
        ));
    }
    match ctx.conversation.get_conversation(conversation_id).await {
        Ok(conversation) if conversation.project_id.is_some() => {
            return Err(AppError::Validation(
                "Project history is read-only; use project dispatch through Main".into(),
            ));
        }
        Ok(conversation) if conversation.source == "desktop" => {
            return Err(AppError::Validation(
                "Desktop history is read-only; reply in Main".into(),
            ));
        }
        Ok(_) => {}
        Err(AppError::NotFound(_)) => {
            ctx.conversation
                .create_agent_conversation_with_id(conversation_id, input)
                .await?;
        }
        Err(err) => return Err(err),
    }
    let span_name = format!("session: {conversation_id}");
    let span = SpanStart {
        input_excerpt: Some(input),
        attribution: Attribution {
            conversation_id: Some(conversation_id.to_owned()),
            ..Default::default()
        },
        ..SpanStart::new(SpanKind::Request, &span_name)
    };
    run_agent_turn(
        ctx,
        conversation_id,
        input,
        crate::spend::Origin::Delegation,
        span,
    )
    .await
}

pub struct SessionManageTool {
    conversation: Arc<ConversationManager>,
}

impl SessionManageTool {
    pub fn new(conversation: Arc<ConversationManager>) -> Self {
        Self { conversation }
    }
}

#[async_trait]
impl Tool for SessionManageTool {
    fn name(&self) -> &str {
        "session_manage"
    }

    fn description(&self) -> &str {
        "Manage sessions: create, get, or delete. Use `action` to specify the operation."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["create", "get", "delete"],
                    "description": "Operation: create a new session, get session details, or delete a session"
                },
                "title": {
                    "type": "string",
                    "description": "Session title (required for 'create')"
                },
                "sessionId": {
                    "type": "string",
                    "description": "Session ID (required for 'get' and 'delete')"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;

        match action {
            "create" => {
                let title = args.get("title").and_then(Value::as_str).ok_or_else(|| {
                    AppError::Validation("title is required for 'create'".to_owned())
                })?;
                let session = self
                    .conversation
                    .create_agent_conversation_with_id(&Uuid::new_v4().to_string(), title.trim())
                    .await?;
                serde_json::to_string_pretty(&json!(session))
                    .map_err(|e| AppError::Agent(e.to_string()))
            }
            "get" => {
                let session_id =
                    args.get("sessionId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            AppError::Validation("sessionId is required for 'get'".to_owned())
                        })?;
                let session = self
                    .conversation
                    .get_conversation_record(session_id)
                    .await?;
                let messages = self.conversation.get_messages(session_id).await?;
                serde_json::to_string_pretty(&json!({
                    "session": {
                        "id": session.conversation.id,
                        "title": session.conversation.title,
                        "createdAt": session.conversation.created_at.to_rfc3339(),
                        "updatedAt": session.conversation.updated_at.to_rfc3339(),
                        "archivedAt": session.archived_at.map(|value| value.to_rfc3339()),
                    },
                    "messages": messages,
                }))
                .map_err(|e| AppError::Agent(e.to_string()))
            }
            "delete" => {
                let session_id =
                    args.get("sessionId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            AppError::Validation("sessionId is required for 'delete'".to_owned())
                        })?;
                if session_id == DESKTOP_CONVERSATION_ID {
                    return Err(AppError::Validation(
                        "Cannot delete the desktop conversation".to_owned(),
                    ));
                }
                self.conversation.delete_conversation(session_id).await?;
                Ok(format!("{{\"deleted\": \"{session_id}\"}}"))
            }
            other => Err(AppError::Validation(format!(
                "unknown action '{other}'. Use one of: create, get, delete"
            ))),
        }
    }
}

pub struct SessionSendTool {
    deps: AgentTurnCtx,
}

impl SessionSendTool {
    pub fn new(deps: AgentTurnCtx) -> Self {
        Self { deps }
    }
}

#[async_trait]
impl Tool for SessionSendTool {
    fn name(&self) -> &str {
        "session_send"
    }

    fn description(&self) -> &str {
        "Send a message into an existing session and wait for the agent reply."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sessionId": {"type": "string"},
                "message": {"type": "string"}
            },
            "required": ["sessionId", "message"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let session_id = args
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("sessionId is required".to_owned()))?;
        let message = args
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("message is required".to_owned()))?;
        let response = run_session_turn(&self.deps, session_id, message).await?;
        serde_json::to_string_pretty(&json!({
            "sessionId": session_id,
            "reply": response.content,
        }))
        .map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;
    use std::sync::Arc;

    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::SqlitePool;

    use super::*;
    use crate::conversation::ConversationManager;

    async fn make_migrated_pool() -> Arc<SqlitePool> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        pool
    }

    // ── SessionManageTool ──────────────────────────────────────────────────

    #[tokio::test]
    async fn session_manage_create() {
        let pool = make_migrated_pool().await;
        let conversation = Arc::new(ConversationManager::new(pool.clone()));
        let tool = SessionManageTool::new(conversation.clone());

        let result = tool
            .execute(serde_json::json!({"action": "create", "title": "Complex Task Session"}))
            .await;

        assert!(result.is_ok(), "expected Ok, got: {:?}", result);
        let body: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(body["title"], "Complex Task Session");
        assert!(body["id"].is_string(), "session id should be a string");

        let sessions = conversation.list_agent_conversations().await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Complex Task Session");
    }

    #[tokio::test]
    async fn session_manage_create_unique_ids() {
        let pool = make_migrated_pool().await;
        let conversation = Arc::new(ConversationManager::new(pool.clone()));
        let tool = SessionManageTool::new(conversation.clone());

        let r1 = tool
            .execute(serde_json::json!({"action": "create", "title": "Task A"}))
            .await
            .unwrap();
        let r2 = tool
            .execute(serde_json::json!({"action": "create", "title": "Task B"}))
            .await
            .unwrap();

        let v1: serde_json::Value = serde_json::from_str(&r1).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&r2).unwrap();
        assert_ne!(v1["id"], v2["id"], "each session must have a unique id");
    }

    #[tokio::test]
    async fn session_manage_create_rejects_missing_title() {
        let pool = make_migrated_pool().await;
        let conversation = Arc::new(ConversationManager::new(pool));
        let tool = SessionManageTool::new(conversation);

        let result = tool.execute(serde_json::json!({"action": "create"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("title"));
    }

    #[tokio::test]
    async fn session_manage_rejects_unknown_action() {
        let pool = make_migrated_pool().await;
        let conversation = Arc::new(ConversationManager::new(pool));
        let tool = SessionManageTool::new(conversation);

        let result = tool.execute(serde_json::json!({"action": "archive"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unknown action"));
    }
}
