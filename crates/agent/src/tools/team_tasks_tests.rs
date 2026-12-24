use super::*;
use crate::{
    bot_tasks::CreateBotTaskInput, runtime_context::ToolExecutionContext, tool_contract::Tool,
};

#[tokio::test]
async fn roster_tracks_inbox_pauses_and_resume_without_exposing_failure_details() {
    use crate::safety::{AutoPause, ItemKind};

    let (_dir, manager, _, _, tool) = setup_team_tasks_with_bots().await;
    let mut peer = crate::agent_manager::default_main_template();
    peer.id = "designer".into();
    peer.inbox_enabled = true;
    manager.save_bot(&peer).await.unwrap();
    let id = manager.resolve("designer").unwrap();
    let pauses = AutoPause::new(manager.pool.as_deref().unwrap().clone(), 2);
    let get = json!({"action":"get_agent","id":id});
    for (failure, expected) in [("private-run-1", false), ("private-run-2", true)] {
        pauses
            .record_failure(ItemKind::Agent, &id, failure)
            .await
            .unwrap();
        let roster = run(&tool, "main", json!({"action":"list_agents"}))
            .await
            .unwrap();
        let items = roster["items"].as_array().unwrap();
        let agent = items.iter().find(|a| a["id"] == id).unwrap();
        assert_eq!(agent["inbox_enabled"], true);
        assert_eq!(agent["auto_paused"], expected);
        assert_eq!(
            items.iter().filter(|a| a["auto_paused"] == true).count(),
            usize::from(expected)
        );
        assert_eq!(*agent, run(&tool, "main", get.clone()).await.unwrap());
        assert!(!roster.to_string().contains(failure));
    }
    pauses.reset(ItemKind::Agent, &id).await.unwrap();
    assert_eq!(run(&tool, "main", get).await.unwrap()["auto_paused"], false);
}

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
async fn main_and_peers_can_discover_the_full_roster_and_load_assigned_skills() {
    let (_dir, manager, _registry, skills, tool) = setup_team_tasks_with_bots().await;
    let mut main = manager.get_main();
    main.description = "Coordinates work".into();
    main.skills = Some("writing".into());
    manager.save_bot(&main).await.unwrap();
    let mut peer = crate::agent_manager::default_main_template();
    peer.id = "writer".into();
    peer.description = "Writes documentation".into();
    peer.claim_tags = Some("docs,copy".into());
    peer.skills = Some("writing".into());
    manager.save_bot(&peer).await.unwrap();

    for actor in ["main", "writer"] {
        let roster = run(&tool, actor, json!({"action": "list_agents"}))
            .await
            .unwrap();
        let items = roster["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let main = items
            .iter()
            .find(|bot| bot["id"] == manager.get_main().id)
            .unwrap();
        assert_eq!(main["description"], "Coordinates work");
        assert_eq!(main["skills"], "writing");
        let writer = items
            .iter()
            .find(|bot| bot["id"] == manager.resolve("writer").unwrap())
            .unwrap();
        assert_eq!(writer["description"], "Writes documentation");
        assert_eq!(writer["claim_tags"], "docs,copy");
        assert_eq!(writer["skills"], "writing");
        let found = run(&tool, actor, json!({"action": "get_agent", "id": "main"}))
            .await
            .unwrap();
        assert_eq!(found["skills"], "writing");
        let loader = crate::tools::skill_load::SkillLoadTool::new(skills.clone());
        let loaded = loader
            .execute_with_context(&as_bot(actor), json!({"name": "writing"}))
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&loaded).unwrap()["instructions"]
                .as_str()
                .unwrap()
                .trim(),
            "Write well."
        );
    }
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
        json!({"action": "complete", "id": id, "note": "shipped",
            "checked": "Opened the report: totals match the source",
            "evidence":["https://example.org/report"]}),
    )
    .await
    .unwrap();
    assert_eq!(done["task"]["status"], "completed");
    assert_eq!(done["next_on_board"]["title"], "B");
    let card = run(&tool, "pm", get).await.unwrap();
    assert_eq!(card["summary"], "shipped");
    assert_eq!(
        card["checked"],
        "Opened the report: totals match the source"
    );
    assert_eq!(
        card["notes"][0]["body"],
        "shipped\n\nChecked: Opened the report: totals match the source"
    );
    assert_eq!(card["evidence"], json!(["https://example.org/report"]));
}

