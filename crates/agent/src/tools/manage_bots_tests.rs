use std::sync::Arc;

use rushdino_common::AppError;
use serde_json::{json, Value};

use super::*;
use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::AgentMessageStore,
    caller::TurnAuthority,
    runtime_context::ToolExecutionContext,
    team_ops::BotAdmin,
    tool_contract::Tool,
};

async fn setup() -> (tempfile::TempDir, Arc<AgentManager>, ManageBotsTool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    manager.hydrate().await.unwrap();
    manager
        .save_bot(&crate::agent_manager::default_main_template())
        .await
        .unwrap();
    let skills = Arc::new(crate::skill_manager::SkillManager::new(
        dir.path().join("skills"),
    ));
    let skill_dir = dir.path().join("skills/writing");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: writing\ndescription: Writing helper\n---\nWrite well.\n",
    )
    .unwrap();
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let provider =
        rushdino_providers::Provider::OpenAI(rushdino_providers::OpenAIHybridProvider::new(
            "https://api.openai.com/v1".into(),
            "gpt-6.1-terra".into(),
            rushdino_providers::types::OpenAIAuth::Codex {
                access_token: "test".into(),
            },
        ));
    let tool = ManageBotsTool::new(
        BotAdmin::new(pool, store, manager.clone())
            .with_capabilities(skills, Some(Arc::new(provider))),
    );
    (dir, manager, tool)
}

fn main_operator_turn() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        turn: TurnAuthority::Main,
        desktop_turn: true,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    }
}

#[tokio::test]
async fn main_updates_bot_display_name_preserving_all_other_fields() {
    let (_dir, manager, tool) = setup().await;

    manager
        .save_bot(&AgentTemplate {
            id: "paper-raptor".to_owned(),
            slug: "paper-raptor".to_owned(),
            is_main: false,
            display_name: Some("Paper Raptor".to_owned()),
            team_role: None,
            description: "Writes drafts".to_owned(),
            system_prompt: "You are Paper Raptor.\n\nKeep prose crisp.".to_owned(),
            icon: Some("🪶".to_owned()),
            skills: Some("writing".to_owned()),
            color: Some("#2563eb".to_owned()),
            avatar: Some(crate::agent_manager::BotAvatarSpec {
                shape: "pebble".to_owned(),
                expression: "curious".to_owned(),
                color: "blue".to_owned(),
            }),
            profile_id: Some("openai-main".to_owned()),
            model: Some("gpt-5.4".to_owned()),
            model_tier: Some("deep".to_owned()),
            effort: Some(rushdino_providers::types::ThinkingLevel::High),
            inbox_enabled: false,
            temperament: Some("diligent".to_owned()),
        })
        .await
        .unwrap();

    let main_ctx = main_operator_turn();

    let updated_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "update",
                "agent_id": "paper-raptor",
                "display_name": "Linh",
                "team_role": "Writer"
            }),
        )
        .await
        .unwrap();
    let updated: Value = serde_json::from_str(&updated_raw).unwrap();
    assert_eq!(updated["id"], manager.resolve("paper-raptor").unwrap());
    assert_eq!(updated["slug"], "paper-raptor");
    assert_eq!(updated["display_name"], "Linh");
    assert_eq!(updated["team_role"], "Writer");

    let saved = manager.get("paper-raptor").unwrap();
    assert_eq!(saved.display_name.as_deref(), Some("Linh"));
    assert_eq!(saved.team_role.as_deref(), Some("Writer"));
    assert_eq!(saved.description, "Writes drafts");
    assert_eq!(saved.system_prompt, "Keep prose crisp.");
    let instructions = crate::system_prompt::bot_prompt(&saved);
    assert!(instructions.starts_with("# Identity\n\nYou are Linh."));
    assert!(!instructions.contains("Paper Raptor"));
    assert_eq!(instructions.matches("Keep prose crisp.").count(), 1);
    assert_eq!(saved.icon.as_deref(), Some("🪶"));
    assert_eq!(saved.skills.as_deref(), Some("writing"));
    assert_eq!(saved.color.as_deref(), Some("#2563eb"));
    assert_eq!(
        saved.avatar,
        Some(crate::agent_manager::BotAvatarSpec {
            shape: "pebble".to_owned(),
            expression: "curious".to_owned(),
            color: "blue".to_owned(),
        })
    );
    assert_eq!(saved.profile_id.as_deref(), Some("openai-main"));
    assert_eq!(saved.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(saved.model_tier.as_deref(), Some("deep"));
    assert_eq!(
        saved.effort,
        Some(rushdino_providers::types::ThinkingLevel::High)
    );
    assert!(!saved.inbox_enabled);
    assert_eq!(saved.temperament.as_deref(), Some("diligent"));
}

