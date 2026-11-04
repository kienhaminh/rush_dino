//! Historical panel snapshots, state, and action admission survive restart.
use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use rushdino_agent::{
    caller::{PermissionPolicy, Turn},
    conversation::ConversationManager,
    project_scope::{self, ProjectScope},
    tool_registry::Tool,
    tools::{
        bash::{with_tool_execution_context, ToolExecutionContext},
        present_message::PresentMessageTool,
    },
};
use rushdino_common::{
    models::{Message, Role},
    RichContent,
};
use serde_json::{json, Value};

async fn start_harness(home: &std::path::Path) -> ToolHarness {
    ToolHarness::start_with_credentials(
        home,
        |config| {
            config.profiles[0].provider_kind = rushdino_common::config::Provider::OpenAI;
            config.profiles[0].auth_method = rushdino_common::config::AuthMethod::ApiKey;
            config.profiles[0].base_url = config.profiles[0]
                .base_url
                .as_ref()
                .map(|base| format!("{base}/v1"));
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".into(),
                rushdino_common::config::ProfileSecrets {
                    api_key: Some("test-key".into()),
                    ..Default::default()
                },
            );
        },
    )
    .await
}

#[tokio::test]
async fn historical_panel_restores_snapshot_and_state_and_rejects_stale_actions() {
    let home = tempfile::tempdir().unwrap();
    let h = start_harness(home.path()).await;
    let (project, _) = h.create_project("Alpha snapshot").await;
    let proposal = json!({"fallbackText":"Your projects.","blocks":[{
        "type":"openui",
        "source":"root = Panel([Text(\"Projects\"), ProjectOverview(\"projects\"), Checklist()])",
        "bindings":[{"name":"projects","kind":"projects","projectId":project}]
    }]});
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        session_id: Some("desktop".into()),
        conversation_id: Some("desktop".into()),
        run_id: None,
        delegation_depth: 0,
        turn: Turn::Agent,
        permission_policy: PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    };
    let tool = PresentMessageTool::with_pool(h.state.pool());
    let output = project_scope::within(
        Some(ProjectScope::Main),
        with_tool_execution_context(context, tool.execute(proposal)),
    )
    .await
    .unwrap();
    let admitted: Value = serde_json::from_str(&output).unwrap();
    let rich: RichContent = serde_json::from_value(admitted["richContent"].clone()).unwrap();
    let panel = admitted["richContent"]["blocks"][0]["panel"].clone();
    assert_eq!(panel["version"], 1, "{admitted}");
    assert_eq!(
        panel["dataBindings"]["projects"]["rows"][0]["label"],
        "Alpha snapshot"
    );
    assert!(rich.fallback_text.contains("Alpha snapshot"));
    let mut historical = Message::new("historical-panel", Role::Assistant, &rich.fallback_text);
    historical.rich_content = Some(rich);
    ConversationManager::new(h.state.pool())
        .save_message("desktop", &historical)
        .await
        .unwrap();
    let history = h.api.get("/api/conversations/desktop").await;
    let message = history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["rich_content"]["blocks"][0]["panel"]["panelId"] == panel["panelId"])
        .expect("admitted panel in history");
    assert_eq!(message["rich_content"]["blocks"][0]["panel"], panel);
    let base = format!(
        "/api/conversations/desktop/messages/{}/panels/{}",
        message["id"].as_str().unwrap(),
        panel["panelId"].as_str().unwrap()
    );
    let initial = h.api.get(&format!("{base}/state")).await;
    assert_eq!(initial["version"], 0);
    let update = json!({"sourceHash":panel["sourceHash"],"expectedVersion":0,
        "values":{"filter":"all","sort":"status","reviewed":true}});
    let saved = h
        .api
        .send(Method::PUT, &format!("{base}/state"), update.clone())
        .await;
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["values"]["reviewed"], true);
    assert_eq!(
        h.api
            .call(Method::PUT, &format!("{base}/state"), Some(update))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let bad_hash = json!({"sourceHash":"stale","expectedVersion":1,"values":saved["values"]});
    assert_eq!(
        h.api
            .call(Method::PUT, &format!("{base}/state"), Some(bad_hash))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let action = json!({"sourceHash":panel["sourceHash"],"actionId":panel["actions"][0]["id"]});
    let opened = h.api.post(&format!("{base}/actions"), action.clone()).await;
    assert_eq!(
        opened,
        json!({"kind":"openEntity","entityType":"project","entityId":project})
    );
    let forged = json!({"sourceHash":panel["sourceHash"],"actionId":"projects:unadmitted"});
    assert_eq!(
        h.api
            .call(Method::POST, &format!("{base}/actions"), Some(forged))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let foreign = base.replace("/desktop/", "/another-conversation/");
    assert_eq!(
        h.api
            .call(Method::GET, &format!("{foreign}/state"), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let message_id = message["id"].as_str().unwrap().to_owned();
    let stored: String = sqlx::query_scalar("SELECT rich_content FROM messages WHERE id=?")
        .bind(&message_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        stored["blocks"][0]["type"], "formatted_text",
        "old servers must still decode the stored fallback"
    );
    h.stop().await;

    let h = start_harness(home.path()).await;
    assert_eq!(h.api.get(&format!("{base}/state")).await, saved);
    sqlx::query("UPDATE projects SET name='Renamed later' WHERE id=?")
        .bind(&project)
        .execute(h.state.pool().as_ref())
        .await
        .unwrap();
    let restored = h.api.get("/api/conversations/desktop").await;
    let restored_panel = &restored["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == message_id)
        .unwrap()["rich_content"]["blocks"][0]["panel"];
    assert_eq!(
        restored_panel, &panel,
        "history keeps the original snapshot"
    );
    // Removing a current target invalidates navigation but not the historical report.
    sqlx::query("DELETE FROM projects WHERE id=?")
        .bind(&project)
        .execute(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(
        h.api
            .call(Method::POST, &format!("{base}/actions"), Some(action))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    write_artifact(
        "openui_panels.json",
        &json!({"panel":panel,"savedState":saved,
        "restoredSnapshot":restored_panel,"acceptedNavigation":opened,"restart":true,
        "rejected":["stale version","stale source","unknown action","foreign conversation","deleted target"]}),
    );
    h.stop().await;
}
