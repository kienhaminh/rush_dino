use super::*;

#[test]
fn comparison_survives_task_updates_but_pixels_never_reach_the_transcript() {
    let mut messages = vec![];
    for i in 0..5 {
        let mut image = Message::new(format!("call-{i}"), Role::Tool, "metadata");
        image.tool_image = Some(rushdino_common::models::ToolImage {
            data: Arc::from([i]),
            mime_type: "image/png",
            width: 1,
            height: 1,
        });
        messages.push(Message::new("assistant", Role::Assistant, ""));
        messages.push(image);
        retain_comparison_images(&mut messages);
    }
    messages.push(Message::new("next", Role::Tool, "task updated"));
    retain_comparison_images(&mut messages);
    assert_eq!(
        messages
            .iter()
            .filter_map(|m| m.tool_image.as_ref().map(|im| im.data[0]))
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    let transcript = completion_transcript(messages, vec![]);
    assert!(transcript.iter().all(|m| m.tool_image.is_none()));
    assert_eq!(transcript[9].content, "metadata");
    assert_eq!(transcript.last().unwrap().content, "task updated");
}

#[test]
fn tool_audio_is_one_call_only_and_does_not_displace_user_attachments() {
    let attachment = rushdino_common::models::UserAttachment::Audio {
        filename: "clip.mp3".into(),
        format: "mp3",
        mime_type: "audio/mpeg",
        data: Arc::from(&b"test audio bytes"[..]),
    };
    let mut user = Message::new("u", Role::User, "listen");
    user.attachments.push(attachment.clone());
    let mut tool = Message::new("call", Role::Tool, "metadata");
    tool.attachments.push(attachment);
    let mut history = vec![user, tool];
    let config = AgentConfig::default();
    let context = ToolExecutionContext::default();
    let first = build_chat_request(history.clone(), &[], &config, &context);
    clear_tool_audio(&mut history);
    let next = build_chat_request(history.clone(), &[], &config, &context);
    assert_eq!(first.messages[1].attachments.len(), 1);
    assert_eq!(next.messages[0].attachments.len(), 1);
    assert!(next.messages[1].attachments.is_empty());
    assert_eq!(next.messages[1].content, "metadata");
    let call = crate::tracing::LlmCall::start(&first, crate::tracing::Purpose::Chat);
    let analytics = call.analytics(None);
    assert_eq!(analytics["toolAudioCount"], 1);
    assert_eq!(analytics["userAttachmentCount"], 1);
    assert!(!format!("{first:?}").contains("test audio bytes"));
    assert!(completion_transcript(history, vec![])
        .iter()
        .all(|m| m.attachments.is_empty()));
}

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
        &session_ctx.active_definitions(),
        &config,
        &exec_ctx,
    );

    // Turn 2 Call 1: persisted Turn 1 messages + new user-2 (no ephemeral clock removed).
    let mut user_2 = Message::new("user-2", Role::User, "Summarize what you found.");
    user_2.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:35:00Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let turn_2_call_1 = build_chat_request(
        vec![sys, user_1, asst_1, tool_1, user_2],
        &session_ctx.active_definitions(),
        &config,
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
        &session_ctx.active_definitions(),
        &config,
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
fn handoff_is_visible_without_becoming_persisted_history() {
    let mut handoff = Message::new("handoff", Role::User, "context");
    handoff.is_ephemeral = Some(true);
    let (messages, ids) = crate::engine::turn_pipeline::assemble_turn_messages(
        Message::new("sys", Role::System, "identity"),
        vec![Message::new("prior", Role::Assistant, "reply"), handoff],
        Message::new("request", Role::User, "hello"),
    );
    assert_eq!(messages.last().unwrap().id, "request");
    assert_eq!(messages[2].id, "handoff");
    assert_eq!(ids, ["prior", "request"]);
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
        actor_is_main: true,
        turn: crate::caller::TurnAuthority::Operator,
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
        (crate::caller::TurnAuthority::Agent, false),
        (crate::caller::TurnAuthority::Operator, true),
    ] {
        let unsafe_context = ToolExecutionContext {
            turn,
            space_binding: if fenced {
                crate::space_binding::SpaceBinding::legacy_pinned("m-fenced", "/tmp/fenced")
            } else {
                crate::space_binding::SpaceBinding::None
            },
            desktop_turn: true,
            desktop_cli_closed: Default::default(),
            operator_messages: Default::default(),
            ..context.clone()
        };
        let mut messages = Vec::new();
        let injected = inject_steering(&unsafe_context, &mut messages, &[], false)
            .await
            .unwrap();
        // A fenced operator turn receives the text without gaining authority.
        // An ordinary bot turn cannot consume operator steering at all.
        assert_eq!(injected, turn == crate::caller::TurnAuthority::Operator);
        assert_eq!(messages.len(), if injected { 2 } else { 0 });
        assert!(unsafe_context.operator_messages.read().unwrap().is_empty());
        assert_eq!(unsafe_context.desktop_cli_closed.get().is_some(), fenced);
    }
    let space_context = ToolExecutionContext {
        mission_id: Some("space-file-note".into()),
        space_binding: crate::space_binding::SpaceBinding::desktop("space-file-note"),
        operator_messages: Default::default(),
        ..context.clone()
    };
    inject_steering(&space_context, &mut Vec::new(), &[], false)
        .await
        .unwrap();
    assert_eq!(space_context.operator_messages.read().unwrap().len(), 2);
}