#[tokio::test]
async fn main_creates_agent_validates_capabilities_and_rejects_missing_or_duplicate() {
    let (_dir, manager, tool) = setup().await;
    let main_ctx = main_operator_turn();

    // Create succeeds for Main.
    let created_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create",
                "slug": "minh-researcher",
                "display_name": "Minh",
                "team_role": "Tech Researcher",
                "description": "Researches systems",
                "skills": "writing"
            }),
        )
        .await
        .unwrap();
    let created: Value = serde_json::from_str(&created_raw).unwrap();
    assert_eq!(created["slug"], "minh-researcher");
    assert_eq!(created["id"], manager.resolve("minh-researcher").unwrap());
    assert_eq!(created["display_name"], "Minh");
    assert_eq!(created["team_role"], "Tech Researcher");
    let saved = manager.get("minh-researcher").unwrap();
    assert_eq!(saved.model, None);
    assert_eq!(saved.model_tier, None);

    // A duplicate id on create is refused with Conflict.
    let dup_err = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create",
                "agent_id": "minh-researcher",
                "display_name": "Duplicate",
                "team_role": "Analyst"
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(dup_err, AppError::Conflict(_)), "{dup_err}");

    // Unknown skill is rejected.
    let cap_err = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create",
                "agent_id": "bad-bot",
                "display_name": "Bad",
                "team_role": "Tester",
                "skills": "missing-skill"
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(cap_err, AppError::Validation(_)), "{cap_err}");
    assert!(manager.get("bad-bot").is_none());

    // A missing bot on update is refused with NotFound and never creates.
    let missing_err = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "update",
                "agent_id": "ghost-bot",
                "display_name": "Ghost"
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(missing_err, AppError::NotFound(_)),
        "{missing_err}"
    );
    assert!(manager.get("ghost-bot").is_none());
}

#[tokio::test]
async fn administration_refuses_peer_channel_and_background_callers() {
    let (_dir, manager, tool) = setup().await;
    manager
        .save_bot(&AgentTemplate {
            id: "scout".to_owned(),
            slug: "scout".to_owned(),
            is_main: false,
            display_name: Some("Scout".to_owned()),
            team_role: None,
            description: "Scouts".to_owned(),
            system_prompt: "You are Scout.".to_owned(),
            icon: None,
            skills: None,
            color: None,
            avatar: None,
            profile_id: None,
            model: None,
            model_tier: None,
            effort: None,
            inbox_enabled: true,
            temperament: None,
        })
        .await
        .unwrap();

    let disallowed = [
        ToolExecutionContext {
            action_request: Some("> Create a new bot".into()),
            ..main_operator_turn()
        },
        ToolExecutionContext {
            telegram_card_dm_id: Some("dm".into()),
            ..main_operator_turn()
        },
        ToolExecutionContext {
            channel_receipt_id: Some("receipt".into()),
            ..main_operator_turn()
        },
        ToolExecutionContext {
            actor_id: "scout".to_owned(),
            turn: TurnAuthority::Agent,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Agent,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Main,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Background,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Main,
            delegation_depth: 1,
            ..Default::default()
        },
    ];

    for ctx in disallowed {
        // Non-operator internal turns may read the public roster, never mutate bots.
        for payload in [
            json!({"action":"delete","bot_ids":["scout"]}),
            json!({"action":"resume","bot_id":"scout"}),
            json!({
                "action": "create",
                "bot_id": "new-bot",
                "display_name": "New",
                "team_role": "Helper"
            }),
            json!({
                "action": "update",
                "bot_id": "scout",
                "display_name": "Hijacked"
            }),
        ] {
            let err = tool.execute_with_context(&ctx, payload).await.unwrap_err();
            assert!(
                matches!(
                    err,
                    AppError::Refused {
                        kind: rushdino_common::error::RefusalKind::Forbidden,
                        ..
                    }
                ),
                "expected Forbidden for {ctx:?}, got {err}"
            );
        }
    }
    assert_eq!(
        manager.get("scout").unwrap().display_name.as_deref(),
        Some("Scout")
    );
    assert!(manager.get("new-bot").is_none());
}