// Failure cases: a card closes without a word on what was checked and nobody hears of it, a bot
// that cannot check is sent back for ever, `update` goes around the question, a refused stranger
// uses it up, a reopened card is not asked again, or an old check stands for the new result.
#[tokio::test]
async fn a_result_nobody_checked_is_sent_back_once() {
    let (_dir, _store, tool) = team_with_pm().await;
    let create = json!({"action": "create", "title": "Report", "assigned_agent": "dev"});
    for close in [
        json!({"action": "complete", "note": "Written"}),
        json!({"action": "complete", "note": "Written", "checked": "  "}),
        json!({"action": "update", "status": "completed"}),
    ] {
        let card = run(&tool, "pm", create.clone()).await.unwrap();
        let id = &card["id"];
        let get = json!({"action": "get", "id": id});
        let mut close = close;
        close["id"] = id.clone();
        assert!(run(&tool, "qa", close.clone()).await.is_err());
        for _ in 0..2 {
            let back = run(&tool, "dev", close.clone())
                .await
                .unwrap_err()
                .to_string();
            assert!(back.contains("verify-work"), "{back}");
            let open = run(&tool, "dev", get.clone()).await.unwrap();
            assert_ne!(open["status"], "completed");
            assert_eq!(open["notes"], json!([]));

            run(&tool, "dev", close.clone()).await.unwrap();
            let closed = run(&tool, "pm", get.clone()).await.unwrap();
            assert_eq!(closed["status"], "completed");
            assert!(closed.get("checked").is_none_or(Value::is_null), "{closed}");
            // The manager reopens it: the next result is asked about again.
            let reopen = json!({"action": "update", "id": id, "status": "in_progress"});
            run(&tool, "pm", reopen).await.unwrap();
            let sql = "DELETE FROM bot_task_notes";
            sqlx::query(sql).execute(tool.pool.as_ref()).await.unwrap();
        }
    }

    let card = run(&tool, "pm", create).await.unwrap();
    let id = &card["id"];
    let checked = json!({"action": "complete", "id": id, "checked": "Tests pass"});
    run(&tool, "dev", checked).await.unwrap();
    let get = json!({"action": "get", "id": id});
    let closed = run(&tool, "pm", get.clone()).await.unwrap();
    assert_eq!(closed["checked"], "Tests pass");
    run(
        &tool,
        "pm",
        json!({"action": "update", "id": id, "status": "in_progress"}),
    )
    .await
    .unwrap();
    let unsaid = json!({"action": "complete", "id": id, "note": "Second version"});
    assert!(run(&tool, "dev", unsaid.clone()).await.is_err());
    run(&tool, "dev", unsaid).await.unwrap();
    let closed = run(&tool, "pm", get).await.unwrap();
    assert_eq!(closed["summary"], "Second version");
    assert_eq!(closed["checked"], Value::Null);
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
async fn wait_for_resumes_once_after_dependency_and_rejects_cycles() {
    let (_dir, store, tool) = team_with_pm().await;
    let card = |title: &str| json!({"action":"create","title":title,"status":"in_progress","assigned_agent":"pm"});
    let a = run(&tool, "pm", card("First")).await.unwrap();
    let b = run(&tool, "pm", card("Second")).await.unwrap();
    let wait = |source: &Value, target: &Value| json!({"action":"wait_for","id":source["id"],"dependency_id":target["id"],"note":"Need result"});
    run(&tool, "pm", wait(&a, &b)).await.unwrap();
    assert!(run(&tool, "pm", wait(&b, &a)).await.is_err());
    let c = run(&tool, "pm", card("Third")).await.unwrap();
    let second = run(&tool, "pm", wait(&a, &c))
        .await
        .unwrap_err()
        .to_string();
    assert!(second.contains("already waits (Need result)"), "{second}");
    crate::task_waits::tick(&store).await.unwrap();
    let get = json!({"action":"get","id":a["id"]});
    let blocked = run(&tool, "pm", get.clone()).await.unwrap();
    assert_eq!(blocked["status"], "in_progress");
    assert_eq!(blocked["wait"]["dependency_id"], b["id"]);
    let retry = run(&tool, "pm", json!({"action":"dispatch","id":a["id"]}))
        .await
        .unwrap();
    assert_eq!(retry["status"], "already_dispatched");
    run(
        &tool,
        "pm",
        json!({"action":"complete","id":b["id"],"note":"finished","checked":"Read it"}),
    )
    .await
    .unwrap();
    let (one, two) = tokio::join!(
        crate::task_waits::tick(&store),
        crate::task_waits::tick(&store)
    );
    one.unwrap();
    two.unwrap();
    let ready = run(&tool, "pm", get.clone()).await.unwrap();
    assert_eq!(ready["wait"]["state"], "resumed");
    assert_eq!(ready["status"], "in_progress");
    let wake = ready["last_message_id"].as_str().unwrap();
    assert_eq!(
        store.get(wake).await.unwrap().unwrap().state,
        crate::agent_message_store::AgentMessageState::Pending
    );
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE from_agent='system:board'")
            .fetch_one(store.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(count, 1);
    run(
        &tool,
        "main",
        json!({"action":"update","id":a["id"],"assigned_agent":"dev"}),
    )
    .await
    .unwrap();
    assert_eq!(
        store.get(wake).await.unwrap().unwrap().state,
        crate::agent_message_store::AgentMessageState::Failed
    );
}

#[tokio::test]
async fn a_comment_opens_the_card_to_the_bot_it_names() {
    let (_dir, store, tool) = team_with_pm().await;
    let card = run(
        &tool,
        "pm",
        json!({"action": "create", "title": "Login", "assigned_agent": "dev"}),
    )
    .await
    .unwrap();
    let get = json!({"action": "get", "id": card["id"]});
    let note = |text: &str| json!({"action": "add_note", "id": card["id"], "note": text});
    assert!(run(&tool, "writer", get.clone()).await.is_err());

    run(&tool, "dev", note("@writer which words go on the button?"))
        .await
        .unwrap();
    let writer = tool.agent_manager.resolve("writer").unwrap();
    let asked = &store.inbox(&writer, true).await.unwrap()[0].content;
    assert!(asked.contains("The card is not yours"), "{asked}");
    let read = run(&tool, "writer", get).await.unwrap();
    assert_eq!(read["title"], "Login");
    run(&tool, "writer", note("@dev Sign in")).await.unwrap();
    let dev = tool.agent_manager.resolve("dev").unwrap();
    let answered = &store.inbox(&dev, true).await.unwrap()[0].content;
    assert!(
        answered.contains("Update or complete the task when done"),
        "{answered}"
    );
    // Reading and answering is all it opens.
    assert!(run(
        &tool,
        "writer",
        json!({"action": "update", "id": card["id"], "priority": "high"})
    )
    .await
    .is_err());
}

#[tokio::test]
async fn wait_for_ignores_wrong_note_escalates_once_and_can_be_cancelled() {
    let (_dir, store, tool) = team_with_pm().await;
    let task = run(
        &tool,
        "pm",
        json!({"action":"create","title":"Report","status":"in_progress","assigned_agent":"dev"}),
    )
    .await
    .unwrap();
    let wait = json!({"action":"wait_for","id":task["id"],"agent_id":"pm","note":"Need sources","due_at":"2025-01-02T03:04:05Z"});
    let get = json!({"action":"get","id":task["id"]});
    assert!(run(&tool, "pm", wait.clone()).await.is_err());
    run(&tool, "dev", wait.clone()).await.unwrap();
    let note = json!({"action":"add_note","id":task["id"],"note":"see report"});
    run(&tool, "main", note.clone()).await.unwrap();
    for _ in 0..2 {
        crate::task_waits::tick(&store).await.unwrap();
    }
    assert_eq!(
        run(&tool, "dev", get.clone()).await.unwrap()["wait"]["state"],
        "overdue"
    );
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE kind='blocker'")
        .fetch_one(store.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(n, 1);
    run(
        &tool,
        "dev",
        json!({"action":"cancel_wait","id":task["id"]}),
    )
    .await
    .unwrap();
    run(&tool, "pm", note.clone()).await.unwrap();
    crate::task_waits::tick(&store).await.unwrap();
    assert_eq!(
        run(&tool, "dev", get.clone()).await.unwrap()["wait"]["state"],
        "cancelled"
    );
    run(&tool, "dev", wait).await.unwrap();
    run(&tool, "pm", note).await.unwrap();
    crate::task_waits::tick(&store).await.unwrap();
    assert_eq!(
        run(&tool, "dev", get).await.unwrap()["wait"]["state"],
        "resumed"
    );
}

#[tokio::test]
async fn review_feedback_resumes_only_the_requester_and_preserves_group_scope() {
    let (_dir, store, tool) = team_with_pm().await;
    let task = run(
        &tool,
        "dev",
        json!({"action":"create","title":"Brief","status":"in_progress"}),
    )
    .await
    .unwrap();
    let id = task["id"].as_str().unwrap();
    let dev = tool.agent_manager.resolve("dev").unwrap();
    let qa = tool.agent_manager.resolve("qa").unwrap();
    let group = crate::groups::Groups::new(store.clone())
        .create(
            &dev,
            crate::groups::CreateGroup {
                title: "Brief".into(),
                lead: dev.clone(),
                members: vec![qa.clone()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let pool = store.pool().as_ref();
    sqlx::query("UPDATE bot_tasks SET origin_group_id=? WHERE id=?")
        .bind(&group.id)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO spaces(id,name,path) VALUES('docs','Docs','/test-docs');
        INSERT INTO knowledge_revisions(space_id,path,revision,content) VALUES('docs','brief.md','v1','Draft');").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO document_reviews(id,space_id,path,revision,task_id,requested_by,reviewer,created_at) VALUES('r','docs','brief.md','v1',?,?,?,'now')")
        .bind(id).bind(&dev).bind(qa).execute(pool).await.unwrap();
    let wait = json!({"action":"wait_for","id":id,"review_id":"r","note":"Review the draft"});
    assert!(run(&tool, "qa", wait.clone()).await.is_err());
    run(&tool, "dev", wait).await.unwrap();
    crate::task_waits::tick(&store).await.unwrap();
    let get = json!({"action":"get","id":id});
    assert_eq!(
        run(&tool, "dev", get.clone()).await.unwrap()["wait"]["state"],
        "waiting"
    );
    sqlx::query("UPDATE document_reviews SET status='changes_requested' WHERE id='r'")
        .execute(pool)
        .await
        .unwrap();
    crate::task_waits::tick(&store).await.unwrap();
    let task = run(&tool, "dev", get).await.unwrap();
    assert_eq!(task["status"], "in_progress");
    let wake = store
        .get(task["last_message_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(wake.content.contains("changes_requested"));
    assert_eq!(
        wake.root_chat_conversation_id,
        Some(crate::groups::wakes::conversation_id(&group.id, &dev))
    );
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
    let done = json!({"action":"complete","id":id,"note":"Shipped","checked":"Ran it"});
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
        json!({"action":"complete","id":id,"note":"Shipped","checked":"Ran it"}),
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

#[tokio::test]
async fn operator_wait_clears_on_cancel_and_resumes_once_on_reply() {
    let (_dir, store, tool) = team_with_pm().await;
    let card = run(
        &tool,
        "pm",
        json!({"action":"create","title":"Launch","assigned_agent":"dev","status":"in_progress"}),
    )
    .await
    .unwrap();
    let id = card["id"].as_str().unwrap();
    let wait = json!({"action":"wait_for","id":id,"agent_id":"operator","note":"Launch now?"});
    let get = json!({"action":"get","id":id});
    run(&tool, "dev", wait.clone()).await.unwrap();
    assert_eq!(
        run(&tool, "dev", get.clone()).await.unwrap()["status"],
        "needs_you"
    );
    let cancelled = run(&tool, "dev", json!({"action":"cancel_wait","id":id}))
        .await
        .unwrap();
    assert_eq!(cancelled["status"], "in_progress");
    run(&tool, "dev", wait).await.unwrap();
    crate::BotTaskStore::new(store.pool().clone())
        .add_note(id, "operator", "Yes")
        .await
        .unwrap();
    for _ in 0..2 {
        crate::task_waits::tick(&store).await.unwrap();
    }
    let ready = run(&tool, "dev", get).await.unwrap();
    assert_eq!(ready["status"], "in_progress");
    assert_eq!(ready["wait"]["state"], "resumed");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent='system:board'"
        )
        .fetch_one(store.pool().as_ref())
        .await
        .unwrap(),
        1
    );
}
