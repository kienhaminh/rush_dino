use super::*;
use crate::caller::TurnAuthority;
use crate::{
    agent_manager::AgentTemplate, runtime_context::ToolExecutionContext, tool_contract::Tool,
};
use rushdino_common::{error::RefusalKind, AppError};
use serde_json::Value;

async fn setup_routines_tool() -> (
    tempfile::TempDir,
    Arc<SqlitePool>,
    Arc<AgentManager>,
    RoutinesTool,
) {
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
                id: id.to_owned(),
                slug: id.to_owned(),
                is_main: false,
                display_name: Some(name.to_owned()),
                description: format!("{name} bot"),
                system_prompt: format!("Work as {name}."),
                rules: None,
                icon: None,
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
            })
            .await
            .unwrap();
    }
    let tool = RoutinesTool::new(pool.clone(), agent_manager.clone());
    (dir, pool, agent_manager, tool)
}

#[tokio::test]
async fn main_bot_creates_updates_lists_runs_and_deletes_routines() {
    let (_dir, _pool, manager, tool) = setup_routines_tool().await;
    let main_ctx = ToolExecutionContext {
        actor_id: manager.resolve("main").unwrap(),
        actor_is_main: true,
        turn: TurnAuthority::Main,
        ..Default::default()
    };

    let created: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main_ctx,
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
    assert_eq!(created["agent_id"], manager.resolve("builder").unwrap());
    assert_eq!(created["enabled"], true);

    let listed: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main_ctx,
                json!({ "action": "list", "agent_id": "builder" }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    let updated: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main_ctx,
                json!({
                    "action": "update",
                    "id": id,
                    "enabled": false
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(updated["enabled"], false);

    let runs: Value = serde_json::from_str(
        &tool
            .execute_with_context(&main_ctx, json!({ "action": "list_runs", "id": id }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(runs["items"].as_array().unwrap().is_empty());

    let deleted: Value = serde_json::from_str(
        &tool
            .execute_with_context(&main_ctx, json!({ "action": "delete", "id": id }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted, json!({ "deleted": true, "id": id }));
}

#[tokio::test]
async fn peer_bots_manage_own_routines_only_and_background_turns_cannot_mutate() {
    let (_dir, _pool, manager, tool) = setup_routines_tool().await;

    // Peer bot creates its own routine.
    let builder_loop: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ToolExecutionContext {
                    actor_id: manager.resolve("builder").unwrap(),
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
    assert_eq!(
        builder_loop["agent_id"],
        manager.resolve("builder").unwrap()
    );
    let builder_loop_id = builder_loop["id"].as_str().unwrap().to_owned();

    // Peer bot cannot create a routine for another bot.
    let cross_create_err = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: manager.resolve("scout").unwrap(),
                ..Default::default()
            },
            json!({
                "action": "create",
                "agent_id": "builder",
                "name": "Sneaky",
                "prompt": "Run",
                "interval_secs": 3600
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
                    actor_id: manager.resolve("scout").unwrap(),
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
                    actor_id: manager.resolve("scout").unwrap(),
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
                actor_id: manager.resolve("main").unwrap(),
                actor_is_main: true,
                turn: TurnAuthority::Background,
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

#[tokio::test]
async fn external_channel_turns_cannot_mutate_routines_and_non_main_turns_are_scoped() {
    let (_dir, pool, manager, tool) = setup_routines_tool().await;
    crate::conversation::ConversationManager::new(pool)
        .create_user_conversation_with_id("conv-desktop", "Test chat", "local", "session")
        .await
        .unwrap();
    let main_operator_ctx = ToolExecutionContext {
        actor_id: manager.resolve("main").unwrap(),
        actor_is_main: true,
        turn: TurnAuthority::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };

    // Seed one routine on main and one on builder in operator chat.
    let main_loop: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main_operator_ctx,
                json!({
                    "action": "create",
                    "name": "Main Digest",
                    "prompt": "Summarize status",
                    "interval_secs": 3600
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    let main_loop_id = main_loop["id"].as_str().unwrap().to_owned();
    assert_eq!(main_loop["origin_chat_id"], "conv-desktop");

    let builder_loop: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main_operator_ctx,
                json!({
                    "action": "create",
                    "agent_id": "builder",
                    "name": "Builder Digest",
                    "prompt": "Check build",
                    "interval_secs": 3600
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    let builder_loop_id = builder_loop["id"].as_str().unwrap().to_owned();

    // Main in an external channel turn cannot create, update, or delete routines (for self or peer),
    // and cannot inspect peer bots' routines.
    for turn in [TurnAuthority::Agent, TurnAuthority::Main] {
        let channel_ctx = ToolExecutionContext {
            actor_id: manager.resolve("main").unwrap(),
            actor_is_main: true,
            turn,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        };
        for payload in [
            json!({
                "action": "create",
                "name": "Sneaky Main Self",
                "prompt": "Run",
                "interval_secs": 3600
            }),
            json!({
                "action": "create",
                "agent_id": "builder",
                "name": "Sneaky Main Peer",
                "prompt": "Run",
                "interval_secs": 3600
            }),
            json!({
                "action": "update",
                "id": main_loop_id,
                "enabled": false
            }),
            json!({
                "action": "update",
                "id": builder_loop_id,
                "enabled": false
            }),
            json!({
                "action": "delete",
                "id": main_loop_id
            }),
            json!({
                "action": "delete",
                "id": builder_loop_id
            }),
        ] {
            let err = tool
                .execute_with_context(&channel_ctx, payload)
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
                "expected Forbidden for channel turn, got: {err}"
            );
        }

        let listed: Value = serde_json::from_str(
            &tool
                .execute_with_context(
                    &channel_ctx,
                    json!({ "action": "list", "agent_id": "builder" }),
                )
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(
            listed["items"][0]["agent_id"],
            manager.resolve("main").unwrap()
        );
    }

    // Main in an inbox turn (TurnAuthority::Agent) without TurnAuthority::Main cannot manage peer routines.
    let main_inbox_ctx = ToolExecutionContext {
        actor_id: manager.resolve("main").unwrap(),
        actor_is_main: true,
        turn: TurnAuthority::Agent,
        conversation_id: Some("inbox-main@conv-1".to_owned()),
        ..Default::default()
    };
    let err = tool
        .execute_with_context(
            &main_inbox_ctx,
            json!({
                "action": "delete",
                "id": builder_loop_id
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        AppError::Refused {
            kind: RefusalKind::Forbidden,
            ..
        }
    ));

    // Peer bot in an external channel turn cannot mutate its own routine either.
    let peer_channel_ctx = ToolExecutionContext {
        actor_id: manager.resolve("builder").unwrap(),
        turn: TurnAuthority::Agent,
        conversation_id: Some("inbox-builder@channel-tg-1".to_owned()),
        ..Default::default()
    };
    let err = tool
        .execute_with_context(
            &peer_channel_ctx,
            json!({
                "action": "update",
                "id": builder_loop_id,
                "enabled": false
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        AppError::Refused {
            kind: RefusalKind::Forbidden,
            ..
        }
    ));
}
