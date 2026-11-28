use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::AgentMessageStore,
    bot_tasks::{BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput},
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::normalize_agent_name,
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// In-process Kanban board (`bot_tasks`) and read-only bot roster tool.
pub struct TeamTasksTool {
    tasks: BotTaskStore,
    agent_manager: Arc<AgentManager>,
    inbox: TeamInbox,
}

impl TeamTasksTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            tasks: BotTaskStore::new(pool),
            inbox: TeamInbox::new(message_store, agent_manager.clone()),
            agent_manager,
        }
    }

    fn validate_assigned_agent(&self, raw: Option<&str>) -> Result<()> {
        let Some(agent) = raw.map(normalize_agent_name).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        if self.agent_manager.get(&agent).is_none() {
            return Err(AppError::Validation(format!("unknown agent: {agent}")));
        }
        Ok(())
    }
}

#[async_trait]
impl Tool for TeamTasksTool {
    fn name(&self) -> &str {
        "team_tasks"
    }

    fn description(&self) -> &str {
        "Manage shared Kanban board tasks (`backlog`, `in_progress`, `review`, `blocked`, `done`) \
         and inspect available team bots without leaving the backend."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "get", "create", "update", "delete", "dispatch", "list_agents", "get_agent"],
                    "description": "Operation to execute"
                },
                "id": { "type": "string", "description": "Task id (for get, update, delete, dispatch) or bot id (for get_agent)" },
                "title": { "type": "string", "description": "Task title (create, update)" },
                "description": { "type": "string", "description": "Task details (create, update)" },
                "status": {
                    "type": "string",
                    "enum": ["backlog", "in_progress", "review", "blocked", "done"],
                    "description": "Filter status (list) or target status (create, update)"
                },
                "priority": {
                    "type": "string",
                    "enum": ["low", "medium", "high", "urgent"],
                    "description": "Task priority (create, update)"
                },
                "assigned_agent": { "type": "string", "description": "Assigned bot id (create, update)" },
                "position": { "type": "integer", "description": "Column position (update)" },
                "expected_proof": { "type": "string", "description": "Expected proof of completion (create, update)" },
                "labels": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Task labels such as 'build:<session_id>'"
                },
                "agent_id": { "type": "string", "description": "Target bot id override for dispatch" },
                "agent": { "type": "string", "description": "Filter assignee on list ('unassigned' or bot id)" },
                "q": { "type": "string", "description": "Search query on list" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;

        let result = match action {
            "list" => {
                let status = args
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(BotTaskStatus::parse)
                    .transpose()?;
                let items = self
                    .tasks
                    .list(
                        status,
                        args.get("agent").and_then(Value::as_str),
                        args.get("q").and_then(Value::as_str),
                    )
                    .await?;
                json!({ "items": items })
            }
            "get" => {
                let id = required_str(&args, "id")?;
                let task = self
                    .tasks
                    .get(&id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
                json!(task)
            }
            "create" => {
                let title = required_str(&args, "title")?;
                let assigned_agent = optional_str(&args, "assigned_agent");
                self.validate_assigned_agent(assigned_agent.as_deref())?;
                let created_by = current_tool_execution_context()
                    .map(|ctx| ctx.actor_id)
                    .filter(|actor| !actor.trim().is_empty())
                    .unwrap_or_else(|| "main".to_owned());
                let task = self
                    .tasks
                    .create(CreateBotTaskInput {
                        title,
                        description: optional_str(&args, "description").unwrap_or_default(),
                        status: optional_str(&args, "status"),
                        priority: optional_str(&args, "priority"),
                        assigned_agent,
                        expected_proof: optional_str(&args, "expected_proof"),
                        labels: parse_string_list(&args, "labels")?,
                        created_by: Some(created_by),
                    })
                    .await?;
                json!(task)
            }
            "update" => {
                let id = required_str(&args, "id")?;
                let assigned_agent = optional_str(&args, "assigned_agent");
                self.validate_assigned_agent(assigned_agent.as_deref())?;
                let task = self
                    .tasks
                    .update(
                        &id,
                        UpdateBotTaskInput {
                            title: optional_str(&args, "title"),
                            description: optional_str(&args, "description"),
                            status: optional_str(&args, "status"),
                            priority: optional_str(&args, "priority"),
                            assigned_agent,
                            position: args.get("position").and_then(Value::as_i64),
                            expected_proof: optional_str(&args, "expected_proof"),
                            labels: args
                                .get("labels")
                                .filter(|v| !v.is_null())
                                .map(|_| parse_string_list(&args, "labels"))
                                .transpose()?,
                        },
                    )
                    .await?;
                json!(task)
            }
            "delete" => {
                let id = required_str(&args, "id")?;
                if !self.tasks.delete(&id).await? {
                    return Err(AppError::NotFound(format!("unknown task: {id}")));
                }
                json!({ "deleted": true, "id": id })
            }
            "dispatch" => {
                let id = required_str(&args, "id")?;
                let task = self
                    .tasks
                    .get(&id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
                let target_agent = optional_str(&args, "agent_id")
                    .map(|raw| normalize_agent_name(&raw))
                    .filter(|s| !s.is_empty())
                    .or_else(|| task.assigned_agent.clone())
                    .ok_or_else(|| {
                        AppError::Validation("choose an assigned bot before dispatching".into())
                    })?;
                self.validate_assigned_agent(Some(&target_agent))?;

                let mut prompt = format!("[Board task: {}]", task.title);
                if !task.description.trim().is_empty() {
                    prompt.push_str("\n\n");
                    prompt.push_str(task.description.trim());
                }
                if let Some(proof) = task
                    .expected_proof
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    prompt.push_str("\n\nExpected proof: ");
                    prompt.push_str(proof);
                }

                let delivered = self
                    .inbox
                    .send_message(SendAgentMessageInput {
                        to: target_agent.clone(),
                        content: prompt,
                        kind: Some("request".to_owned()),
                        expected_proof: task.expected_proof.clone(),
                        ..SendAgentMessageInput::default()
                    })
                    .await?;
                let updated = self
                    .tasks
                    .mark_dispatched(&id, &target_agent, &delivered.message.id)
                    .await?;
                json!({
                    "task": updated,
                    "messageId": delivered.message.id,
                    "status": delivered.status,
                    "blockedReason": delivered.blocked_reason,
                })
            }
            "list_agents" => {
                let items: Vec<Value> = self
                    .agent_manager
                    .list()
                    .into_iter()
                    .map(bot_summary)
                    .collect();
                json!({ "items": items })
            }
            "get_agent" => {
                let raw_id = required_str(&args, "id")?;
                let id = normalize_agent_name(&raw_id);
                let agent = self
                    .agent_manager
                    .get(&id)
                    .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
                bot_summary(agent)
            }
            other => return Err(AppError::Validation(format!("unknown action: {other}"))),
        };

        serde_json::to_string_pretty(&result).map_err(|e| AppError::Agent(e.to_string()))
    }
}