#[tokio::test]
async fn only_direct_operator_chats_are_offered_the_tool() {
    let (_dir, _manager, tool) = setup().await;
    assert!(Tool::offered(&tool, &main_operator_turn()));
    // External channels and background turns never see `manage_bots`.
    for ctx in [
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Main,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Background,
            ..Default::default()
        },
    ] {
        assert!(!Tool::offered(&tool, &ctx), "{ctx:?}");
    }
    // Non-operator internal turns receive only the read-only roster variant (never mutations).
    for ctx in [
        ToolExecutionContext {
            actor_id: "scout".to_owned(),
            turn: TurnAuthority::Agent,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            actor_is_main: true,
            turn: TurnAuthority::Main,
            delegation_depth: 1,
            ..Default::default()
        },
    ] {
        assert!(Tool::offered(&tool, &ctx), "{ctx:?}");
    }
}

#[tokio::test]
async fn direct_peers_cannot_reuse_admin_calls_or_act_on_relayed_requests() {
    let (_dir, manager, tool) = setup().await;
    let home = ToolExecutionContext {
        actor_id: "pm".into(),
        turn: TurnAuthority::Agent,
        desktop_turn: true,
        operator_chat_id: Some("desktop-peer:pm".into()),
        action_request: Some("Create a writer".into()),
        ..Default::default()
    };
    let dm = "telegram-dm:pm:123:456";
    let paired = ToolExecutionContext {
        desktop_turn: false,
        operator_chat_id: Some(dm.into()),
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: None,
            conversation_id: dm.into(),
        }),
        ..home.clone()
    };
    {
        let ctx = &home;
        assert!(Tool::offered(&tool, ctx));
        for action in ["delete", "get", "update", "resume"] {
            let result = tool
                .execute_with_context(ctx, json!({"action":action, "agent_id":"main"}))
                .await;
            assert!(
                matches!(result, Err(AppError::Refused { .. })),
                "{action}: {result:?}"
            );
        }
        for extra in [json!({}), json!({"profile_id":"private"})] {
            let mut args = json!({"action":"create","agent_id":"writer","display_name":"Writer","team_role":"Copywriter"});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(matches!(
                tool.execute_with_context(ctx, args).await,
                Err(AppError::Refused { .. })
            ));
        }
    }
    for ctx in [
        paired.clone(),
        ToolExecutionContext {
            desktop_turn: true,
            ..paired.clone()
        },
        ToolExecutionContext {
            desktop_turn: false,
            ..main_operator_turn()
        },
        ToolExecutionContext {
            operator_chat_id: Some("telegram-dm:main:123:456".into()),
            ..main_operator_turn()
        },
        ToolExecutionContext {
            hop_count: 1,
            ..home.clone()
        },
        ToolExecutionContext {
            desktop_turn: false,
            ..home.clone()
        },
        ToolExecutionContext {
            operator_chat_id: Some("desktop-peer:dev".into()),
            ..home.clone()
        },
        ToolExecutionContext {
            action_request: Some("> Create a writer".into()),
            ..paired.clone()
        },
        ToolExecutionContext {
            telegram_card_dm_id: Some(dm.into()),
            ..paired
        },
        ToolExecutionContext {
            delegation_depth: 1,
            ..home
        },
    ] {
        for action in ["create", "update", "delete"] {
            let payload = if action == "create" {
                json!({"action":action,"bot_id":"writer","display_name":"Writer","team_role":"Copywriter"})
            } else {
                json!({"action":action,"bot_id":"writer"})
            };
            let result = tool.execute_with_context(&ctx, payload).await;
            assert!(
                matches!(result, Err(AppError::Refused { .. })),
                "{action}: {result:?}"
            );
        }
    }
    assert!(manager.get("writer").is_none());
}

