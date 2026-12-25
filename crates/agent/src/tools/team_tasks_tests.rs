use super::*;
use crate::{
    bot_tasks::CreateBotTaskInput, runtime_context::ToolExecutionContext, tool_contract::Tool,
};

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
    agent_manager.hydrate().await.unwrap();
    let mut scout = crate::agent_manager::default_main_template();
    scout.id = "scout".to_owned();
    agent_manager.save_bot(&scout).await.unwrap();
    let scout_id = agent_manager.resolve("scout").unwrap();
    let main_id = agent_manager.get_main().id;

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
    assert_eq!(created["created_by"], main_id);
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
    let inbox = store.inbox(&scout_id, true).await.unwrap();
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
    let tool = TeamTasksTool::new(pool, store, agent_manager.clone());
    (dir, agent_manager, tool_registry, skills, tool)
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
    agent_manager.hydrate().await.unwrap();
    let mut sales = crate::agent_manager::default_main_template();
    sales.id = "sales".to_owned();
    agent_manager.save_bot(&sales).await.unwrap();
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
        turn: crate::caller::TurnAuthority::Main,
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
        bot.id = id.to_owned();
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
    let qa = tool.agent_manager.resolve("qa").unwrap();
    let dev = tool.agent_manager.resolve("dev").unwrap();
    let pm = tool.agent_manager.resolve("pm").unwrap();
    let writer = tool.agent_manager.resolve("writer").unwrap();
    assert!(
        claim.to_string().contains(&format!("{qa}'s board")),
        "{claim}"
    );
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
    assert_eq!(own["assigned_agent"], dev);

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
    let mut expected_reports = vec![dev.clone(), qa.clone()];
    expected_reports.sort();
    assert_eq!(board["direct_reports"], json!(expected_reports));
    assert!(board["boards"][dev.as_str()].as_array().unwrap().len() >= 2);
    assert_eq!(board["boards"][qa.as_str()].as_array().unwrap().len(), 1);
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
    assert_eq!(req["sent_to"], pm);
    let pm_inbox = store.inbox(&pm, true).await.unwrap();
    assert!(pm_inbox.iter().any(|m| m
        .content
        .contains(&format!("Work request from {writer} for {qa}"))));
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
    let get = json!({"action":"get","id":id});
    assert!(run(
        &tool,
        "dev",
        json!({"action":"complete","id":id,"evidence":["javascript:bad"]})
    )
    .await
    .is_err());
    assert_eq!(
        run(&tool, "dev", get.clone()).await.unwrap()["status"],
        "in_progress"
    );
    let done = run(
        &tool,
        "dev",
        json!({"action": "complete", "id": id, "note": "shipped","evidence":["https://example.org/report"]}),
    )
    .await
    .unwrap();
    assert_eq!(done["task"]["status"], "completed");
    assert_eq!(done["next_on_board"]["title"], "B");
    let card = run(&tool, "pm", get).await.unwrap();
    assert_eq!(card["summary"], "shipped");
    assert_eq!(card["evidence"], json!(["https://example.org/report"]));
}

#[tokio::test]
async fn concurrent_dispatch_retry_keeps_one_inbox_brief() {
    let (dir, bots, _registry, _skills, tool) = setup_team_tasks_with_bots().await;
    let mut builder = crate::agent_manager::default_main_template();
    builder.id = "builder".to_owned();
    bots.save_bot(&builder).await.unwrap();
    let builder_id = bots.resolve("builder").unwrap();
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
    assert_eq!(first["message_id"], retry["message_id"]);
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
        .await
        .unwrap();
    let messages = AgentMessageStore::new(Arc::new(pool));
    assert_eq!(messages.inbox(&builder_id, true).await.unwrap().len(), 1);
}

#[tokio::test]
async fn only_the_manager_can_confirm_the_current_completion() {
    let (_dir, store, tool) = team_with_pm().await;
    let pm = tool.agent_manager.resolve("pm").unwrap();
    let card = run(
        &tool,
        "pm",
        json!({"action":"create","title":"Ship","assigned_agent":"dev"}),
    )
    .await
    .unwrap();
    let id = &card["id"];
    let done = json!({"action":"complete","id":id,"note":"Shipped"});
    run(&tool, "dev", done.clone()).await.unwrap();
    let inbox = store.inbox(&pm, false).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert!(inbox[0].content.contains(id.as_str().unwrap()));
    let get = json!({"action":"get","id":id});
    assert!(run(&tool, "dev", get.clone())
        .await
        .unwrap()
        .get("review_token")
        .is_none());
    let review = run(&tool, "pm", get.clone()).await.unwrap();
    let confirm = json!({"action":"confirm","id":id,"review_token":review["review_token"]});
    for actor in ["dev", "qa", "main"] {
        assert!(run(&tool, actor, confirm.clone()).await.is_err());
    }
    run(&tool, "pm", confirm.clone()).await.unwrap();
    assert!(run(&tool, "pm", get.clone())
        .await
        .unwrap()
        .get("review_token")
        .is_none());
    assert!(run(&tool, "pm", confirm.clone()).await.is_err());
    run(
        &tool,
        "pm",
        json!({"action":"update","id":id,"status":"review"}),
    )
    .await
    .unwrap();
    run(&tool, "dev", done).await.unwrap();
    assert!(run(&tool, "pm", confirm).await.is_err());
    let fresh = run(&tool, "pm", get).await.unwrap();
    assert_ne!(fresh["review_token"], review["review_token"]);
    run(
        &tool,
        "pm",
        json!({"action":"confirm","id":id,"review_token":fresh["review_token"]}),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn dispatched_result_requests_review_once_and_only_from_its_manager() {
    let (_dir, store, tool) = team_with_pm().await;
    let pm = tool.agent_manager.resolve("pm").unwrap();
    let task = run(
        &tool,
        "pm",
        json!({"action":"create","title":"Ship","assigned_agent":"dev"}),
    )
    .await
    .unwrap();
    let id = &task["id"];
    let dev = tool.agent_manager.resolve("dev").unwrap();
    let qa = tool.agent_manager.resolve("qa").unwrap();
    let sent = store
        .send(
            &pm,
            &dev,
            "Ship",
            crate::agent_message_store::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    crate::bot_tasks::BotTaskStore::new(store.pool().clone())
        .mark_dispatched(id.as_str().unwrap(), &dev, &sent.id)
        .await
        .unwrap();
    let message = store.claim_next_pending(&dev).await.unwrap().unwrap();
    run(
        &tool,
        "dev",
        json!({"action":"complete","id":id,"note":"Shipped"}),
    )
    .await
    .unwrap();
    assert!(store.inbox(&pm, false).await.unwrap().is_empty());
    for recipient in [pm.as_str(), qa.as_str(), "operator"] {
        let request = crate::team_board::completion_review(
            store.pool().clone(),
            &message.id,
            &dev,
            recipient,
        )
        .await
        .unwrap();
        assert_eq!(request.is_some(), recipient == pm);
    }
}