fn bot_summary(agent: AgentTemplate) -> Value {
    json!({
        "id": agent.name,
        "displayName": agent.display_name,
        "description": agent.description,
        "rules": agent.rules,
        "icon": agent.icon,
        "owns": agent.owns,
        "antiJobs": agent.anti_jobs,
        "oversight": agent.oversight,
        "proofRequirements": agent.proof_requirements,
        "claimTags": agent.claim_tags,
        "tools": agent.tools,
        "skills": agent.skills,
        "inboxEnabled": agent.inbox_enabled,
    })
}

fn required_str(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

fn optional_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn parse_string_list(args: &Value, key: &str) -> Result<Vec<String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| AppError::Validation(format!("{key} entries must be strings")))
            })
            .collect(),
        Some(_) => Err(AppError::Validation(format!("{key} must be an array"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::bash::{with_tool_execution_context, ToolExecutionContext};

    #[tokio::test]
    async fn team_tasks_tool_creates_updates_and_dispatches_in_process() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
                .await
                .unwrap(),
        );
        let agent_manager = Arc::new(AgentManager::with_pool(
            pool.clone(),
            dir.path().join("agents"),
        ));
        agent_manager
            .save(&crate::agent_manager::default_main_template())
            .unwrap();
        let mut scout = crate::agent_manager::default_main_template();
        scout.name = "scout".to_owned();
        agent_manager.save(&scout).unwrap();

        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let tool = TeamTasksTool::new(pool, store.clone(), agent_manager);

        let ctx = ToolExecutionContext {
            actor_id: "main".to_owned(),
            mission_id: Some("mission-tasks".to_owned()),
            ..Default::default()
        };

        let created_raw = with_tool_execution_context(
            ctx.clone(),
            tool.execute(json!({
                "action": "create",
                "title": "Audit tools",
                "assigned_agent": "scout",
                "expected_proof": "test output"
            })),
        )
        .await
        .unwrap();
        let created: Value = serde_json::from_str(&created_raw).unwrap();
        assert_eq!(created["createdBy"], "main");
        let task_id = created["id"].as_str().unwrap().to_owned();

        let dispatched_raw = with_tool_execution_context(
            ctx,
            tool.execute(json!({
                "action": "dispatch",
                "id": task_id
            })),
        )
        .await
        .unwrap();
        let dispatched: Value = serde_json::from_str(&dispatched_raw).unwrap();
        assert_eq!(dispatched["task"]["status"], "in_progress");
        let inbox = store.inbox("scout", true).await.unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].mission_id.as_deref(), Some("mission-tasks"));
    }
}