#[tokio::test]
async fn desktop_peer_can_inspect_other_peers_but_cannot_bypass_protections() {
    let (_dir, manager, tool) = setup().await;
    for id in ["pm", "dev"] {
        let mut bot = crate::agent_manager::default_main_template();
        bot.id = id.into();
        manager.save_bot(&bot).await.unwrap();
    }
    let pm = manager.resolve("pm").unwrap();
    let dev = manager.resolve("dev").unwrap();
    let home = format!("desktop-peer:{pm}");
    let ctx = ToolExecutionContext {
        actor_id: pm.clone(),
        turn: TurnAuthority::Agent,
        desktop_turn: true,
        operator_chat_id: Some(home.clone()),
        conversation_id: Some("inbox:pm".into()),
        action_request: Some("Delete dev".into()),
        ..Default::default()
    };
    let delete = json!({"action":"delete","agent_id":manager.resolve("dev").unwrap()});
    for (chat, text) in [
        ("desktop-peer:dev", "Delete dev"),
        (home.as_str(), "Inspect dev"),
        (home.as_str(), "Delete dev"),
    ] {
        ctx.operator_messages
            .write()
            .unwrap()
            .push(crate::runtime_context::OperatorMessage {
                id: "source".into(),
                text: text.into(),
                conversation_id: chat.into(),
                said_at: chrono::Utc::now(),
            });
        let err = tool
            .execute_with_context(&ctx, delete.clone())
            .await
            .unwrap_err();
        if chat == home.as_str() && text == "Delete dev" {
            assert!(matches!(err, AppError::Provider(_)), "{err}");
        } else {
            assert!(matches!(err, AppError::Refused { .. }), "{err}");
        }
    }
    tool.execute_with_context(&ctx, json!({"action":"get","agent_id":"dev"}))
        .await
        .unwrap();
    for args in [
        json!({"action":"delete","agent_ids":[dev,pm]}),
        json!({"action":"delete","agent_ids":[dev,"main"]}),
        json!({"action":"get","agent_id":"pm"}),
        json!({"action":"update","agent_id":"MAIN","system_prompt":"Test"}),
        json!({"action":"update","agent_id":"PM","system_prompt":"Test"}),
    ] {
        let err = tool
            .execute_with_context(&ctx, args.clone())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Refused { .. }), "{args}: {err}");
    }
    assert!(manager.get("dev").is_some());
}

#[tokio::test]
async fn create_takes_lists_and_closed_choices() {
    let (_dir, manager, tool) = setup().await;
    tool.execute_with_context(
        &main_operator_turn(),
        json!({
            "action": "create",
            "agent_id": "lan-writer",
            "display_name": "Lan",
            "team_role": "Writer",
            "skills": ["writing"],
            "model_tier": "deep",
            "effort": "high"
        }),
    )
    .await
    .unwrap();
    let saved = manager.get("lan-writer").unwrap();
    assert_eq!(saved.skills.as_deref(), Some("writing"));
    assert_eq!(saved.model_tier.as_deref(), Some("deep"));
    assert_eq!(
        saved.effort,
        Some(rushdino_providers::types::ThinkingLevel::High)
    );

    // `default` clears the bot's own effort.
    tool.execute_with_context(
        &main_operator_turn(),
        json!({"action": "update", "agent_id": "lan-writer", "effort": "default"}),
    )
    .await
    .unwrap();
    assert_eq!(manager.get("lan-writer").unwrap().effort, None);

    let unknown_tier = tool
        .execute_with_context(
            &main_operator_turn(),
            json!({"action": "update", "agent_id": "lan-writer", "model_tier": "huge"}),
        )
        .await;
    assert!(unknown_tier.is_err());
}

