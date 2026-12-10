use super::*;
use crate::{runtime_context::ToolExecutionContext, tool_contract::Tool};

#[tokio::test]
async fn team_tasks_tool_creates_updates_and_dispatches_in_process() {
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
    agent_manager
        .save(&crate::agent_manager::default_main_template())
        .unwrap();
    let mut scout = crate::agent_manager::default_main_template();
    scout.name = "scout".to_owned();
    agent_manager.save(&scout).unwrap();

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = TeamTasksTool::new(pool, store.clone(), agent_manager);

    let ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        mission_id: Some("mission-tasks".to_owned()),
        ..Default::default()
    };

    let created_raw = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "title": "Audit tools",
                "assigned_agent": "scout",
                "expected_proof": "test output"
            }),
        )
        .await
        .unwrap();
    let created: Value = serde_json::from_str(&created_raw).unwrap();
    assert_eq!(created["createdBy"], "main");
    let task_id = created["id"].as_str().unwrap().to_owned();

    let dispatched_raw = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "dispatch",
                "id": task_id
            }),
        )
        .await
        .unwrap();
    let dispatched: Value = serde_json::from_str(&dispatched_raw).unwrap();
    assert_eq!(dispatched["task"]["status"], "in_progress");
    let inbox = store.inbox("scout", true).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].mission_id.as_deref(), Some("mission-tasks"));
}

async fn setup_team_tasks_with_bots() -> (
    tempfile::TempDir,
    Arc<AgentManager>,
    Arc<crate::tool_registry::ToolRegistry>,
    Arc<crate::skill_manager::SkillManager>,
    TeamTasksTool,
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
    agent_manager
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
    let tool_registry = Arc::new(crate::tool_registry::ToolRegistry::new());
    tool_registry.set_disabled(vec!["bash".to_owned()]);
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let provider =
        rushdino_providers::Provider::OpenAI(rushdino_providers::OpenAIHybridProvider::new(
            "https://api.openai.com/v1".into(),
            "gpt-6.1-terra".into(),
            rushdino_providers::types::OpenAIAuth::Codex {
                access_token: "test".into(),
            },
        ));
    let tool = TeamTasksTool::new(pool, store, agent_manager.clone())
        .with_capabilities(skills.clone(), Some(Arc::new(provider)));
    (dir, agent_manager, tool_registry, skills, tool)
}

#[tokio::test]
async fn main_updates_bot_display_name_preserving_all_other_fields() {
    let (_dir, manager, _registry, _skills, tool) = setup_team_tasks_with_bots().await;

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
        turn: crate::caller::Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };

    let updated_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "update_agent",
                "agent_id": "paper-raptor",
                "display_name": "Linh - Writer"
            }),
        )
        .await
        .unwrap();
    let updated: Value = serde_json::from_str(&updated_raw).unwrap();
    assert_eq!(updated["id"], "paper-raptor");
    assert_eq!(updated["displayName"], "Linh - Writer");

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
    let (_dir, manager, _registry, _skills, tool) = setup_team_tasks_with_bots().await;
    let main_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        turn: crate::caller::Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };

    // Create succeeds for Main.
    let created_raw = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create_agent",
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
    assert_eq!(created["displayName"], "Minh - Tech Researcher");
    let saved = manager.get("minh-researcher").unwrap();
    assert_eq!(saved.model, None);
    assert_eq!(saved.model_tier, None);

    // Duplicate ID on create_agent is refused with Conflict.
    let dup_err = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "create_agent",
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
                "action": "create_agent",
                "agent_id": "bad-bot",
                "skills": "missing-skill"
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(cap_err, AppError::Validation(_)), "{cap_err}");
    assert!(manager.get("bad-bot").is_none());

    // Missing bot on update_agent is refused with NotFound and never creates.
    let missing_err = tool
        .execute_with_context(
            &main_ctx,
            json!({
                "action": "update_agent",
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
async fn create_and_update_agent_reject_peer_channel_and_background_callers() {
    let (_dir, manager, _registry, _skills, tool) = setup_team_tasks_with_bots().await;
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
            turn: crate::caller::Turn::Agent,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: crate::caller::Turn::Agent,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: crate::caller::Turn::Main,
            conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: crate::caller::Turn::Background,
            ..Default::default()
        },
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: crate::caller::Turn::Main,
            delegation_depth: 1,
            ..Default::default()
        },
    ];

    for ctx in disallowed {
        for payload in [
            json!({
                "action": "create_agent",
                "agent_id": "new-bot",
                "display_name": "New Bot"
            }),
            json!({
                "action": "update_agent",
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
async fn a_task_created_in_a_channel_turn_records_that_channel_as_its_origin() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = TeamTasksTool::new(pool.clone(), store, agent_manager);
    let channel_turn = |channel: &str| ToolExecutionContext {
        actor_id: "sales".to_owned(),
        conversation_id: Some(format!("inbox-sales@channel-{channel}")),
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: Some(format!("channel-{channel}")),
            conversation_id: format!("channel-{channel}"),
        }),
        ..Default::default()
    };
    let office_turn = ToolExecutionContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        turn: crate::caller::Turn::Main,
        ..Default::default()
    };
    let origin_of = |ctx: ToolExecutionContext, title: &'static str| {
        let tool = &tool;
        let pool = pool.clone();
        async move {
            let raw = tool
                .execute_with_context(&ctx, json!({ "action": "create", "title": title }))
                .await
                .unwrap();
            let id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT origin_channel_id FROM bot_tasks WHERE id = ?1",
            )
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap()
        }
    };

    assert_eq!(
        origin_of(channel_turn("vip"), "Quote for Anna")
            .await
            .as_deref(),
        Some("vip")
    );
    assert_eq!(origin_of(office_turn, "Office work").await, None);
    // A lane naming a channel that does not exist records no origin instead of failing.
    assert_eq!(origin_of(channel_turn("ghost"), "Stray").await, None);

    // The origin never comes from a request body.
    let body: CreateBotTaskInput =
        serde_json::from_value(json!({ "title": "x", "originChannelId": "vip" })).unwrap();
    assert_eq!(body.origin_channel_id, None);
}

