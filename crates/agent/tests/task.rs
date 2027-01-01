mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{MockModel, text_chunk};
use rushdino_agent::{
    react_loop::ToolExecutor,
    task::{NewTask, Task, TaskPriority, TaskQuery, TaskStatus, TaskStore, TaskUpdate, match_peer},
    team::{BotInfo, BotPermission, BotUpdate, NewBot, TeamRuntime},
    tool_registry::ToolRegistry,
    tools::TaskTool,
};
use rushdino_common::{AppError, Result, models::ToolCall};
use serde_json::{Value, json};

#[derive(Default)]
struct PermissionRuntime {
    bots: Mutex<Vec<BotInfo>>,
}

impl PermissionRuntime {
    fn with_bots(bots: Vec<BotInfo>) -> Arc<Self> {
        Arc::new(Self {
            bots: Mutex::new(bots),
        })
    }
}

#[async_trait]
impl TeamRuntime for PermissionRuntime {
    async fn list_bots(&self) -> Result<Vec<BotInfo>> {
        Ok(self.bots.lock().unwrap().clone())
    }

    async fn create_bot(&self, bot: NewBot) -> Result<BotInfo> {
        let info = BotInfo {
            id: bot.id.unwrap_or_else(|| bot.name.to_lowercase()),
            name: bot.name,
            instructions: bot.instructions,
            permissions: bot.permissions,
            is_default: false,
        };
        self.bots.lock().unwrap().push(info.clone());
        Ok(info)
    }

    async fn update_bot(&self, _update: BotUpdate) -> Result<BotInfo> {
        Err(AppError::Agent("unused".into()))
    }

    async fn delete_bot(&self, _bot_id: &str) -> Result<()> {
        Err(AppError::Agent("unused".into()))
    }
}

fn task_call(args: Value) -> ToolCall {
    ToolCall {
        id: "t1".into(),
        name: "task".into(),
        arguments: args,
    }
}

