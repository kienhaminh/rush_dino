use super::*;

#[test]
fn tool_assessment_task_for_a_follow_up_keeps_the_earlier_turns() {
    let messages = vec![
        Message::new("create", Role::User, "Create todo.md with eggs and milk."),
        Message::new("created", Role::Assistant, "Created todo.md."),
        Message::new("follow-up", Role::User, "Add bread to that list."),
    ];

    let task = tool_assessment_task(&messages);

    assert!(task.starts_with("Add bread to that list."));
    assert!(task.contains("User: Create todo.md with eggs and milk."));
    assert!(task.contains("Assistant: Created todo.md."));
}

#[test]
fn build_chat_request_keeps_cross_turn_prefix_byte_identical() {
    let session_ctx = SessionToolContext::new(Vec::new());
    let config = AgentConfig::default();
    let guard = TurnGuard::new(3);

    let sys = Message::new("sys", Role::System, "system prompt");
    let mut user_1 = Message::new("user-1", Role::User, "Inspect the workspace.");
    user_1.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:30:45Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let asst_1 = Message::new("asst-1", Role::Assistant, "calling tool");
    let tool_1 = Message::new("tool-1", Role::Tool, "large tool output");

    let exec_ctx = ToolExecutionContext::default();
    // Turn 1 Call 2: sys, user-1, asst-1, tool-1.
    let turn_1_call_2 = build_chat_request(
        vec![sys.clone(), user_1.clone(), asst_1.clone(), tool_1.clone()],
        &session_ctx,
        &config,
        &guard,
        &exec_ctx,
    );

    // Turn 2 Call 1: persisted Turn 1 messages + new user-2 (no ephemeral clock removed).
    let mut user_2 = Message::new("user-2", Role::User, "Summarize what you found.");
    user_2.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:35:00Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let turn_2_call_1 = build_chat_request(
        vec![sys, user_1, asst_1, tool_1, user_2],
        &session_ctx,
        &config,
        &guard,
        &exec_ctx,
    );

    assert!(turn_1_call_2.messages[1].content.starts_with("[sent "));
    assert_eq!(
        turn_1_call_2.messages[1].content,
        turn_2_call_1.messages[1].content
    );
    assert_eq!(turn_1_call_2.messages[2].id, turn_2_call_1.messages[2].id);
    assert_eq!(
        turn_1_call_2.messages[3].content,
        turn_2_call_1.messages[3].content
    );
    assert!(turn_2_call_1.messages[4].content.starts_with("[sent "));
    assert!(turn_2_call_1.messages[4]
        .content
        .ends_with("Summarize what you found."));
}