async fn team_with_pm() -> (tempfile::TempDir, Arc<AgentMessageStore>, TeamTasksTool) {
    let (dir, manager, _registry, _skills, _tool) = setup_team_tasks_with_bots().await;
    for id in ["pm", "dev", "qa", "writer"] {
        let mut bot = crate::agent_manager::default_main_template();
        bot.name = id.to_owned();
        manager.save_bot(&bot).await.unwrap();
    }
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let hierarchy = crate::team_hierarchy::HierarchyStore::new(pool.clone());
    hierarchy.set_reports_to("dev", Some("pm")).await.unwrap();
    hierarchy.set_reports_to("qa", Some("pm")).await.unwrap();
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = TeamTasksTool::new(pool, store.clone(), manager);
    (dir, store, tool)
}

fn as_bot(id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: id.to_owned(),
        ..Default::default()
    }
}

async fn run(tool: &TeamTasksTool, actor: &str, args: Value) -> Result<Value> {
    tool.execute_with_context(&as_bot(actor), args)
        .await
        .map(|raw| serde_json::from_str(&raw).unwrap())
}

#[tokio::test]
async fn board_rights_follow_the_branch() {
    let (_dir, store, tool) = team_with_pm().await;
    let dev_task = run(
        &tool,
        "pm",
        json!({"action": "create", "title": "Login", "assigned_agent": "dev"}),
    )
    .await
    .unwrap();
    let dev_id = dev_task["id"].as_str().unwrap().to_owned();
    let qa_task = run(
        &tool,
        "pm",
        json!({"action": "create", "title": "Checks", "assigned_agent": "qa"}),
    )
    .await
    .unwrap();
    let qa_id = qa_task["id"].as_str().unwrap().to_owned();

    // A peer can neither edit nor claim another peer's task, nor assign work to it.
    assert!(run(
        &tool,
        "dev",
        json!({"action": "update", "id": qa_id, "priority": "high"})
    )
    .await
    .is_err());
    let claim = run(&tool, "dev", json!({"action": "claim", "id": qa_id}))
        .await
        .unwrap_err();
    assert!(claim.to_string().contains("qa's board"), "{claim}");
    assert!(run(
        &tool,
        "dev",
        json!({"action": "create", "title": "x", "assigned_agent": "qa"})
    )
    .await
    .is_err());

    // Unassigned new work from a bot lands on its own board.
    let own = run(
        &tool,
        "dev",
        json!({"action": "create", "title": "Refactor"}),
    )
    .await
    .unwrap();
    assert_eq!(own["assignedAgent"], "dev");

    // dev lists only its own board.
    let listed = run(&tool, "dev", json!({"action": "list"})).await.unwrap();
    let titles: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert!(
        titles.contains(&"Login") && titles.contains(&"Refactor") && !titles.contains(&"Checks")
    );

    // The manager edits and annotates below it; the note does not change the task.
    run(
        &tool,
        "pm",
        json!({"action": "update", "id": dev_id, "priority": "urgent"}),
    )
    .await
    .unwrap();
    run(
        &tool,
        "pm",
        json!({"action": "add_note", "id": dev_id, "note": "Use the token API"}),
    )
    .await
    .unwrap();
    let board = run(&tool, "pm", json!({"action": "my_board"}))
        .await
        .unwrap();
    assert_eq!(board["directReports"], json!(["dev", "qa"]));
    assert!(board["boards"]["dev"].as_array().unwrap().len() >= 2);
    assert!(board["boards"]["qa"].as_array().unwrap().len() == 1);
    let got = run(&tool, "dev", json!({"action": "get", "id": dev_id}))
        .await
        .unwrap();
    assert_eq!(got["notes"][0]["body"], "Use the token API");

    // Work for another branch goes to that bot's manager.
    let req = run(
        &tool,
        "writer",
        json!({"action": "request_work", "agent_id": "qa", "title": "Proofread the guide"}),
    )
    .await
    .unwrap();
    assert_eq!(req["sentTo"], "pm");
    let pm_inbox = store.inbox("pm", true).await.unwrap();
    assert!(pm_inbox
        .iter()
        .any(|m| m.content.contains("Work request from writer for qa")));
}