#[tokio::test]
async fn title_and_duties_can_change_independently() {
    let (_dir, manager, tool) = setup().await;
    let ctx = main_operator_turn();
    let body = "## Approach\n\nMethodical and concise.\n\n## Responsibilities\n\nImplement and test changes.";
    let created = tool
        .execute_with_context(
            &ctx,
            json!({
                "action":"create", "slug":"dev", "display_name":"June", "team_role":"Engineer",
                "system_prompt":format!("# Identity\n\nYou are June.\n\n{body}"),
                "description":"Maintains the mobile client", "temperament":"diligent"
            }),
        )
        .await
        .unwrap();
    assert!(!created.contains("Implement and test changes."));
    let original = manager.get("dev").unwrap();
    assert_eq!(original.system_prompt, body);
    let prompt = crate::system_prompt::bot_prompt(&original);
    assert!(prompt.starts_with("# Identity\n\nYou are June."));
    assert!(!prompt.contains("Engineer"));
    assert!(!prompt.contains("Maintains the mobile client"));

    tool.execute_with_context(
        &ctx,
        json!({
            "action":"update", "bot_id":original.id, "team_role":"Full-stack Engineer"
        }),
    )
    .await
    .unwrap();
    let renamed = manager.get("dev").unwrap();
    assert_eq!(renamed.team_role.as_deref(), Some("Full-stack Engineer"));
    assert_eq!(renamed.system_prompt, body);
    assert_eq!(crate::system_prompt::bot_prompt(&renamed), prompt);

    let revised = format!("{body} Review pull requests.");
    tool.execute_with_context(
        &ctx,
        json!({
            "action":"update", "bot_id":original.id, "system_prompt":revised
        }),
    )
    .await
    .unwrap();
    let raw = tool
        .execute_with_context(&ctx, json!({"action":"get","bot_id":original.id}))
        .await
        .unwrap();
    let settings: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(settings["system_prompt"], revised);
    assert_eq!(settings["profile"]["display_name"], "June");
    assert_eq!(settings["profile"]["team_role"], "Full-stack Engineer");
    assert_eq!(settings["profile"]["description"], original.description);
    assert_eq!(settings["temperament"], "diligent");
    assert!(settings["profile"].get("rules").is_none());
    let dev = manager.get("dev").unwrap();
    let runtime = crate::system_prompt::runtime_prompt(&dev);
    assert_eq!(runtime.matches("You are June.").count(), 1);
    assert_eq!(runtime.matches(revised.as_str()).count(), 1);
}

#[tokio::test]
async fn destructive_actions_require_matched_current_input_and_an_isolated_decision() {
    let (_dir, manager, tool) = setup().await;
    let mut bot = crate::agent_manager::default_main_template();
    bot.id = "dev".to_string();
    manager.save_bot(&bot).await.unwrap();
    let ctx = main_operator_turn();
    let delete = json!({"action":"delete","agent_id":manager.resolve("dev").unwrap()});
    for conversation in [None, Some("other"), Some("conv-desktop")] {
        if let Some(chat) = conversation {
            ctx.operator_messages
                .write()
                .unwrap()
                .push(crate::runtime_context::OperatorMessage {
                    id: chat.into(),
                    text: "Delete dev".into(),
                    conversation_id: chat.into(),
                    said_at: chrono::Utc::now(),
                });
        }
        let err = tool
            .execute_with_context(&ctx, delete.clone())
            .await
            .unwrap_err();
        if conversation == Some("conv-desktop") {
            assert!(matches!(err, AppError::Provider(_)), "{err}");
        } else {
            assert!(matches!(err, AppError::Validation(_)), "{err}");
        }
    }
    for args in [
        json!({"action":"delete","agent_ids":[]}),
        json!({"action":"delete","agent_id":"dev","agent_ids":["dev"]}),
        json!({"action":"delete","agent_ids":["dev","main"]}),
        json!({"action":"delete","agent_ids":["dev","missing"]}),
        json!({"action":"delete","agent_id":"../dev"}),
        json!({"action":"delete","agent_id":"Dev"}),
        json!({"action":"delete","agent_ids":["dev","dev"]}),
        json!({"action":"update","agent_id":"dev","agent_ids":["dev"]}),
    ] {
        let err = tool.execute_with_context(&ctx, args).await.unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{err}");
    }
    assert!(manager.get("dev").is_some());
}