#[test]
fn desktop_file_content_is_dropped_from_archived_and_final_messages() {
    let mut calls = Message::new("assistant", Role::Assistant, "");
    calls.tool_calls = Some(vec![
        rushdino_common::models::ToolCall {
            id: "read".into(),
            name: "space".into(),
            arguments: serde_json::json!({"action":"local_job_status"}),
        },
        rushdino_common::models::ToolCall {
            id: "write".into(),
            name: "space".into(),
            arguments: serde_json::json!({"action":"write_file","path":"note.md","content":"unique-payload"}),
        },
        rushdino_common::models::ToolCall {
            id: "save".into(),
            name: "artifact".into(),
            arguments: serde_json::json!({"path":"saved.md","content":"unique-payload"}),
        },
    ]);
    calls.anthropic_content = Some(vec![
        serde_json::json!({"type":"tool_use","name":"space","input":{"content":"unique-payload","path":"note.md"}}),
        serde_json::json!({"type":"tool_use","name":"artifact","input":{"content":"unique-payload","path":"saved.md"}}),
    ]);
    let history = completion_transcript(
        vec![
            Message::new("read", Role::Tool, "text:unique-payload"),
            Message::new("other", Role::Tool, "text:unrelated"),
        ],
        vec![calls],
    );
    let raw = serde_json::to_string(&history).unwrap();
    assert!(!raw.contains("unique-payload"));
    assert!(raw.contains("note.md") && raw.contains("saved.md") && raw.contains("text:unrelated"));
}

#[test]
fn isolated_task_uses_restricted_cli_even_without_channel_metadata() {
    let ctx = ToolExecutionContext {
        trigger: crate::runtime_context::RunTrigger::Task,
        turn: crate::caller::TurnAuthority::Background,
        ..Default::default()
    };
    for bridge in [true, false] {
        assert_eq!(cli_sandbox(&ctx, bridge), CliSandbox::ChannelRestricted);
    }
}

#[test]
fn read_only_playbook_isolates_provider_plugins_with_or_without_bridge() {
    let ctx = ToolExecutionContext {
        read_only: true,
        workspace_override: Some("/tmp/example".into()),
        ..Default::default()
    };
    for bridge in [true, false] {
        assert_eq!(cli_sandbox(&ctx, bridge), CliSandbox::ChannelRestricted);
    }
}

#[test]
fn artifact_chat_disables_provider_shell_with_or_without_bridge() {
    let ctx = ToolExecutionContext {
        mission_id: Some("space-file-notes".into()),
        space_binding: crate::space_binding::SpaceBinding::desktop("space-file-notes"),
        workspace_override: Some("/tmp/example".into()),
        ..Default::default()
    };
    for bridge in [true, false] {
        assert_eq!(cli_sandbox(&ctx, bridge), CliSandbox::ChannelRestricted);
    }
}