#[tokio::test]
async fn bot_completes_its_task_and_sees_whats_next() {
    let (_dir, _store, tool) = team_with_pm().await;
    let a = run(
        &tool,
        "pm",
        json!({"action": "create", "title": "A", "assigned_agent": "dev"}),
    )
    .await
    .unwrap();
    run(
        &tool,
        "pm",
        json!({"action": "create", "title": "B", "assigned_agent": "dev", "priority": "high"}),
    )
    .await
    .unwrap();
    let id = a["id"].as_str().unwrap();
    run(&tool, "dev", json!({"action": "claim", "id": id}))
        .await
        .unwrap();
    let blocked = run(
        &tool,
        "dev",
        json!({"action": "complete", "id": id, "status": "blocked"}),
    )
    .await;
    assert!(blocked.is_err(), "blocked needs a reason");
    let done = run(
        &tool,
        "dev",
        json!({"action": "complete", "id": id, "note": "shipped"}),
    )
    .await
    .unwrap();
    assert_eq!(done["task"]["status"], "done");
    assert_eq!(done["nextOnBoard"]["title"], "B");
}

#[tokio::test]
async fn only_main_in_operator_chat_sets_reporting_lines() {
    let (_dir, _store, tool) = team_with_pm().await;
    assert!(run(
        &tool,
        "pm",
        json!({"action": "set_reports_to", "agent_id": "writer", "reports_to": "pm"})
    )
    .await
    .is_err());
    let main_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        turn: crate::caller::Turn::Main,
        conversation_id: Some("conv-desktop".to_owned()),
        ..Default::default()
    };
    let raw = tool
        .execute_with_context(
            &main_ctx,
            json!({"action": "set_reports_to", "agent_id": "writer", "reports_to": "dev"}),
        )
        .await
        .unwrap();
    let set: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(set["reportsTo"], "dev");
    let cycle = tool
        .execute_with_context(
            &main_ctx,
            json!({"action": "set_reports_to", "agent_id": "pm", "reports_to": "writer"}),
        )
        .await;
    assert!(cycle.is_err());
}

#[tokio::test]
async fn concurrent_dispatch_retry_keeps_one_inbox_brief() {
    let (_dir, bots, _registry, _skills, tool) = setup_team_tasks_with_bots().await;
    let mut builder = crate::agent_manager::default_main_template();
    builder.name = "builder".to_owned();
    bots.save_bot(&builder).await.unwrap();
    let ctx = ToolExecutionContext {
        actor_id: "main".into(),
        conversation_id: Some("chat-a".into()),
        ..Default::default()
    };
    let created: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ctx,
                json!({"action":"create","title":"Fix draft","assigned_agent":"builder"}),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    let dispatch = json!({"action":"dispatch","id":created["id"]});
    let (first, retry) = tokio::join!(
        tool.execute_with_context(&ctx, dispatch.clone()),
        tool.execute_with_context(&ctx, dispatch)
    );
    let first: Value = serde_json::from_str(&first.unwrap()).unwrap();
    let retry: Value = serde_json::from_str(&retry.unwrap()).unwrap();
    assert_eq!(first["messageId"], retry["messageId"]);
    assert_eq!(tool.messages.inbox("builder", true).await.unwrap().len(), 1);
}
