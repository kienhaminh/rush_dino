use super::*;
use crate::{
    agent_manager::AgentTemplate,
    runtime_context::ToolExecutionContext,
    tool_contract::Tool,
};
use serde_json::Value;

async fn setup_routines_tool() -> (tempfile::TempDir, Arc<SqlitePool>, Arc<AgentManager>, RoutinesTool) {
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
    agent_manager.hydrate().await.unwrap();
    for (id, name) in [("builder", "Builder"), ("scout", "Scout")] {
        agent_manager
            .save_bot(&AgentTemplate {
                name: id.to_owned(),
                display_name: Some(name.to_owned()),
                description: format!("{name} bot"),
                system_prompt: format!("Work as {name}."),
                rules: None,
                icon: None,
                tools: None,
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: true,
                claim_tags: None,
                temperament: None,
                space_owner: None,
                space_id: None,
                space_lead: false,
            })
            .await
            .unwrap();
    }
    let tool = RoutinesTool::new(pool.clone(), agent_manager.clone());
    (dir, pool, agent_manager, tool)
}

#[tokio::test]
async fn main_bot_creates_updates_lists_runs_and_deletes_routines() {
    let (_dir, _pool, _manager, tool) = setup_routines_tool().await;

    let created: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ToolExecutionContext {
                    actor_id: "main".to_owned(),
                    ..Default::default()
                },
                json!({
                    "action": "create",
                    "agent_id": "builder",
                    "name": "Nightly Build Check",
                    "prompt": "Verify cargo check",
                    "interval_secs": 3600,
                    "quiet_if_empty": true
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["agentId"], "builder");
    assert_eq!(created["enabled"], true);

    let listed: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "list", "agent_id": "builder" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    let updated: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "update",
                "id": id,
                "enabled": false
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(updated["enabled"], false);

    let runs: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "list_runs", "id": id }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(runs["items"].as_array().unwrap().is_empty());

    let deleted: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "delete", "id": id }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted, json!({ "deleted": true, "id": id }));
}

#[tokio::test]
async fn peer_bots_manage_own_routines_only_and_background_turns_cannot_mutate() {
    let (_dir, _pool, _manager, tool) = setup_routines_tool().await;

    // Peer bot creates its own routine.
    let builder_loop: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ToolExecutionContext {
                    actor_id: "builder".to_owned(),
                    ..Default::default()
                },
                json!({
                    "action": "create",
                    "name": "Builder Watch",
                    "prompt": "Check build queue",
                    "cron_expr": "0 * * * *"
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(builder_loop["agentId"], "builder");
    let builder_loop_id = builder_loop["id"].as_str().unwrap().to_owned();

    // Peer bot cannot create a routine for another bot.
    let cross_create_err = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: "scout".to_owned(),
                ..Default::default()
            },
            json!({
                "action": "create",
                "agent_id": "builder",
                "name": "Sneaky",
                "prompt": "Run",
                "interval_secs": 60
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        cross_create_err,
        AppError::Refused {
            kind: RefusalKind::Forbidden,
            ..
        }
    ));

    // Peer bot list is scoped to itself (even if passing another agent_id).
    let scout_list: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ToolExecutionContext {
                    actor_id: "scout".to_owned(),
                    ..Default::default()
                },
                json!({ "action": "list", "agent_id": "builder" }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(scout_list["items"].as_array().unwrap().is_empty());

    // Peer bot cannot inspect, update, or delete another bot's routine.
    for action in ["get", "update", "delete"] {
        let err = tool
            .execute_with_context(
                &ToolExecutionContext {
                    actor_id: "scout".to_owned(),
                    ..Default::default()
                },
                json!({
                    "action": action,
                    "id": builder_loop_id,
                    "enabled": false
                }),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                AppError::Refused {
                    kind: RefusalKind::Forbidden,
                    ..
                }
            ),
            "{action}: {err}"
        );
    }

    // Background turns cannot mutate routines even as main.
    let bg_err = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: "main".to_owned(),
                turn: Turn::Background,
                ..Default::default()
            },
            json!({
                "action": "delete",
                "id": builder_loop_id
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        bg_err,
        AppError::Refused {
            kind: RefusalKind::Forbidden,
            ..
        }
    ));
}