#[tokio::test]
async fn roster_tracks_inbox_pauses_and_resume_without_exposing_failure_details() {
    use crate::safety::{AutoPause, ItemKind};

    let (_dir, manager, tool) = setup().await;
    let mut peer = crate::agent_manager::default_main_template();
    peer.id = "designer".into();
    peer.inbox_enabled = true;
    manager.save_bot(&peer).await.unwrap();
    let id = manager.resolve("designer").unwrap();
    let pauses = AutoPause::new(manager.pool.as_deref().unwrap().clone(), 2);
    let internal = ToolExecutionContext {
        actor_id: "writer".to_owned(),
        turn: TurnAuthority::Agent,
        ..Default::default()
    };
    let get = json!({"action":"get","bot_id":id});
    for (failure, expected) in [("private-run-1", false), ("private-run-2", true)] {
        pauses
            .record_failure(ItemKind::Agent, &id, failure)
            .await
            .unwrap();
        let raw = tool
            .execute_with_context(&internal, json!({"action":"list"}))
            .await
            .unwrap();
        let roster: Value = serde_json::from_str(&raw).unwrap();
        let items = roster["items"].as_array().unwrap();
        let agent = items.iter().find(|a| a["id"] == id).unwrap();
        assert_eq!(agent["inbox_enabled"], true);
        assert_eq!(agent["auto_paused"], expected);
        assert_eq!(
            items.iter().filter(|a| a["auto_paused"] == true).count(),
            usize::from(expected)
        );
        let found: Value = serde_json::from_str(
            &tool
                .execute_with_context(&internal, get.clone())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(*agent, found);
        assert!(!roster.to_string().contains(failure));
    }
    pauses.reset(ItemKind::Agent, &id).await.unwrap();
    let found: Value =
        serde_json::from_str(&tool.execute_with_context(&internal, get).await.unwrap()).unwrap();
    assert_eq!(found["auto_paused"], false);
}

#[tokio::test]
async fn main_and_peers_can_discover_the_full_roster_via_manage_bots() {
    let (_dir, manager, tool) = setup().await;
    let mut main = manager.get_main();
    main.description = "Coordinates work".into();
    main.system_prompt = "Private Main instructions".into();
    main.skills = Some("writing".into());
    manager.save_bot(&main).await.unwrap();
    let mut peer = crate::agent_manager::default_main_template();
    peer.id = "writer".into();
    peer.description = "Writes documentation".into();
    peer.system_prompt = "Private writer instructions".into();
    peer.skills = Some("writing".into());
    manager.save_bot(&peer).await.unwrap();

    for actor in ["main", "writer"] {
        let ctx = ToolExecutionContext {
            actor_id: actor.to_owned(),
            turn: TurnAuthority::Agent,
            ..Default::default()
        };
        let raw = tool
            .execute_with_context(&ctx, json!({"action": "list"}))
            .await
            .unwrap();
        let roster: Value = serde_json::from_str(&raw).unwrap();
        let items = roster["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(!raw.contains("Private"));
        for item in items {
            assert!(item.get("system_prompt").is_none());
            assert!(item.get("rules").is_none());
        }
        let found_raw = tool
            .execute_with_context(&ctx, json!({"action": "get", "bot_id": "main"}))
            .await
            .unwrap();
        let found: Value = serde_json::from_str(&found_raw).unwrap();
        assert_eq!(found["skills"], "writing");
        assert_eq!(
            found,
            *items.iter().find(|item| item["is_main"] == true).unwrap()
        );
    }
}

#[test]
fn name_and_title_schemas_allow_hyphenated_words_and_reject_combined_labels() {
    for spec in [
        &crate::tool_catalog::MANAGE_BOTS,
        &crate::tool_catalog::MANAGE_BOTS_PEER,
    ] {
        for key in ["display_name", "team_role"] {
            let schema = &spec.parameters["properties"][key];
            let pattern = regex::Regex::new(schema["pattern"].as_str().unwrap()).unwrap();
            for allowed in ["Jean-Luc", "Full-stack Engineer", "Trưởng nhóm Media"] {
                assert!(pattern.is_match(allowed), "{key}: {allowed}");
            }
            for invalid in [
                "Minh – Trưởng nhóm Media",
                "Minh—Lead",
                "Minh - Lead",
                "Minh- Lead",
                "Minh -Lead",
                "Minh|Lead",
                "Minh · Lead",
                "Minh:Lead",
                "Minh\nLead",
                "  ",
            ] {
                assert!(!pattern.is_match(invalid), "{key}: {invalid}");
            }
            if key == "team_role" {
                assert!(pattern.is_match(""));
            }
        }
    }
}

#[tokio::test]
async fn create_and_update_validate_display_name_and_team_role() {
    let (_dir, manager, tool) = setup().await;
    let ctx = main_operator_turn();

    // Missing display_name or team_role is rejected on create.
    for missing in [
        json!({"action": "create", "slug": "an-media", "team_role": "Nghiên cứu"}),
        json!({"action": "create", "slug": "an-media", "display_name": "An"}),
    ] {
        let err = tool.execute_with_context(&ctx, missing).await.unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{err}");
    }

    // Role separators inside display_name are rejected on create.
    for bad_name in ["Minh – Trưởng nhóm Media", "Minh - Lead", "Minh · Lead"] {
        let err = tool
            .execute_with_context(
                &ctx,
                json!({
                    "action": "create",
                    "slug": "minh-media",
                    "display_name": bad_name,
                    "team_role": "Trưởng nhóm Media"
                }),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{bad_name}: {err}");
    }

    for bad_title in [
        "minh",
        "Minh – Trưởng nhóm Media",
        "Minh|Lead",
        "Lead\nEditor",
    ] {
        let err = tool
            .execute_with_context(&ctx, json!({
                "action":"create", "slug":"minh-media", "display_name":"Minh", "team_role":bad_title
            }))
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)) && err.to_string().contains("team_role"),
            "{bad_title}: {err}"
        );
    }

    // Clean create with `position` alias persists team_role and returns it in create/get/list.
    let created_raw = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "slug": "minh-media",
                "display_name": "Minh",
                "position": "Trưởng nhóm Media",
                "description": "Coordinates media production and reviews exports"
            }),
        )
        .await
        .unwrap();
    let created: Value = serde_json::from_str(&created_raw).unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["display_name"], "Minh");
    assert_eq!(created["team_role"], "Trưởng nhóm Media");

    let list_raw = tool
        .execute_with_context(&ctx, json!({"action": "list"}))
        .await
        .unwrap();
    let list: Value = serde_json::from_str(&list_raw).unwrap();
    let minh = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap();
    assert_eq!(minh["team_role"], "Trưởng nhóm Media");

    let get_raw = tool
        .execute_with_context(&ctx, json!({"action": "get", "bot_id": id}))
        .await
        .unwrap();
    let got: Value = serde_json::from_str(&get_raw).unwrap();
    assert_eq!(got["profile"]["team_role"], "Trưởng nhóm Media");

    // Duplicate display_name (case-insensitive) is rejected on create.
    let dup_err = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "slug": "minh-copy",
                "display_name": "minh",
                "team_role": "Copywriter"
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(dup_err, AppError::Conflict(_)), "{dup_err}");

    // Role separators are also rejected on update.
    let bad_update = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "update",
                "bot_id": id,
                "display_name": "Minh – Media"
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(bad_update, AppError::Validation(_)),
        "{bad_update}"
    );
    for bad_title in ["MINH", "Minh — Editor", "Minh- Editor"] {
        let err = tool
            .execute_with_context(
                &ctx,
                json!({
                    "action":"update", "bot_id":id, "team_role":bad_title
                }),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{bad_title}: {err}");
    }
    assert_eq!(
        manager.get(&id).unwrap().team_role.as_deref(),
        Some("Trưởng nhóm Media")
    );

    // Updating team_role to empty string clears it.
    tool.execute_with_context(
        &ctx,
        json!({"action": "update", "bot_id": id, "team_role": ""}),
    )
    .await
    .unwrap();
    assert_eq!(manager.get(&id).unwrap().team_role, None);
}

