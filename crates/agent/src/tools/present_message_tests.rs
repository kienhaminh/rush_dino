use std::sync::Arc;

use rushdino_common::{
    db,
    panel::{PanelDocument, PanelEntityType, MAX_PANEL_ROWS, MAX_PANEL_SOURCE_BYTES},
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;

use super::{PresentMessageResult, PresentMessageTool};
use crate::{
    project_scope::{self, ProjectScope},
    tool_registry::Tool,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

async fn setup() -> (TempDir, Arc<SqlitePool>) {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO operator(singleton,operator_id) VALUES(1,'operator-1')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    for project_id in ["project-a", "project-b", "project-empty"] {
        sqlx::query("INSERT INTO projects(id,name,path,created_at,updated_at) VALUES(?,?, '', '2026-10-16','2026-10-16')")
            .bind(project_id)
            .bind(format!("Project {project_id}"))
            .execute(pool.as_ref())
            .await
            .unwrap();
    }
    (home, pool)
}

async fn insert_task(pool: &SqlitePool, id: &str, project_id: &str, title: &str) {
    insert_task_as(pool, id, project_id, title, "operator-1", "running").await;
}

async fn insert_task_as(
    pool: &SqlitePool,
    id: &str,
    project_id: &str,
    title: &str,
    owner_id: &str,
    state: &str,
) {
    sqlx::query(
        "INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) \
         VALUES(?, ?, ?, 'digest', 0, ?, 'request', '[]', ?, ?, '2026-10-16', '2026-10-16')",
    )
    .bind(id)
    .bind(owner_id)
    .bind(format!("create-{id}"))
    .bind(title)
    .bind(project_id)
    .bind(state)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_workflow(pool: &SqlitePool, id: &str, owner_id: &str, reason: &str, state: &str) {
    sqlx::query(
        "INSERT INTO works(work_id,owner_id,command_id,request,objective,criteria_json,conversation_id,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at,paused_at) \
         VALUES(?,?,?,'request','Workflow', '[]',NULL,'{}','{}','2099-01-01',?,?,1,1,NULL,'2026-10-16','2026-10-16',NULL)",
    )
    .bind(id)
    .bind(owner_id)
    .bind(format!("command-{id}"))
    .bind(state)
    .bind(reason)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO project_workflows(project_id,work_id,created_at) VALUES('project-a',?,'2026-10-16')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_project_conversation(pool: &SqlitePool, id: &str, project_id: &str, source: &str) {
    sqlx::query(
        "INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at,project_id) \
         VALUES(?,'Panel test','user','local',?,'2026-10-16','2026-10-16',?)",
    )
    .bind(id)
    .bind(source)
    .bind(project_id)
    .execute(pool)
    .await
    .unwrap();
}

fn context(conversation_id: &str, actor_id: &str, delegation_depth: u8) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor_id.to_owned(),
        session_id: Some(conversation_id.to_owned()),
        conversation_id: Some(conversation_id.to_owned()),
        run_id: None,
        delegation_depth,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn execute_in_scope(
    tool: &PresentMessageTool,
    args: Value,
    context: Option<ToolExecutionContext>,
    scope: Option<ProjectScope>,
) -> rushdino_common::Result<String> {
    project_scope::within(scope, async {
        match context {
            Some(context) => with_tool_execution_context(context, tool.execute(args)).await,
            None => tool.execute(args).await,
        }
    })
    .await
}

fn panel_args(source: &str, bindings: Value) -> Value {
    json!({
        "fallbackText": "Current project state",
        "blocks": [{
            "type": "openui",
            "source": source,
            "bindings": bindings
        }]
    })
}

fn decoded_panel(output: &str) -> PanelDocument {
    let result = PresentMessageResult::decode(output)
        .unwrap()
        .expect("message tool returns a presentation envelope");
    match result.rich_content.blocks.into_iter().next().unwrap() {
        rushdino_common::RichContentBlock::Openui { panel } => panel,
        block => panic!("expected OpenUI block, got {block:?}"),
    }
}

#[tokio::test]
async fn binds_only_scoped_rows_and_generates_row_actions() {
    let (_home, pool) = setup().await;
    insert_task(pool.as_ref(), "task-a", "project-a", "Alpha").await;
    insert_task_as(
        pool.as_ref(),
        "task-completed",
        "project-a",
        "Done",
        "operator-1",
        "completed",
    )
    .await;
    insert_task_as(
        pool.as_ref(),
        "task-other-owner",
        "project-a",
        "Private",
        "another-operator",
        "running",
    )
    .await;
    insert_task(pool.as_ref(), "task-b", "project-b", "Beta").await;
    insert_task(pool.as_ref(), "task-deleted", "project-a", "Deleted").await;
    sqlx::query("UPDATE tasks SET deleted_at='2026-10-17' WHERE task_id='task-deleted'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let tool = PresentMessageTool::with_pool(pool.clone());
    let args = panel_args(
        "root = Panel([Text(\"Tasks\"), DataTable(\"tasks\")])",
        json!([{"name":"tasks","kind":"tasks","projectId":"project-a"}]),
    );
    let output = execute_in_scope(
        &tool,
        args,
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await
    .unwrap();

    let panel = decoded_panel(&output);
    assert_eq!(panel.version, 1);
    assert_eq!(panel.library_id, "rushdino");
    assert_eq!(panel.scope_project_id, None);
    assert_eq!(
        panel.data_bindings["tasks"].entity_type,
        PanelEntityType::Task
    );
    assert_eq!(panel.data_bindings["tasks"].rows[0].id, "task-a");
    assert_eq!(panel.data_bindings["tasks"].rows[0].label, "Alpha");
    assert_eq!(panel.data_bindings["tasks"].rows.len(), 2);
    assert_eq!(panel.data_bindings["tasks"].counts.len(), 2);
    assert_eq!(panel.data_bindings["tasks"].counts[0].label, "completed");
    assert_eq!(panel.data_bindings["tasks"].counts[0].value, 1);
    assert_eq!(panel.data_bindings["tasks"].counts[1].label, "running");
    assert_eq!(panel.data_bindings["tasks"].counts[1].value, 1);
    assert_eq!(panel.actions[0].id, "tasks:task-a");
    assert_eq!(panel.actions[0].entity_id, "task-a");
    assert!(panel.fallback_text.contains("Alpha (running)"));
    panel.validate().unwrap();

    let empty_output = execute_in_scope(
        &tool,
        panel_args(
            "root = Panel([Metrics(\"tasks\"), BarChart(\"tasks\")])",
            json!([{"name":"tasks","kind":"tasks","projectId":"project-empty"}]),
        ),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await
    .unwrap();
    let empty_panel = decoded_panel(&empty_output);
    assert!(empty_panel.data_bindings["tasks"].rows.is_empty());
    assert_eq!(
        empty_panel.data_bindings["tasks"].counts[0].label,
        "No items"
    );
    assert_eq!(empty_panel.data_bindings["tasks"].counts[0].value, 0);
}

#[tokio::test]
async fn workflow_snapshots_use_operator_owner_and_hide_deleted_work() {
    let (_home, pool) = setup().await;
    insert_workflow(
        pool.as_ref(),
        "workflow-local",
        "operator-1",
        "admitted",
        "queued",
    )
    .await;
    insert_workflow(
        pool.as_ref(),
        "workflow-foreign",
        "another-operator",
        "admitted",
        "queued",
    )
    .await;
    insert_workflow(
        pool.as_ref(),
        "workflow-deleted",
        "operator-1",
        "deleted",
        "queued",
    )
    .await;
    sqlx::query("INSERT INTO project_workflows(project_id,work_id,created_at) VALUES('project-b','workflow-local','2026-10-16')")
        .execute(pool.as_ref()).await.unwrap();
    let tool = PresentMessageTool::with_pool(pool);
    let output = execute_in_scope(
        &tool,
        panel_args(
            "root = Panel([Metrics(\"workflows\"), DataTable(\"workflows\")])",
            json!([{"name":"workflows","kind":"workflows"}]),
        ),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await
    .unwrap();

    let panel = decoded_panel(&output);
    let binding = &panel.data_bindings["workflows"];
    assert_eq!(binding.rows.len(), 1);
    assert_eq!(binding.rows[0].id, "workflow-local");
    assert_eq!(binding.rows[0].status, "queued");
    assert_eq!(binding.counts[0].label, "queued");
    assert_eq!(binding.counts[0].value, 1);
    assert_eq!(panel.actions.len(), 1);
    assert_eq!(panel.actions[0].entity_id, "workflow-local");
}

#[tokio::test]
async fn rejects_forged_panel_authority_fields() {
    let (_home, pool) = setup().await;
    let tool = PresentMessageTool::with_pool(pool);
    let mut args = panel_args("root = Panel([Text(\"Tasks\")])", json!([]));
    args["blocks"][0]["panelId"] = json!("forged");

    let result = execute_in_scope(
        &tool,
        args,
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn rejects_cross_project_refs_and_non_local_conversations() {
    let (_home, pool) = setup().await;
    insert_project_conversation(pool.as_ref(), "project-chat", "project-a", "desktop").await;
    insert_project_conversation(pool.as_ref(), "telegram-chat", "project-a", "telegram").await;
    let tool = PresentMessageTool::with_pool(pool);

    let cross_project = execute_in_scope(
        &tool,
        panel_args(
            "root = Panel([DataTable(\"tasks\")])",
            json!([{"name":"tasks","kind":"tasks","projectId":"project-b"}]),
        ),
        Some(context("project-chat", "main", 0)),
        Some(ProjectScope::Project("project-a".to_owned())),
    )
    .await;
    assert!(cross_project.is_err());

    let external = execute_in_scope(
        &tool,
        panel_args("root = Panel([Text(\"Private\")])", json!([])),
        Some(context("telegram-chat", "main", 0)),
        Some(ProjectScope::Project("project-a".to_owned())),
    )
    .await;
    assert!(external.is_err());

    let delegated = execute_in_scope(
        &tool,
        panel_args("root = Panel([Text(\"Delegated\")])", json!([])),
        Some(context("desktop", "worker", 1)),
        Some(ProjectScope::Main),
    )
    .await;
    assert!(delegated.is_err());
}

#[tokio::test]
async fn rejects_missing_tool_context_or_project_scope() {
    let (_home, pool) = setup().await;
    let tool = PresentMessageTool::with_pool(pool);
    let args = panel_args("root = Panel([Text(\"Tasks\")])", json!([]));

    assert!(
        execute_in_scope(&tool, args.clone(), None, Some(ProjectScope::Main))
            .await
            .is_err()
    );
    assert!(
        execute_in_scope(&tool, args, Some(context("desktop", "main", 0)), None,)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn enforces_source_and_total_row_limits() {
    let (_home, pool) = setup().await;
    let tool = PresentMessageTool::with_pool(pool.clone());
    let oversized = execute_in_scope(
        &tool,
        panel_args(&"x".repeat(MAX_PANEL_SOURCE_BYTES + 1), json!([])),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await;
    assert!(oversized.is_err());

    for index in 0..MAX_PANEL_ROWS + 5 {
        insert_task(
            pool.as_ref(),
            &format!("task-{index:03}"),
            "project-a",
            "Work item",
        )
        .await;
    }
    let output = execute_in_scope(
        &tool,
        panel_args(
            "root = Panel([DataTable(\"tasks\")])",
            json!([{"name":"tasks","kind":"tasks","projectId":"project-a"}]),
        ),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await
    .unwrap();
    let panel = decoded_panel(&output);
    assert_eq!(panel.data_bindings["tasks"].rows.len(), MAX_PANEL_ROWS);
    assert_eq!(panel.data_bindings["tasks"].counts[0].value, MAX_PANEL_ROWS);
    assert_eq!(panel.actions.len(), MAX_PANEL_ROWS);
}

#[tokio::test]
async fn rejects_document_that_exceeds_byte_limit() {
    let (_home, pool) = setup().await;
    for index in 0..MAX_PANEL_ROWS {
        insert_task(
            pool.as_ref(),
            &format!("task-{index:03}"),
            "project-a",
            &"x".repeat(512),
        )
        .await;
    }
    let tool = PresentMessageTool::with_pool(pool);
    let result = execute_in_scope(
        &tool,
        panel_args(
            &"x".repeat(MAX_PANEL_SOURCE_BYTES),
            json!([{"name":"tasks","kind":"tasks","projectId":"project-a"}]),
        ),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await;
    assert!(result.is_err());
}

#[test]
fn schema_and_description_steer_toward_templates() {
    let tool = PresentMessageTool::new();
    let parameters = tool.parameters().to_string();
    assert!(
        parameters.contains(r#"TaskOverview(\"tasks\")"#),
        "{parameters}"
    );
    assert!(parameters.contains("or a template"), "{parameters}");
    let description = tool.description();
    for template in [
        "TaskOverview(dataRef)",
        "ProjectOverview(dataRef)",
        "WorkflowStatus(dataRef)",
        "ReviewList(dataRef)",
    ] {
        assert!(description.contains(template), "{template}");
    }
    assert!(description.contains("Only when no template fits"));
}

#[tokio::test]
async fn template_source_resolves_its_binding() {
    let (_dir, pool) = setup().await;
    insert_task(pool.as_ref(), "task-a", "project-a", "Alpha").await;
    let tool = PresentMessageTool::with_pool(pool.clone());
    let source = "root = Panel([Text(\"Sprint\"), TaskOverview(\"tasks\")])";
    let output = execute_in_scope(
        &tool,
        panel_args(
            source,
            json!([{"name":"tasks","kind":"tasks","projectId":"project-a"}]),
        ),
        Some(context("desktop", "main", 0)),
        Some(ProjectScope::Main),
    )
    .await
    .unwrap();

    let panel = decoded_panel(&output);
    assert_eq!(panel.source, source);
    assert_eq!(panel.data_bindings["tasks"].rows[0].id, "task-a");
    panel.validate().unwrap();
}