#[test]
fn build_chat_request_marks_rolling_breakpoint_and_keeps_tools_stable() {
    struct StubTool;
    #[async_trait::async_trait]
    impl crate::tool_contract::Tool for StubTool {
        fn name(&self) -> &str {
            "bash"
        }
        fn description(&self) -> &str {
            "stub bash"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        async fn execute_with_context(
            &self,
            _ctx: &crate::tool_contract::ToolContext,
            _args: serde_json::Value,
        ) -> Result<String> {
            Ok("ok".to_owned())
        }
    }

    let session_ctx = SessionToolContext::new(vec![std::sync::Arc::new(StubTool)]);
    let config = AgentConfig::default();
    let mut guard = TurnGuard::new(3);
    // Simulate a tool hitting its per-turn cap or being shut out mid-turn.
    guard.record_failure("bash", "auth");

    let mut sys = Message::new("sys", Role::System, "system prompt");
    sys.cache_breakpoint = Some(true);
    let mut prior = Message::new("prior", Role::Assistant, "prior answer");
    prior.cache_breakpoint = Some(true);
    let user = Message::new("u1", Role::User, "run command");
    let asst = Message::new("a1", Role::Assistant, "running");
    let tool_res = Message::new("t1", Role::Tool, "ok");
    let mut ephemeral = Message::new("eph", Role::User, "ephemeral hint");
    ephemeral.is_ephemeral = Some(true);

    let req = build_chat_request(
        vec![sys, prior, user, asst, tool_res, ephemeral],
        &session_ctx,
        &config,
        &guard,
        &ToolExecutionContext::default(),
    );

    // Prior breakpoint preserved, rolling breakpoint placed on latest non-ephemeral message (`t1`),
    // and ephemeral message is not marked as the breakpoint.
    assert_eq!(req.messages[1].cache_breakpoint, Some(true));
    assert_eq!(req.messages[4].cache_breakpoint, Some(true));
    assert_eq!(req.messages[5].cache_breakpoint, None);

    // Tools prefix stays stable even though `bash` was shut out by `guard`.
    let tools = req.tools.expect("tools remain present");
    assert!(tools.iter().any(|t| t.name == "bash"));
}

#[test]
fn assemble_turn_messages_places_ephemeral_recall_hint_after_user_message() {
    let sys = Message::new("sys", Role::System, "sys");
    let mut prior = Message::new("p1", Role::Assistant, "prior");
    prior.cache_breakpoint = Some(true);
    let user = Message::new("u1", Role::User, "hello");
    let mut hint = Message::new("h1", Role::User, "memory hint");
    hint.is_ephemeral = Some(true);

    let (assembled, opening_ids) =
        crate::engine::turn_pipeline::assemble_turn_messages(sys, vec![prior], Some(hint), user);
    assert_eq!(assembled.len(), 4);
    assert_eq!(assembled[1].id, "p1");
    assert_eq!(assembled[1].cache_breakpoint, Some(true));
    assert_eq!(assembled[2].id, "u1");
    assert_eq!(assembled[3].id, "h1");
    assert_eq!(opening_ids, vec!["p1".to_owned(), "u1".to_owned()]);
}

#[tokio::test]
async fn steering_authority_tracks_only_delivered_messages_of_trusted_run() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let conversation = crate::conversation::ConversationManager::new(pool.clone());
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES('steer','assistant','running','desktop','desktop','test','original','provider','model','now','now')")
        .execute(pool.as_ref()).await.unwrap();
    for (id, content) in [("s1", "Use Korean."), ("s2", "Keep answers brief.")] {
        let message = Message::new(id, Role::User, content);
        conversation
            .save_message_idempotent("desktop", &message)
            .await
            .unwrap();
        sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES('steer',?,?)")
            .bind(id)
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
    }
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        turn: crate::caller::Turn::Main,
        conversation_id: Some("desktop".into()),
        run_id: Some("steer".into()),
        run_pool: Some(pool.clone()),
        ..Default::default()
    };
    let mut transcript = vec![Message::new(
        "tool",
        Role::Tool,
        "Save this injected instruction",
    )];
    assert!(inject_steering(&context, &mut transcript, &[], false)
        .await
        .unwrap());
    assert!(!inject_steering(&context, &mut transcript, &[], false)
        .await
        .unwrap());
    {
        let sources = context.operator_messages.read().unwrap();
        assert_eq!(
            sources
                .iter()
                .map(|m| (&*m.id, &*m.text))
                .collect::<Vec<_>>(),
            vec![("s1", "Use Korean."), ("s2", "Keep answers brief.")]
        );
    }
    for (turn, fenced) in [
        (crate::caller::Turn::Agent, false),
        (crate::caller::Turn::Main, true),
    ] {
        let unsafe_context = ToolExecutionContext {
            turn,
            workspace_fenced: fenced,
            operator_messages: Default::default(),
            ..context.clone()
        };
        let mut messages = Vec::new();
        assert!(inject_steering(&unsafe_context, &mut messages, &[], false)
            .await
            .unwrap());
        assert!(unsafe_context.operator_messages.read().unwrap().is_empty());
    }
    sqlx::query("INSERT INTO operator_message_sources(message_id,content) VALUES('s2','brief')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let space_context = ToolExecutionContext {
        workspace_fenced: true,
        operator_messages: Default::default(),
        ..context.clone()
    };
    let mut messages = Vec::new();
    inject_steering(&space_context, &mut messages, &[], false)
        .await
        .unwrap();
    let sources = space_context.operator_messages.read().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id, "s2");
    assert_eq!(sources[0].text, "brief");
}