#[tokio::test]
async fn task_store_atomic_claim_priority_order_and_stale_reset() {
    let store = TaskStore::connect("sqlite::memory:").await.unwrap();

    let low = store
        .create(NewTask {
            title: "Tidy docs".into(),
            scope: "Update README links".into(),
            acceptance_criteria: "No broken links".into(),
            tags: vec!["docs".into()],
            priority: TaskPriority::Low,
            created_by: "main".into(),
            assigned_to: None,
            depends_on: vec![],
            resources: vec![],
        })
        .await
        .unwrap();

    let high = store
        .create(NewTask {
            title: "Fix SQLite lock".into(),
            scope: "Audit connection pool busy timeout".into(),
            acceptance_criteria: "Zero busy errors under concurrency test".into(),
            tags: vec!["rust".into(), "backend".into()],
            priority: TaskPriority::High,
            created_by: "pm".into(),
            assigned_to: None,
            depends_on: vec![],
            resources: vec![],
        })
        .await
        .unwrap();

    // High-priority tasks surface ahead of lower priority ones.
    let open = store.open_tasks().await.unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].id, high.id);
    assert_eq!(open[1].id, low.id);

    // Atomic claim succeeds once and rejects a competing peer.
    let claimed = store
        .claim(&high.id, "backend", "task:sess-1")
        .await
        .unwrap()
        .expect("first peer claims open task");
    assert_eq!(claimed.status, TaskStatus::InProgress);
    assert_eq!(claimed.assigned_to.as_deref(), Some("backend"));
    assert_eq!(claimed.session_id.as_deref(), Some("task:sess-1"));
    assert!(
        store
            .claim(&high.id, "qa", "task:sess-2")
            .await
            .unwrap()
            .is_none()
    );

    // Unclean restart resets in_progress tasks back to open so they can be resumed.
    assert_eq!(store.reset_stale_in_progress().await.unwrap(), 1);
    let reopened = store.get(&high.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, TaskStatus::Open);

    // Re-claim and complete.
    let reclaimed = store
        .claim(&high.id, "backend", "task:sess-3")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.status, TaskStatus::InProgress);
    let done = store
        .complete(&high.id, "backend", "Busy timeout raised and tested.")
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Done);
    assert_eq!(
        done.result.as_deref(),
        Some("Busy timeout raised and tested.")
    );
    assert!(done.completed_at.is_some());

    // Filter queries work cleanly.
    let done_list = store
        .list(TaskQuery {
            status: Some(TaskStatus::Done),
            ..TaskQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(done_list.len(), 1);
    assert_eq!(done_list[0].id, high.id);
}

#[tokio::test]
async fn task_tool_enforces_granular_permissions_and_allows_peer_claiming() {
    let store = TaskStore::connect("sqlite::memory:").await.unwrap();
    let runtime = PermissionRuntime::with_bots(vec![
        BotInfo {
            id: "pm".into(),
            name: "PM".into(),
            instructions: "Plans and assigns tasks".into(),
            permissions: vec![
                BotPermission::TasksCreate,
                BotPermission::TasksAssign,
                BotPermission::TasksCancel,
            ],
            is_default: false,
        },
        BotInfo {
            id: "qa".into(),
            name: "QA".into(),
            instructions: "Finds bugs".into(),
            permissions: vec![BotPermission::TasksCreate],
            is_default: false,
        },
        BotInfo {
            id: "backend".into(),
            name: "Backend".into(),
            instructions: "Writes Rust".into(),
            permissions: vec![],
            is_default: false,
        },
    ]);

    let mut backend_reg = ToolRegistry::new();
    backend_reg.register(Arc::new(
        TaskTool::new(store.clone(), "backend").with_team(runtime.clone()),
    ));

    // Backend lacks tasks:create -> recoverable permission error.
    let denied = backend_reg
        .execute(&task_call(json!({
            "action": "create",
            "title": "New feature",
            "scope": "Build something"
        })))
        .await;
    assert!(denied.is_error);
    assert!(denied.content.contains("tasks:create"));

    // QA has tasks:create (can open self-pick tasks) but lacks tasks:assign.
    let mut qa_reg = ToolRegistry::new();
    qa_reg.register(Arc::new(
        TaskTool::new(store.clone(), "qa").with_team(runtime.clone()),
    ));

    let assign_denied = qa_reg
        .execute(&task_call(json!({
            "action": "create",
            "title": "Fix crash",
            "scope": "Null deref in parser",
            "assigned_to": "backend"
        })))
        .await;
    assert!(assign_denied.is_error);
    assert!(assign_denied.content.contains("tasks:assign"));

    let created = qa_reg
        .execute(&task_call(json!({
            "action": "create",
            "title": "Fix crash",
            "scope": "Null deref in parser when input is empty",
            "acceptance_criteria": "Unit test passes on empty input",
            "tags": ["rust"]
        })))
        .await;
    assert!(!created.is_error, "{}", created.content);

    let open = store.open_tasks().await.unwrap();
    assert_eq!(open.len(), 1);
    let task_id = open[0].id.clone();

    // Backend (even with empty permissions) can claim and complete open tasks.
    let claimed = backend_reg
        .execute(&task_call(json!({
            "action": "claim",
            "id": task_id
        })))
        .await;
    assert!(!claimed.is_error, "{}", claimed.content);

    let completed = backend_reg
        .execute(&task_call(json!({
            "action": "complete",
            "id": task_id,
            "result": "Guarded empty input and added test."
        })))
        .await;
    assert!(!completed.is_error, "{}", completed.content);

    // QA lacks tasks:cancel, whereas PM has tasks:cancel and tasks:assign.
    let mut pm_reg = ToolRegistry::new();
    pm_reg.register(Arc::new(
        TaskTool::new(store.clone(), "pm").with_team(runtime.clone()),
    ));
    let pm_task = pm_reg
        .execute(&task_call(json!({
            "action": "create",
            "title": "Refactor cache",
            "scope": "Simplify eviction policy",
            "assigned_to": "backend"
        })))
        .await;
    assert!(!pm_task.is_error, "{}", pm_task.content);
    let pm_open = store.open_tasks().await.unwrap();
    assert_eq!(pm_open.len(), 1);
    assert_eq!(pm_open[0].assigned_to.as_deref(), Some("backend"));

    let qa_cancel = qa_reg
        .execute(&task_call(json!({
            "action": "cancel",
            "id": pm_open[0].id
        })))
        .await;
    assert!(qa_cancel.is_error);
    assert!(qa_cancel.content.contains("tasks:cancel"));

    let pm_cancel = pm_reg
        .execute(&task_call(json!({
            "action": "cancel",
            "id": pm_open[0].id
        })))
        .await;
    assert!(!pm_cancel.is_error, "{}", pm_cancel.content);
    assert_eq!(
        store.get(&pm_open[0].id).await.unwrap().unwrap().status,
        TaskStatus::Cancelled
    );
}

#[tokio::test]
async fn match_peer_picks_matching_specialist_and_returns_none_when_unfit() {
    let store = TaskStore::connect("sqlite::memory:").await.unwrap();
    let task = store
        .create(NewTask {
            title: "Build SQLite migration".into(),
            scope: "Add indexes for tasks table in Rust".into(),
            acceptance_criteria: "Migration passes".into(),
            tags: vec!["rust".into(), "sqlite".into()],
            priority: TaskPriority::Normal,
            created_by: "pm".into(),
            assigned_to: None,
            depends_on: vec![],
            resources: vec![],
        })
        .await
        .unwrap();

    let candidates = vec![
        BotInfo {
            id: "designer".into(),
            name: "Designer".into(),
            instructions: "Creates UI mockups and CSS".into(),
            permissions: vec![],
            is_default: false,
        },
        BotInfo {
            id: "backend".into(),
            name: "Backend".into(),
            instructions: "Writes Rust services and SQLite schemas".into(),
            permissions: vec![],
            is_default: false,
        },
    ];

    let (model, seen) = MockModel::new(vec![
        text_chunk(r#"{"bot_id": "backend", "reason": "Rust and SQLite specialist"}"#),
        text_chunk(r#"{"bot_id": null, "reason": "No matching specialist"}"#),
    ]);

    let chosen = match_peer(&model, &task, &candidates, None).await.unwrap();
    assert_eq!(chosen.as_deref(), Some("backend"));
    assert_eq!(seen.lock().unwrap().len(), 1);

    let none_chosen = match_peer(&model, &task, &candidates, None).await.unwrap();
    assert!(none_chosen.is_none());

    // Pre-assigned task bypasses LLM completely (0 extra calls).
    let assigned = store
        .update(
            &task.id,
            TaskUpdate {
                assigned_to: Some(Some("designer".into())),
                ..TaskUpdate::default()
            },
        )
        .await
        .unwrap();
    let direct = match_peer(&model, &assigned, &candidates, None)
        .await
        .unwrap();
    assert_eq!(direct.as_deref(), Some("designer"));
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn task_dependencies_gate_readiness_reject_cycles_and_pass_predecessor_results() {
    let store = TaskStore::connect("sqlite::memory:").await.unwrap();

    let step1 = store
        .create(NewTask {
            title: "Add tasks schema".into(),
            scope: "Create migration for tasks table".into(),
            acceptance_criteria: "Migration applies cleanly".into(),
            tags: vec!["sqlite".into()],
            priority: TaskPriority::Normal,
            created_by: "pm".into(),
            assigned_to: None,
            depends_on: vec![],
            resources: vec!["crates/common/migrations/".into()],
        })
        .await
        .unwrap();

    // Nonexistent dependency ID is rejected.
    assert!(
        store
            .create(NewTask {
                title: "Bad dep".into(),
                scope: "Invalid".into(),
                acceptance_criteria: String::new(),
                tags: vec![],
                priority: TaskPriority::Normal,
                created_by: "pm".into(),
                assigned_to: None,
                depends_on: vec!["does-not-exist".into()],
                resources: vec![],
            })
            .await
            .is_err()
    );

    let step2 = store
        .create(NewTask {
            title: "Add /api/tasks routes".into(),
            scope: "Expose REST endpoints over TaskStore".into(),
            acceptance_criteria: "Route tests pass".into(),
            tags: vec!["rust".into()],
            priority: TaskPriority::High,
            created_by: "pm".into(),
            assigned_to: None,
            depends_on: vec![step1.id.clone()],
            resources: vec!["crates/server/src/http/".into()],
        })
        .await
        .unwrap();

    // Self-dependency and 2-node cycles are rejected on update.
    assert!(
        store
            .update(
                &step1.id,
                TaskUpdate {
                    depends_on: Some(vec![step1.id.clone()]),
                    ..TaskUpdate::default()
                }
            )
            .await
            .is_err()
    );
    assert!(
        store
            .update(
                &step1.id,
                TaskUpdate {
                    depends_on: Some(vec![step2.id.clone()]),
                    ..TaskUpdate::default()
                }
            )
            .await
            .is_err()
    );

    // While step1 is still open, only step1 is ready (even though step2 has higher priority).
    let ready_before = store.ready_open_tasks().await.unwrap();
    assert_eq!(ready_before.len(), 1);
    assert_eq!(ready_before[0].id, step1.id);

    // Complete step1 -> step2 immediately becomes ready and receives step1's result in its prompt.
    store.claim(&step1.id, "backend", "task:s1").await.unwrap();
    store
        .complete(&step1.id, "backend", "Added tasks table with 2 indexes.")
        .await
        .unwrap();

    let ready_after = store.ready_open_tasks().await.unwrap();
    assert_eq!(ready_after.len(), 1);
    assert_eq!(ready_after[0].id, step2.id);

    let deps = store.completed_dependencies(&step2).await.unwrap();
    assert_eq!(deps.len(), 1);
    let prompt = step2.execution_prompt_with_deps(&deps);
    assert!(prompt.contains("Add tasks schema"));
    assert!(prompt.contains("Added tasks table with 2 indexes."));
}

#[test]
fn task_resources_detect_exact_and_prefix_overlaps_without_false_positives() {
    assert!(Task::resources_overlap(
        &["crates/server/src/http/".into()],
        &["crates/server/src/http/router.rs".into()]
    ));
    assert!(Task::resources_overlap(
        &["./crates/server/src/http/router.rs".into()],
        &["crates/server/src/http".into()]
    ));
    assert!(Task::resources_overlap(
        &["design/home".into()],
        &["DESIGN/HOME/".into()]
    ));
    // Similar string prefix without path boundary must NOT collide.
    assert!(!Task::resources_overlap(
        &["crates/server/src/http".into()],
        &["crates/server/src/http2".into()]
    ));
    assert!(!Task::resources_overlap(
        &["crates/server/".into()],
        &["crates/desktop/".into()]
    ));
    assert!(!Task::resources_overlap(&[], &["crates/server/".into()]));
}
