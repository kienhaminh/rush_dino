//! Task commands derive the source and the executing lease from the turn.
//! Neither a reply address nor a lease credential is a model argument.
use crate::tasks::access::{denied, ensure_member, external_origin, same_source};
use crate::{
    agent_manager::AgentManager,
    tasks::{NewTask, ReviewMode, Task, TaskMode, TaskOrigin, TaskSpec, TaskStore, TrackingAction},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};
use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;

/// Only execution can transfer final delivery from the current chat to Board.
pub(crate) fn starts_work(name: &str, args: &Value) -> bool {
    name == "tasks"
        && (args["action"] == "activate"
            || (args["action"] == "create" && args["mode"] != "tracking"))
}

pub struct TasksTool {
    pub pool: Arc<SqlitePool>,
    pub bots: Arc<AgentManager>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    Create,
    Activate,
    MarkDone,
    List,
    Cancel,
    Revise,
    Reassign,
    Resume,
    Child,
    Ask,
    WaitUntil,
    WaitFor,
    Pause,
    ReadResult,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Args {
    action: Action,
    mode: Option<TaskMode>,
    task_id: Option<String>,
    revision: Option<i64>,
    offset: Option<i64>,
    objective_key: Option<String>,
    brief: Option<String>,
    user_delivery: Option<String>,
    acceptance: Option<String>,
    depends_on: Option<Vec<String>>,
    reference_ids: Option<Vec<String>>,
    artifacts: Option<Vec<String>>,
    text: Option<String>,
    title: Option<String>,
    files: Option<Vec<String>>,
    bot_id: Option<String>,
    timestamp: Option<i64>,
}

fn summary(t: &Task) -> Value {
    json!({"task_id":t.task_id,"mode":t.mode,"due_at":t.due_at,"acceptance":t.acceptance,"depends_on":t.depends_on,"reference_ids":t.reference_ids,"blocked":t.blocked,"parent_task_id":t.parent_task_id,"goal":t.goal,"title":t.title,"files":t.files,"revision":t.revision,"bot_id":(t.mode == TaskMode::Execution).then_some(&t.assignee_bot_id),"status":t.status,"review_mode":t.review_mode,"reviewer_bot_id":t.reviewer_bot_id,"question_id":t.question_id,"waiting_reason":t.waiting_reason,"delivery_status":t.delivery_status})
}

impl TasksTool {
    async fn source(&self, c: &ToolContext) -> Result<TaskOrigin> {
        if let Some(channel) = crate::channel_turn::channel_of_context(c) {
            if !crate::action_origin::channel_request_is_from_operator(c, &channel).await {
                return Err(denied());
            }
        }
        let bot = self.bots.resolve(c.actor())?;
        let conv = c
            .operator_chat_id
            .as_deref()
            .or(c.conversation_id.as_deref())
            .ok_or_else(denied)?;
        let mut origin = TaskOrigin {
            channel: "desktop".into(),
            conversation_id: conv.into(),
            account_id: None,
            thread_id: None,
            reply_bot_id: bot,
            requester_id: "local".into(),
            source_message_id: String::new(),
        };
        if let Some(expected_group) = crate::groups::wakes::group_of_conversation(conv) {
            let (group, msg, true) =
                crate::groups::task_source(&self.pool, c.run_id.as_deref().ok_or_else(denied)?)
                    .await?
                    .ok_or_else(denied)?
            else {
                return Err(denied());
            };
            if group != expected_group {
                return Err(denied());
            }
            origin.channel = "group".into();
            origin.conversation_id = group;
            origin.source_message_id = msg;
            ensure_member(&self.pool, &origin, &origin.reply_bot_id).await?;
        } else if crate::team_ops::is_operator_turn(c) {
            let messages = c.operator_messages.read().map_err(|_| denied())?;
            let msg = messages
                .iter()
                .rev()
                .find(|m| m.conversation_id == conv)
                .ok_or_else(denied)?;
            origin.source_message_id = msg.id.clone();
        } else {
            return external_origin(&self.pool, c, &origin.reply_bot_id, conv).await;
        }
        Ok(origin)
    }
}

#[async_trait]
impl TypedTool for TasksTool {
    type Args = Args;
    type Output = Value;
    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::TASKS;
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }
    fn offered(&self, c: &ToolContext) -> bool {
        c.delegation_depth == 0
            && c.loop_id.is_none()
            && (c.is_task()
                || crate::team_ops::is_operator_turn(c)
                || c.conversation_id
                    .as_deref()
                    .and_then(crate::groups::wakes::group_of_conversation)
                    .is_some()
                || c.channel_receipt_id.is_some()
                || c.operator_chat_id
                    .as_deref()
                    .is_some_and(|s| s.starts_with("telegram-dm:")))
    }
    async fn call(&self, c: &ToolContext, a: Args) -> Result<Value> {
        if !self.offered(c) {
            return Err(denied());
        }
        let store = TaskStore::new(self.pool.clone());
        let need = |key: &str| AppError::Validation(format!("{key} is required"));
        let text = || super::require_non_empty(a.text.clone(), "text");
        let key = || super::require_non_empty(a.objective_key.clone(), "objective_key");
        let bot = || self.bots.resolve(a.bot_id.as_deref().unwrap_or(c.actor()));
        let files = a.files.as_deref().unwrap_or_default();
        let title = a.title.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if title.is_some_and(|s| s.chars().count() > 100 || s.chars().any(char::is_control)) {
            return Err(AppError::Validation(
                "Use a one-line task title of at most 100 characters.".into(),
            ));
        }
        let delivery = a.user_delivery.as_deref();
        if delivery.is_some()
            && (c.is_task() || !matches!(a.action, Action::Create) || a.timestamp.is_some())
        {
            return Err(AppError::Validation(
                "Set user_delivery only on immediate creation.".into(),
            ));
        }
        if a.mode.is_some() && (c.is_task() || !matches!(a.action, Action::Create | Action::List)) {
            return Err(AppError::Validation(
                "Use mode only on create or list.".into(),
            ));
        }
        let mode = a.mode.unwrap_or_default();
        if mode == TaskMode::Tracking
            && matches!(a.action, Action::Create)
            && (a.bot_id.is_some()
                || a.brief.is_some()
                || delivery.is_some()
                || !files.is_empty()
                || a.artifacts.is_some()
                || a.depends_on.is_some()
                || a.reference_ids.is_some())
        {
            return Err(AppError::Validation(
                "Track personal work without assignment, dependencies or file access.".into(),
            ));
        }
        let mut spec = TaskSpec {
            mode,
            review_mode: None,
            delivery,
            title,
            acceptance: a
                .acceptance
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            depends_on: a.depends_on.as_deref().unwrap_or_default(),
            reference_ids: a.reference_ids.as_deref().unwrap_or_default(),
            artifacts: a.artifacts.as_deref().unwrap_or_default(),
        };
        if (!files.is_empty()
            || title.is_some()
            || !spec.reference_ids.is_empty()
            || !spec.artifacts.is_empty()
            || spec.acceptance.is_some()
            || (!spec.depends_on.is_empty() && !matches!(a.action, Action::WaitFor)))
            && !matches!(a.action, Action::Create | Action::Revise | Action::Child)
        {
            return Err(AppError::Validation(
                "Only create, revise and child accept assignment details.".into(),
            ));
        }
        let mut reply_owner = None;
        let task = if c.is_task() {
            let lease = store.current_lease(c).await?;
            if matches!(a.action, Action::ReadResult) {
                return store
                    .result_page(
                        &lease,
                        a.task_id.as_deref().ok_or_else(|| need("task_id"))?,
                        a.revision.ok_or_else(|| need("revision"))?,
                        a.offset.unwrap_or_default(),
                    )
                    .await;
            }
            if lease.task.coordinator_run_id.is_some() {
                return Err(denied());
            }
            match a.action {
                Action::List => {
                    let rows = store.worker_tasks(&lease).await?;
                    return Ok(json!(rows.iter().map(summary).collect::<Vec<_>>()));
                }
                Action::Ask => store.wait_for_answer(&lease, &text()?).await?,
                Action::Pause => store.pause(&lease, &text()?).await?,
                Action::WaitUntil => {
                    store
                        .wait_until(&lease, a.timestamp.ok_or_else(|| need("timestamp"))?)
                        .await?
                }
                Action::WaitFor => {
                    let visible = store.worker_tasks(&lease).await?;
                    if spec
                        .depends_on
                        .iter()
                        .any(|id| !visible.iter().skip(1).any(|t| &t.task_id == id))
                    {
                        return Err(denied());
                    }
                    store.wait_for(&lease, spec.depends_on).await?
                }
                Action::Child => {
                    let assignee = bot()?;
                    ensure_member(&self.pool, &lease.task.origin, &assignee).await?;
                    spec.review_mode = Some(ReviewMode::for_assignment(
                        &lease.task.assignee_bot_id,
                        &assignee,
                    ));
                    store
                        .create_child_with_files(&lease, &key()?, &text()?, &assignee, files, spec)
                        .await?
                }
                _ => return Err(denied()),
            }
        } else {
            if matches!(a.action, Action::ReadResult) {
                return Err(denied());
            }
            let origin = self.source(c).await?;
            let request = c
                .operator_messages
                .read()
                .map_err(|_| denied())?
                .iter()
                .rev()
                .find(|m| {
                    let source = if origin.channel == "telegram_dm" {
                        c.run_id.as_deref()
                    } else {
                        Some(origin.source_message_id.as_str())
                    };
                    Some(m.id.as_str()) == source && m.conversation_id == origin.conversation_id
                })
                .map(|m| m.text.clone());
            if !spec.artifacts.is_empty() {
                let explicitly_named: Vec<_> = spec
                    .artifacts
                    .iter()
                    .filter(|item| {
                        let path = item.rsplit_once('#').map_or(item.as_str(), |p| p.0);
                        request
                            .as_deref()
                            .is_some_and(|text| crate::tasks::media::named(text, path))
                    })
                    .cloned()
                    .collect();
                if !explicitly_named.is_empty() {
                    crate::team_ops::authorize_artifacts(c, &explicitly_named, &bot()?).await?;
                }
            }
            let files = crate::tasks::media::Files {
                paths: files,
                operator: Some((c, request.as_deref())),
            };
            match a.action {
                Action::List => {
                    let rows = store
                        .visible_tasks(&origin, a.mode, a.offset.unwrap_or_default())
                        .await?;
                    return Ok(json!(rows.iter().map(summary).collect::<Vec<_>>()));
                }
                Action::Create => {
                    if delivery.is_some_and(|value| value != "chat")
                        && (origin.channel != "desktop" || origin.requester_id != "local")
                    {
                        return Err(denied());
                    }
                    let assignee_bot_id = bot()?;
                    ensure_member(&self.pool, &origin, &assignee_bot_id).await?;
                    spec.review_mode = Some(ReviewMode::for_assignment(
                        &origin.reply_bot_id,
                        &assignee_bot_id,
                    ));
                    let input = NewTask {
                        origin,
                        objective_key: key()?,
                        goal: text()?,
                        assignee_bot_id,
                        space_id: c.space_binding.space_id().map(str::to_owned),
                        due_at: a.timestamp,
                    };
                    if mode == TaskMode::Execution
                        && (input.assignee_bot_id != input.origin.reply_bot_id
                            || input.due_at.is_none())
                    {
                        let created = store
                            .delegate(
                                input,
                                c.run_id.as_deref(),
                                request.as_deref(),
                                a.brief.as_deref(),
                                files,
                                spec,
                            )
                            .await?;
                        reply_owner = Some(created.parent_task_id.is_some());
                        created
                    } else {
                        store.create_task_with_files(input, files, spec).await?
                    }
                }
                _ => {
                    let id = a.task_id.as_deref().ok_or_else(|| need("task_id"))?;
                    let rev = a.revision.ok_or_else(|| need("revision"))?;
                    let old = store.get(id).await?.ok_or_else(denied)?;
                    if !same_source(&origin, &old.origin) {
                        return Err(denied());
                    }
                    match a.action {
                        Action::Activate | Action::MarkDone => {
                            let assignee;
                            let action = if matches!(a.action, Action::Activate) {
                                assignee = bot()?;
                                reply_owner = Some(false);
                                TrackingAction::Activate {
                                    bot: &assignee,
                                    run: c.run_id.as_deref().ok_or_else(denied)?,
                                }
                            } else {
                                TrackingAction::MarkDone
                            };
                            store.update_tracking(&origin, id, rev, action).await?
                        }
                        Action::Cancel => store.cancel(id, rev).await?,
                        Action::Revise => {
                            store
                                .revise_with_files(id, rev, &text()?, &[], files, spec)
                                .await?
                        }
                        Action::Reassign => {
                            let assignee = self
                                .bots
                                .resolve(&super::require_non_empty(a.bot_id, "bot_id")?)?;
                            ensure_member(&self.pool, &origin, &assignee).await?;
                            store.reassign_task(id, rev, &assignee).await?
                        }
                        Action::Resume => store.resume(id, rev).await?,
                        _ => return Err(denied()),
                    }
                }
            }
        };
        if task.mode == TaskMode::Execution {
            crate::engine::task_runtime::signal();
        }
        if let Some(coordinated) = reply_owner {
            // Board synthesis owns final delivery once this turn closes.
            let (owner, next) = if coordinated {
                (
                    "coordinator",
                    "Board combines accepted results for user review after this turn ends. Do not poll or wait. Finish assigning work and pass on essential evidence. Leave final delivery to the coordinator. End with Board ⏳ or brief private evidence.",
                )
            } else {
                (
                    "task",
                    "This assignment starts after this turn ends. Do not poll or wait. Finish assigning related work, then end with Board ⏳.",
                )
            };
            // The caller already has the assignment text and file list. The
            // full record remains available via list, including on retries.
            return Ok(json!({
                "task_id": task.task_id, "mode":task.mode, "parent_task_id": task.parent_task_id,
                "title": task.title, "bot_id": task.assignee_bot_id,
                "revision": task.revision, "status": task.status, "review_mode": task.review_mode,
                "blocked": task.blocked, "reply_owner": owner, "next": next
            }));
        }
        Ok(summary(&task))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tracking_operator_round_trip_without_execution() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let bots = Arc::new(AgentManager::with_pool(
            pool.clone(),
            dir.path().join("agents"),
        ));
        bots.hydrate().await.unwrap();
        bots.save_bot(&crate::agent_manager::default_main_template())
            .await
            .unwrap();
        let ctx = ToolContext {
            actor_id: bots.get_main().id,
            actor_is_main: true,
            turn: crate::caller::TurnAuthority::Operator,
            desktop_turn: true,
            conversation_id: Some("chat".into()),
            ..Default::default()
        };
        ctx.operator_messages
            .write()
            .unwrap()
            .push(crate::runtime_context::OperatorMessage {
                id: "inbound".into(),
                text: "Track groceries".into(),
                conversation_id: "chat".into(),
                said_at: chrono::Utc::now(),
            });
        let tool = TasksTool { pool, bots };
        let args = |value| serde_json::from_value::<Args>(value).unwrap();
        let mut create = json!({"action":"create","mode":"tracking","objective_key":"groceries","text":"Buy fruit"});
        create["files"] = json!(["private.md"]);
        assert!(tool.call(&ctx, args(create.clone())).await.is_err());
        create.as_object_mut().unwrap().remove("files");
        let item = tool.call(&ctx, args(create)).await.unwrap();
        assert_eq!(item["mode"], "tracking");
        assert!(item["bot_id"].is_null());
        assert!(item.get("reply_owner").is_none());
        let list = tool
            .call(&ctx, args(json!({"action":"list","mode":"tracking"})))
            .await
            .unwrap();
        assert_eq!(list[0], item);
        let next = tool
            .call(
                &ctx,
                args(json!({"action":"list","mode":"tracking","offset":1})),
            )
            .await
            .unwrap();
        assert_eq!(next, json!([]));
        assert!(tool
            .call(&ctx, args(json!({"action":"list","offset":-1})))
            .await
            .is_err());
        let completed = tool.call(&ctx,args(json!({"action":"mark_done","task_id":item["task_id"],"revision":item["revision"]}))).await.unwrap();
        assert_eq!(completed["status"], "done");
        assert!(TaskStore::new(tool.pool).ready().await.unwrap().is_empty());
    }

    #[test]
    fn tracking_only_execution_transfers_chat_delivery() {
        assert!(starts_work("tasks", &json!({"action":"create"})));
        assert!(starts_work("tasks", &json!({"action":"activate"})));
        assert!(!starts_work(
            "tasks",
            &json!({"action":"create","mode":"tracking"})
        ));
        assert!(!starts_work("tasks", &json!({"action":"mark_done"})));
        assert!(!starts_work("other", &json!({"action":"activate"})));
    }
}
