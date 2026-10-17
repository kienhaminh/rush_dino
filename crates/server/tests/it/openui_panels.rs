//! Agent-generated layout uses server snapshots; state and action admission survive restart.
use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

// The mock provider emits the proposal, never the admitted document. This catches
// dispatch accidentally persisting model arguments instead of the tool's result.
#[tokio::test]
async fn generated_panel_restores_snapshot_and_state_and_rejects_stale_actions() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project, _) = h.create_project("Alpha snapshot").await;
    let proposal = json!({"fallbackText":"Your projects.","blocks":[{
        "type":"openui",
        "source":"root = Panel([Text(\"Projects\"), Metrics(\"projects\"), DataTable(\"projects\"), Checklist()])",
        "bindings":[{"name":"projects","kind":"projects","projectId":project}]
    }]});
    let completion = h
        .api
        .turn(
            "desktop",
            &json!({"tool":"message","args":proposal}).to_string(),
        )
        .await;
    let panel = completion["rich_content"]["blocks"][0]["panel"].clone();
    assert_eq!(panel["version"], 1, "{completion}");
    assert_eq!(
        panel["dataBindings"]["projects"]["rows"][0]["label"],
        "Alpha snapshot"
    );
    assert!(completion["content"]
        .as_str()
        .unwrap()
        .contains("Alpha snapshot"));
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

    let h = ToolHarness::start(home.path(), |_| {}).await;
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
