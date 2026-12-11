use std::sync::Arc;

use rushdino_common::AppError;
use serde_json::{json, Value};

use super::*;
use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::AgentMessageStore,
    caller::Turn,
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
        turn: Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    }
}

#[tokio::test]
async fn main_updates_bot_display_name_preserving_all_other_fields() {
    let (_dir, manager, tool) = setup().await;

    manager
        .save_bot(&AgentTemplate {
            name: "paper-raptor".to_owned(),
            display_name: Some("Paper Raptor".to_owned()),
            description: "Writes drafts".to_owned(),
            system_prompt: "You are Paper Raptor.".to_owned(),
            rules: Some("Keep prose crisp.".to_owned()),
            icon: Some("🪶".to_owned()),
            tools: Some("read,write".to_owned()),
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
            claim_tags: Some("writing,docs".to_owned()),
            temperament: Some("diligent".to_owned()),
        })
        .await
        .unwrap();

    let main_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        turn: Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };

    let updated_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "update",
                "agent_id": "paper-raptor",
                "display_name": "Linh - Writer"
            }),
        )
        .await
        .unwrap();
    let updated: Value = serde_json::from_str(&updated_raw).unwrap();
    assert_eq!(updated["id"], "paper-raptor");
    assert_eq!(updated["display_name"], "Linh - Writer");

    let saved = manager.get("paper-raptor").unwrap();
    assert_eq!(saved.display_name.as_deref(), Some("Linh - Writer"));
    assert_eq!(saved.description, "Writes drafts");
    assert_eq!(saved.system_prompt, "You are Paper Raptor.");
    assert_eq!(saved.rules.as_deref(), Some("Keep prose crisp."));
    assert_eq!(saved.icon.as_deref(), Some("🪶"));
    assert_eq!(saved.tools, None);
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
    assert_eq!(saved.claim_tags.as_deref(), Some("writing,docs"));
    assert_eq!(saved.temperament.as_deref(), Some("diligent"));
}

#[tokio::test]
async fn main_creates_agent_validates_capabilities_and_rejects_missing_or_duplicate() {
    let (_dir, manager, tool) = setup().await;
    let main_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        turn: Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };

    // Create succeeds for Main.
    let created_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create",
                "agent_id": "minh-researcher",
                "display_name": "Minh - Tech Researcher",
                "description": "Researches systems",
                "skills": "writing"
            }),
        )
        .await
        .unwrap();
    let created: Value = serde_json::from_str(&created_raw).unwrap();
    assert_eq!(created["id"], "minh-researcher");
    assert_eq!(created["display_name"], "Minh - Tech Researcher");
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
                "display_name": "Duplicate"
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
async fn create_and_update_refuse_peer_channel_and_background_callers() {
    let (_dir, manager, tool) = setup().await;
    manager
        .save_bot(&AgentTemplate {
            name: "scout".to_owned(),
            display_name: Some("Scout".to_owned()),
            description: "Scouts".to_owned(),
            system_prompt: "You are Scout.".to_owned(),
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
        })
        .await
        .unwrap();

    let disallowed = [
        ToolExecutionContext {
            actor_id: "scout".to_owned(),
            turn: Turn::Agent,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Agent,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Main,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Background,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Main,
            delegation_depth: 1,
            ..Default::default()
        },
    ];

    for ctx in disallowed {
        for payload in [
            json!({
                "action": "create",
                "agent_id": "new-bot",
                "display_name": "New Bot"
            }),
            json!({
                "action": "update",
                "agent_id": "scout",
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
async fn only_main_in_operator_chat_sets_reporting_lines() {
    let (_dir, manager, tool) = setup().await;
    for id in ["pm", "dev", "writer"] {
        let mut bot = crate::agent_manager::default_main_template();
        bot.name = id.to_owned();
        manager.save_bot(&bot).await.unwrap();
    }
    let pm = ToolExecutionContext {
        actor_id: "pm".to_owned(),
        ..Default::default()
    };
    let refused = tool
        .execute_with_context(
            &pm,
            json!({"action": "set_reports_to", "agent_id": "writer", "reports_to": "pm"}),
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    let main_ctx = main_operator_turn();
    let raw = tool
        .execute_with_context(
            &main_ctx,
            json!({"action": "set_reports_to", "agent_id": "writer", "reports_to": "dev"}),
        )
        .await
        .unwrap();
    let set: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(set["reports_to"], "dev");
    let cycle = tool
        .execute_with_context(
            &main_ctx,
            json!({"action": "set_reports_to", "agent_id": "dev", "reports_to": "writer"}),
        )
        .await;
    assert!(cycle.is_err());
}

#[tokio::test]
async fn only_main_in_an_operator_chat_is_offered_the_tool() {
    let (_dir, _manager, tool) = setup().await;
    assert!(Tool::offered(&tool, &main_operator_turn()));
    for ctx in [
        ToolExecutionContext {
            actor_id: "scout".to_owned(),
            turn: Turn::Agent,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Main,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Background,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Main,
            delegation_depth: 1,
            ..Default::default()
        },
    ] {
        assert!(!Tool::offered(&tool, &ctx), "{ctx:?}");
    }
}

#[tokio::test]
async fn create_takes_lists_and_closed_choices() {
    let (_dir, manager, tool) = setup().await;
    tool.execute_with_context(
        &main_operator_turn(),
        json!({
            "action": "create",
            "agent_id": "lan-writer",
            "skills": ["writing"],
            "claim_tags": ["docs", "copy"],
            "model_tier": "deep",
            "effort": "high"
        }),
    )
    .await
    .unwrap();
    let saved = manager.get("lan-writer").unwrap();
    assert_eq!(saved.skills.as_deref(), Some("writing"));
    assert_eq!(saved.claim_tags.as_deref(), Some("docs,copy"));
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
