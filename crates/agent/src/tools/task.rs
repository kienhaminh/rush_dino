//! Unified `task` tool (`list | get | create | update | claim | complete | block | cancel`)
//! enforcing granular `<resource>:<action>` permissions via [`TeamRuntime`].
use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    react_loop::ToolOutput,
    task::{NewTask, TaskPriority, TaskQuery, TaskStatus, TaskStore, TaskUpdate},
    team::{BotPermission, TeamRuntime},
    tool_registry::{Tool, parse_args},
};

type CancelCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TaskAction {
    List,
    Get,
    Create,
    Update,
    Claim,
    Complete,
    Block,
    Cancel,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskArgs {
    action: TaskAction,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    acceptance_criteria: Option<String>,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    depends_on: Option<Vec<String>>,
    #[serde(default)]
    resources: Option<Vec<String>>,
    #[serde(default)]
    priority: Option<TaskPriority>,
    #[serde(default)]
    assigned_to: Option<String>,
    #[serde(default)]
    status: Option<TaskStatus>,
    #[serde(default)]
    created_by: Option<String>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Gives bots permission-checked access to create, assign, claim, complete, block, and cancel
/// shared team tasks.
#[derive(Clone)]
pub struct TaskTool {
    store: TaskStore,
    caller_bot_id: String,
    session_id: Option<String>,
    team: Option<Arc<dyn TeamRuntime>>,
    wake: Option<Arc<Notify>>,
    on_cancel: Option<CancelCallback>,
}

impl TaskTool {
    pub fn new(store: TaskStore, caller_bot_id: impl Into<String>) -> Self {
        Self {
            store,
            caller_bot_id: caller_bot_id.into(),
            session_id: None,
            team: None,
            wake: None,
            on_cancel: None,
        }
    }

    pub fn with_session(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn with_team(mut self, team: Arc<dyn TeamRuntime>) -> Self {
        self.team = Some(team);
        self
    }

    pub fn with_wake(mut self, wake: Arc<Notify>) -> Self {
        self.wake = Some(wake);
        self
    }

    pub fn with_cancel_callback(mut self, cb: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_cancel = Some(Arc::new(cb));
        self
    }

    async fn caller_permissions(&self) -> std::result::Result<Vec<BotPermission>, ToolOutput> {
        let Some(team) = &self.team else {
            return Ok(BotPermission::all());
        };
        team.bot_permissions(&self.caller_bot_id)
            .await
            .map_err(|e| ToolOutput::err(e.to_string()))
    }

    fn require_perm(
        &self,
        perms: &[BotPermission],
        needed: BotPermission,
    ) -> std::result::Result<(), ToolOutput> {
        if perms.contains(&needed) {
            Ok(())
        } else {
            Err(ToolOutput::err(format!(
                "permission denied: bot '{}' lacks '{}'",
                self.caller_bot_id,
                needed.as_str()
            )))
        }
    }

    fn notify_dispatcher(&self) {
        if let Some(wake) = &self.wake {
            wake.notify_one();
        }
    }

    async fn handle_list(&self, args: TaskArgs) -> ToolOutput {
        let query = TaskQuery {
            status: args.status,
            assigned_to: args.assigned_to,
            created_by: args.created_by,
            limit: args.limit,
        };
        match self.store.list(query).await {
            Ok(tasks) if tasks.is_empty() => ToolOutput::ok("No tasks found."),
            Ok(tasks) => {
                let lines: Vec<String> = tasks
                    .into_iter()
                    .map(|t| {
                        let owner = t.assigned_to.as_deref().unwrap_or("unassigned");
                        let tags = if t.tags.is_empty() {
                            String::new()
                        } else {
                            format!(" [{}]", t.tags.join(", "))
                        };
                        format!(
                            "- {} | {} | {} | by {} -> {}{} — {}",
                            t.id, t.status, t.priority, t.created_by, owner, tags, t.title
                        )
                    })
                    .collect();
                ToolOutput::ok(lines.join("\n"))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_get(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for get");
        };
        match self.store.get(id).await {
            Ok(Some(task)) => ToolOutput::ok(
                serde_json::to_string_pretty(&task).unwrap_or_else(|_| task.title.clone()),
            ),
            Ok(None) => ToolOutput::err(format!("task '{id}' not found")),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_create(&self, args: TaskArgs) -> ToolOutput {
        let perms = match self.caller_permissions().await {
            Ok(p) => p,
            Err(out) => return out,
        };
        if let Err(out) = self.require_perm(&perms, BotPermission::TasksCreate) {
            return out;
        }
        let assigned_to = args
            .assigned_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if assigned_to.is_some()
            && let Err(out) = self.require_perm(&perms, BotPermission::TasksAssign)
        {
            return out;
        }
        let Some(title) = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("missing required field 'title' for create");
        };
        let Some(scope) = args
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("missing required field 'scope' for create");
        };

        match self
            .store
            .create(NewTask {
                title: title.to_owned(),
                scope: scope.to_owned(),
                acceptance_criteria: args.acceptance_criteria.unwrap_or_default(),
                tags: args.tags.unwrap_or_default(),
                priority: args.priority.unwrap_or_default(),
                created_by: self.caller_bot_id.clone(),
                assigned_to,
                depends_on: args.depends_on.unwrap_or_default(),
                resources: args.resources.unwrap_or_default(),
            })
            .await
        {
            Ok(task) => {
                self.notify_dispatcher();
                let target = task
                    .assigned_to
                    .as_deref()
                    .map(|b| format!("assigned to '{b}'"))
                    .unwrap_or_else(|| "open for peers to claim".to_owned());
                ToolOutput::ok(format!(
                    "Created task [{}] '{}' ({target}).",
                    task.id, task.title
                ))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_update(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for update");
        };
        let current = match self.store.get(id).await {
            Ok(Some(t)) => t,
            Ok(None) => return ToolOutput::err(format!("task '{id}' not found")),
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let perms = match self.caller_permissions().await {
            Ok(p) => p,
            Err(out) => return out,
        };
        let touches_assignee = args.assigned_to.is_some();
        let own_open =
            current.created_by == self.caller_bot_id && current.status == TaskStatus::Open;
        if touches_assignee || !own_open {
            if let Err(out) = self.require_perm(&perms, BotPermission::TasksAssign) {
                return out;
            }
        } else if let Err(out) = self.require_perm(&perms, BotPermission::TasksCreate) {
            return out;
        }

        let assigned_patch = args.assigned_to.map(|raw| {
            let trimmed = raw.trim().to_owned();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        match self
            .store
            .update(
                id,
                TaskUpdate {
                    title: args.title,
                    scope: args.scope,
                    acceptance_criteria: args.acceptance_criteria,
                    tags: args.tags,
                    priority: args.priority,
                    assigned_to: assigned_patch,
                    depends_on: args.depends_on,
                    resources: args.resources,
                },
            )
            .await
        {
            Ok(task) => {
                self.notify_dispatcher();
                ToolOutput::ok(format!("Updated task [{}] '{}'.", task.id, task.title))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_claim(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for claim");
        };
        let session = self
            .session_id
            .clone()
            .unwrap_or_else(|| format!("task:{id}"));
        match self.store.claim(id, &self.caller_bot_id, &session).await {
            Ok(Some(task)) => ToolOutput::ok(format!(
                "Claimed task [{}] '{}'.\n\n{}",
                task.id,
                task.title,
                task.execution_prompt()
            )),
            Ok(None) => ToolOutput::err(format!(
                "task '{id}' is not available to claim (already claimed, closed, or assigned to another peer)"
            )),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_complete(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for complete");
        };
        let Some(result) = args
            .result
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("missing required field 'result' for complete");
        };
        match self.store.complete(id, &self.caller_bot_id, result).await {
            Ok(task) => ToolOutput::ok(format!("Completed task [{}] '{}'.", task.id, task.title)),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_block(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for block");
        };
        let Some(reason) = args
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("missing required field 'reason' for block");
        };
        match self.store.block(id, &self.caller_bot_id, reason).await {
            Ok(task) => ToolOutput::ok(format!(
                "Marked task [{}] '{}' as blocked.",
                task.id, task.title
            )),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_cancel(&self, args: TaskArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for cancel");
        };
        let perms = match self.caller_permissions().await {
            Ok(p) => p,
            Err(out) => return out,
        };
        if let Err(out) = self.require_perm(&perms, BotPermission::TasksCancel) {
            return out;
        }
        if let Some(cb) = &self.on_cancel {
            cb(id);
        }
        match self.store.cancel(id).await {
            Ok(task) => ToolOutput::ok(format!("Cancelled task [{}] '{}'.", task.id, task.title)),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn name(&self) -> &str {
        "task"
    }

    fn description(&self) -> &str {
        "Shared team task queue: list/get tasks, create self-contained tasks for peers to pick up, assign/cancel when permitted, or claim/complete/block work."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "get", "create", "update", "claim", "complete", "block", "cancel"],
                    "description": "Action to perform on the shared task queue."
                },
                "id": {
                    "type": "string",
                    "description": "Task id (required for get, update, claim, complete, block, cancel)."
                },
                "title": {
                    "type": "string",
                    "description": "Short task title (required for create)."
                },
                "scope": {
                    "type": "string",
                    "description": "Full self-contained scope: context, goals, relevant paths/files, constraints, and non-goals (required for create)."
                },
                "acceptance_criteria": {
                    "type": "string",
                    "description": "Clear completion criteria and verification steps."
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional specialty hints (e.g. ['rust', 'backend'])."
                },
                "depends_on": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Prerequisite task IDs that must finish before this task can be claimed (their results are passed in automatically)."
                },
                "resources": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Files, directories, or resource keys exclusively locked while this task runs to prevent concurrent edits."
                },
                "priority": {
                    "type": "string",
                    "enum": ["low", "normal", "high"],
                    "description": "Task urgency (default 'normal')."
                },
                "assigned_to": {
                    "type": "string",
                    "description": "Optional target bot id (omit to leave open for peers to self-pick; requires 'tasks:assign')."
                },
                "status": {
                    "type": "string",
                    "enum": ["open", "in_progress", "done", "blocked", "cancelled"],
                    "description": "Optional status filter for 'list'."
                },
                "created_by": {
                    "type": "string",
                    "description": "Optional creator filter for 'list'."
                },
                "result": {
                    "type": "string",
                    "description": "Concise factual summary of completed work (required for 'complete')."
                },
                "reason": {
                    "type": "string",
                    "description": "Exact blocker preventing completion (required for 'block')."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of tasks to return for 'list'."
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: TaskArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match parsed.action {
            TaskAction::List => self.handle_list(parsed).await,
            TaskAction::Get => self.handle_get(parsed).await,
            TaskAction::Create => self.handle_create(parsed).await,
            TaskAction::Update => self.handle_update(parsed).await,
            TaskAction::Claim => self.handle_claim(parsed).await,
            TaskAction::Complete => self.handle_complete(parsed).await,
            TaskAction::Block => self.handle_block(parsed).await,
            TaskAction::Cancel => self.handle_cancel(parsed).await,
        }
    }
}
