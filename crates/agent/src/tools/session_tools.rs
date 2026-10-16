use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use rushdino_providers::types::ChatResponse;

use crate::{
    conversation::ConversationManager,
    session_hook::{ChildRunStartParams, ToolSessionHook},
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
    let project_agent: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_pm WHERE session_id=? UNION ALL SELECT 1 FROM project_team_members WHERE session_id=? UNION ALL SELECT 1 FROM runtime_run_projects WHERE session_id=?)")
        .bind(conversation_id).bind(conversation_id).bind(conversation_id).fetch_one(ctx.conversation.pool().as_ref()).await?;
    if project_agent || conversation_id.starts_with("project-main-") {
        return Err(AppError::Validation(
            "Use project dispatch for Project execution sessions".into(),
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
        crate::tracing::Purpose::AgentTurn,
        span,
    )
    .await
}

pub struct SessionManageTool {
    conversation: Arc<ConversationManager>,
    pub session_hook: Option<Arc<dyn ToolSessionHook>>,
}

impl SessionManageTool {
    pub fn new(conversation: Arc<ConversationManager>) -> Self {
        Self {
            conversation,
            session_hook: None,
        }
    }

    pub fn with_hook(mut self, hook: Arc<dyn ToolSessionHook>) -> Self {
        self.session_hook = Some(hook);
        self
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
                let parent_ctx = crate::tools::bash::current_tool_execution_context();
                let parent_session = parent_ctx
                    .as_ref()
                    .and_then(|c| c.session_id.as_deref().or(c.conversation_id.as_deref()));
                if let Some(hook) = &self.session_hook {
                    let _ = hook.on_session_created(&session.id, parent_session).await;
                }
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
    pub session_hook: Option<Arc<dyn ToolSessionHook>>,
}

impl SessionSendTool {
    pub fn new(deps: AgentTurnCtx) -> Self {
        Self {
            deps,
            session_hook: None,
        }
    }

    pub fn with_hook(mut self, hook: Arc<dyn ToolSessionHook>) -> Self {
        self.session_hook = Some(hook);
        self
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

        let parent_ctx = crate::tools::bash::current_tool_execution_context();
        let parent_session = parent_ctx
            .as_ref()
            .and_then(|c| c.session_id.as_deref().or(c.conversation_id.as_deref()));
        let parent_run = parent_ctx.as_ref().and_then(|c| c.run_id.as_deref());
        let child_run_id = Uuid::new_v4().to_string();

        if let Some(hook) = &self.session_hook {
            let _ = hook.on_session_created(session_id, parent_session).await;
            let title = format!(
                "Session message: {}",
                crate::engine_bootstrap::title_from(message)
            );
            let _ = hook
                .on_child_run_started(ChildRunStartParams {
                    run_id: &child_run_id,
                    child_session_id: session_id,
                    title: &title,
                    input_text: message,
                    parent_session_id: parent_session,
                    parent_run_id: parent_run,
                    source: "tool:session_send",
                })
                .await;
        }

        match run_session_turn(&self.deps, session_id, message).await {
            Ok(response) => {
                if let Some(hook) = &self.session_hook {
                    let _ = hook
                        .on_child_run_completed(&child_run_id, Some(&response.content), None)
                        .await;
                }
                serde_json::to_string_pretty(&json!({
                    "sessionId": session_id,
                    "reply": response.content,
                }))
                .map_err(|e| AppError::Agent(e.to_string()))
            }
            Err(err) => {
                if let Some(hook) = &self.session_hook {
                    let _ = hook
                        .on_child_run_completed(&child_run_id, None, Some(&err.to_string()))
                        .await;
                }
                Err(err)
            }
        }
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
    async fn session_manage_create_with_hook_sets_parent_lineage() {
        let pool = make_migrated_pool().await;
        let conversation = Arc::new(ConversationManager::new(pool.clone()));
        let hook = Arc::new(crate::session_hook::RuntimeSessionHook::new(pool.clone()));
        let tool = SessionManageTool::new(conversation.clone()).with_hook(hook);

        let parent_ctx = crate::tools::bash::ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some("parent-task".to_owned()),
            conversation_id: Some("parent-conv".to_owned()),
            run_id: Some("run-parent".to_owned()),
            delegation_depth: 0,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };

        let result = crate::tools::bash::with_tool_execution_context(parent_ctx, async {
            tool.execute(serde_json::json!({"action": "create", "title": "Subtask Session"}))
                .await
        })
        .await
        .unwrap();

        let body: serde_json::Value = serde_json::from_str(&result).unwrap();
        let child_id = body["id"].as_str().unwrap();

        let parent_id: Option<String> =
            sqlx::query_scalar("SELECT parent_id FROM conversations WHERE id = ?")
                .bind(child_id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();

        assert_eq!(parent_id.as_deref(), Some("parent-task"));
    }
}