#[tokio::test]
async fn checked_profile_edits_preserve_unrelated_fields_and_reject_incomplete_actions() {
    let (dir, manager, tool) = setup().await;
    let ctx = main_operator_turn();
    for args in [
        json!({"action":"create","slug":"Bad slug","display_name":"B","team_role":"Editor"}),
        json!({"action":"create","slug":"desktop","display_name":"B","team_role":"Editor"}),
        json!({"action":"create","slug":"mai","bot_id":"m","display_name":"B","team_role":"Editor"}),
        json!({"action":"create","slug":"mai","display_name":"Mai","team_role":"Editor","expected_revision":"old"}),
        json!({"action":"list","system_prompt":"Edit"}),
    ] {
        assert!(
            tool.execute_with_context(&ctx, args.clone()).await.is_err(),
            "{args}"
        );
    }
    let raw = tool.execute_with_context(&ctx, json!({
        "action":"create","slug":"mai-review","display_name":"Mai","team_role":"Reviewer",
        "system_prompt":"## Approach\n\nBe precise.\n\n## Responsibilities\n\nReview drafts.","skills":["writing"]
    })).await.unwrap();
    let saved: Value = serde_json::from_str(&raw).unwrap();
    let id = saved["id"].as_str().unwrap();
    let get = json!({"action":"get","bot_id":id});
    let original: Value =
        serde_json::from_str(&tool.execute_with_context(&ctx, get.clone()).await.unwrap()).unwrap();
    assert!(original["revision"].is_string());
    for args in [
        json!({"action":"update","bot_id":id}),
        json!({"action":"update","bot_id":id,"skills":["writing"," writing "]}),
        json!({"action":"update","bot_id":id,"skills":["  "]}),
        json!({"action":"update","bot_id":id,"display_name":" "}),
        json!({"action":"update","bot_id":id,"slug":"other"}),
        json!({"action":"update","bot_id":id,"rules":"Obsolete field"}),
    ] {
        assert!(
            tool.execute_with_context(&ctx, args.clone()).await.is_err(),
            "{args}"
        );
    }
    std::fs::rename(
        dir.path().join("skills/writing"),
        dir.path().join("retired"),
    )
    .unwrap();
    let revised = format!(
        "{} Flag missing citations.",
        original["system_prompt"].as_str().unwrap()
    );
    tool.execute_with_context(
        &ctx,
        json!({"action":"update","bot_id":id,
            "expected_revision":original["revision"],"system_prompt":revised
        }),
    )
    .await
    .unwrap();
    let result = tool
        .execute_with_context(
            &ctx,
            json!({"action":"update","bot_id":id,
                "expected_revision":original["revision"],"system_prompt":"Overwrite"
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(result, AppError::Conflict(_)));
    let after: Value =
        serde_json::from_str(&tool.execute_with_context(&ctx, get).await.unwrap()).unwrap();
    assert_ne!(after["revision"], original["revision"]);
    assert_eq!(after["system_prompt"], revised);
    assert_eq!(after["profile"]["skills"], "writing");
    assert!(after["warnings"][0].as_str().unwrap().contains("writing"));
    assert_eq!(after["profile"], original["profile"]);
    assert_eq!(after["temperament"], original["temperament"]);
    assert_eq!(manager.get(id).unwrap().slug, "mai-review");
}
