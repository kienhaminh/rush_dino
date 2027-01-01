use serde_json::json;

use crate::models::{
    AgentSummary, ChatMessage, ChatRole, ConversationSummary, RichContent, RichContentBlock,
    TeamMessage, TextFormat, ToolCall,
};

use super::helpers::*;

fn make_msg(id: &str, role: ChatRole, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.to_owned(),
        role,
        content: content.to_owned(),
        tool_calls: None,
        rich_content: None,
        thinking: None,
        created_at: Some("2026-11-29T10:15:00Z".to_owned()),
        trace_id: None,
    }
}

fn make_conv(id: &str, title: Option<&str>, source: &str) -> ConversationSummary {
    ConversationSummary {
        id: id.to_owned(),
        title: title.map(str::to_owned),
        owner_id: None,
        source: source.to_owned(),
        kind: "chat".to_owned(),
        created_at: None,
        updated_at: Some("2026-11-29T10:15:00Z".to_owned()),
        parent_id: None,
    }
}

fn make_agent(id: &str, name: &str) -> AgentSummary {
    AgentSummary {
        id: id.to_owned(),
        slug: String::new(),
        is_main: false,
        name: name.to_owned(),
        emoji: String::new(),
        workspace: String::new(),
        description: format!("{name} description"),
        system_prompt: String::new(),
        inbox_enabled: false,
        data_capable: false,
        temperament: None,
        color: None,
        avatar: None,
        team_role: None,
        model_tier: None,
        profile_id: None,
        model: None,
        effort: None,
        resolved_model: None,
        model_source: None,
        mood: Default::default(),
        active_task: None,
        activity: None,
        current_step: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome_at: None,
        last_direct_message: None,
    }
}

#[test]
fn groups_consecutive_assistant_and_tool_messages_between_user_turns() {
    let mut assistant_call = make_msg("a1", ChatRole::Assistant, "");
    assistant_call.tool_calls = Some(vec![ToolCall {
        id: "tc1".to_owned(),
        name: "shell".to_owned(),
        arguments: json!({"command": "ls"}),
    }]);
    let tool_res = make_msg("t1", ChatRole::Tool, "Cargo.toml");
    let mut assistant_reply = make_msg("a2", ChatRole::Assistant, "Found `Cargo.toml`.");
    assistant_reply.thinking = Some("Checking workspace files".to_owned());
    assistant_reply.trace_id = Some("trace-42".to_owned());

    let turns = group_messages_into_turns(&[
        make_msg("u1", ChatRole::User, "List files"),
        assistant_call,
        tool_res,
        assistant_reply,
        make_msg("u2", ChatRole::User, "Thanks"),
    ]);

    assert_eq!(turns.len(), 3);
    assert!(matches!(turns[0], TranscriptTurn::User(_)));
    let TranscriptTurn::Agent(agent) = &turns[1] else {
        panic!("expected agent turn");
    };
    assert_eq!(agent.step_count, 1);
    assert_eq!(agent.replies.len(), 1);
    assert_eq!(agent.thinking, vec!["Checking workspace files"]);
    assert_eq!(agent.tool_activities.len(), 2);
    assert_eq!(agent.trace_id.as_deref(), Some("trace-42"));
    assert_eq!(agent.combined_text(), "Found `Cargo.toml`.");
    assert!(matches!(turns[2], TranscriptTurn::User(_)));
}

#[test]
fn filters_conversations_case_insensitively_across_title_id_and_source() {
    let list = vec![
        make_conv("desktop", Some("Daily Standup"), "desktop"),
        make_conv("session-abc", None, "telegram"),
        make_conv("inbox-reviewer", Some("Code Review"), "agent"),
    ];

    assert_eq!(filter_conversations(&list, "").len(), 3);
    let standup = filter_conversations(&list, "STANDUP");
    assert_eq!(standup.len(), 1);
    assert_eq!(standup[0].id, "desktop");

    let tg = filter_conversations(&list, "tele");
    assert_eq!(tg.len(), 1);
    assert_eq!(tg[0].id, "session-abc");

    let by_id = filter_conversations(&list, "inbox-rev");
    assert_eq!(by_id.len(), 1);
    assert_eq!(by_id[0].id, "inbox-reviewer");
}

#[test]
fn builds_bot_options_with_main_first() {
    let agents = vec![
        make_agent("researcher", "Zeta Researcher"),
        make_agent("lead", "Alpha Lead"),
        make_agent("helper", "Beta Helper"),
        make_agent("main", "RushDino"),
    ];

    let opts = build_bot_options(&agents);
    assert_eq!(opts.len(), 4);
    assert_eq!(opts[0].id, "main");
    assert!(opts[0].is_main);
    assert_eq!(opts[1].id, "lead");
    assert_eq!(opts[2].id, "helper");
    assert_eq!(opts[3].id, "researcher");
}

#[test]
fn offline_transcript_keeps_the_peer_selected_for_the_restored_draft() {
    let bot = active_bot_option(&build_bot_options(&[]), Some("draft-peer"));
    assert_eq!(bot.id, "draft-peer");
    assert_eq!(bot.name, "draft-peer");
    assert!(!bot.is_main);
}

#[test]
fn markdown_fallback_uses_rich_content_then_fallback_text_then_content() {
    let mut msg = make_msg("m1", ChatRole::Assistant, "plain content");
    msg.rich_content = Some(RichContent {
        fallback_text: "fallback text".to_owned(),
        blocks: vec![RichContentBlock::FormattedText {
            text: "**formatted**".to_owned(),
            format: TextFormat::Markdown,
        }],
    });
    assert_eq!(renderable_message_markdown(&msg), "**formatted**");

    msg.rich_content = Some(RichContent {
        fallback_text: "only fallback".to_owned(),
        blocks: Vec::new(),
    });
    assert_eq!(renderable_message_markdown(&msg), "only fallback");

    msg.rich_content = None;
    assert_eq!(renderable_message_markdown(&msg), "plain content");
}

#[test]
fn paginate_turns_keeps_tail_and_reports_hidden_count() {
    let turns: Vec<TranscriptTurn> = (0..5)
        .map(|i| TranscriptTurn::User(make_msg(&format!("u{i}"), ChatRole::User, "hi")))
        .collect();
    let (hidden, visible) = paginate_turns(&turns, 3);
    assert_eq!(hidden, 2);
    assert_eq!(visible.len(), 3);
    assert_eq!(visible[0].id(), "u2");
}

fn make_team_msg(id: &str, from: &str, to: &str, created_at: &str) -> TeamMessage {
    TeamMessage {
        id: id.to_owned(),
        from_agent: from.to_owned(),
        to_agent: to.to_owned(),
        content: format!("msg {id}"),
        read: false,
        created_at: created_at.to_owned(),
        state: "processed".to_owned(),
        reply_to_message_id: None,
        failure_reason: None,
        kind: None,
        mission_id: None,
        loop_id: None,
        rich_content: None,
    }
}

#[test]
fn peer_transcript_excludes_outside_channel_messages() {
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan};

    const CHAT: &str = "channel:6c81ed5f-348c-419a-8be2-22c0b32d31ae";
    let outside = vec![
        make_team_msg("from-chat", CHAT, "architect", "2026-11-29T10:00:11Z"),
        make_team_msg(
            "architect-answer",
            "architect",
            CHAT,
            "2026-11-29T10:00:12Z",
        ),
    ];
    for item in &outside {
        assert!(involves_outside_chat(item), "{}", item.id);
        assert!(!shows_in_peer_chat(item), "{}", item.id);
    }

    // The peer's chat keeps the operator's exchange and drops outside-channel traffic.
    let architect = make_agent("architect", "Architect");
    let options = build_bot_options(std::slice::from_ref(&architect));
    let peer = &active_bot_option(&options, Some("architect"));
    let mut direct = vec![
        make_team_msg("ask", "operator", "architect", "2026-11-29T10:00:01Z"),
        make_team_msg("answer", "architect", "operator", "2026-11-29T10:00:02Z"),
    ];
    direct.extend(outside);
    let plan = build_transcript_plan(
        peer,
        &[],
        &direct,
        std::slice::from_ref(&architect),
        None,
        &[],
        60,
        false,
        false,
    );
    let shown: Vec<&str> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::PeerOperatorMessage { .. } => Some("operator"),
            TranscriptRow::PeerBotReply { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, ["operator", "answer"]);
}

#[test]
fn transcript_plan_sync_preserves_viewport_anchor_on_prepend_and_remeasures_streaming_tail() {
    use crate::models::ChatRole;
    use crate::views::chat::transcript::{
        ListSyncPlan, TranscriptRow, build_transcript_plan, plan_list_sync,
    };

    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let history = vec![
        make_msg("u1", ChatRole::User, "first"),
        make_msg("a1", ChatRole::Assistant, "reply 1"),
        make_msg("u2", ChatRole::User, "second"),
        make_msg("a2", ChatRole::Assistant, "reply 2"),
    ];

    let initial = build_transcript_plan(main_bot, &history, &[], &[], None, &[], 2, false, false);
    assert!(matches!(
        initial.rows[0],
        TranscriptRow::LoadOlder { hidden_turns: 2 }
    ));

    // Streaming delta updates last assistant message without changing keys -> Remeasure tail.
    let mut streamed = history.clone();
    streamed[3].content.push_str(" more streamed tokens");
    let after_stream =
        build_transcript_plan(main_bot, &streamed, &[], &[], None, &[], 2, false, false);
    assert_eq!(initial.keys, after_stream.keys);
    assert!(matches!(
        plan_list_sync(
            &initial.keys,
            initial.tail_fp,
            &after_stream.keys,
            after_stream.tail_fp
        ),
        ListSyncPlan::Remeasure(_)
    ));

    // Expanding visible_turn_limit prepends earlier turns -> PrependAndTail keeps anchor aligned.
    let expanded =
        build_transcript_plan(main_bot, &streamed, &[], &[], None, &[], 10, false, false);
    assert_eq!(
        plan_list_sync(
            &after_stream.keys,
            after_stream.tail_fp,
            &expanded.keys,
            expanded.tail_fp
        ),
        ListSyncPlan::PrependAndTail {
            old_prefix: 2,
            new_prefix: 3,
            tail_range: None,
            remeasure: None,
        }
    );
}

#[test]
fn transcript_plan_precomputes_shared_string_markdown_and_surfaces_server_older_cursor() {
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan_with_older};

    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let long_markdown = "**world** with enough length to allocate a heap-backed SharedString";
    let history = vec![
        make_msg("u1", ChatRole::User, "hello"),
        make_msg("a1", ChatRole::Assistant, long_markdown),
    ];

    let plan = build_transcript_plan_with_older(
        main_bot,
        &history,
        &[],
        &[],
        None,
        None,
        &[],
        60,
        false,
        false,
        true,
        &mut Default::default(),
    );
    assert!(matches!(
        plan.rows[0],
        TranscriptRow::LoadOlder { hidden_turns: 0 }
    ));

    let agent_row = plan
        .rows
        .iter()
        .find_map(|row| match row {
            TranscriptRow::MainAgentTurn { replies, .. } => Some(replies),
            _ => None,
        })
        .expect("agent row");
    assert_eq!(agent_row.len(), 1);
    assert_eq!(agent_row[0].markdown.as_ref(), long_markdown);
    // Cloning heap-backed SharedString preserves exact underlying pointer for gpui-base fast-path.
    assert_eq!(
        agent_row[0].markdown.clone().as_ptr(),
        agent_row[0].markdown.as_ptr()
    );
}

#[test]
fn run_just_spoke_ignores_progress_notifications_and_active_steps() {
    use crate::client::LiveStreamDraft;
    use crate::models::{ChatRole, ConversationRun, RunPlanStep};
    use crate::views::chat::transcript::{
        TranscriptRow, build_transcript_plan_with_older, run_just_spoke,
    };

    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let mut run = ConversationRun {
        id: "r1".to_owned(),
        state: "running".to_owned(),
        error: None,
        title: None,
        active_tool: None,
        provider: None,
        model: None,
        conversation_id: None,
        abort_requested: None,
        trace_id: Some("t1".to_owned()),
        plan: Vec::new(),
    };
    let draft = LiveStreamDraft {
        run_id: "r1".to_owned(),
        text: "Hello wor".to_owned(),
        thinking: String::new(),
    };

    let asked = vec![make_msg("u1", ChatRole::User, "hello")];
    let writing = build_transcript_plan_with_older(
        main_bot,
        &asked,
        &[],
        &[],
        Some(&run),
        Some(&draft),
        &[],
        60,
        false,
        false,
        false,
        &mut Default::default(),
    );
    assert!(matches!(
        writing.rows.last(),
        Some(TranscriptRow::MainUserTurn { .. })
    ));
    assert!(!run_just_spoke(&run, &asked));

    // A progress notification keeps the pinned status visible while the run continues.
    let mut notif = make_msg(
        "notification:send_user:r1:1",
        ChatRole::Assistant,
        "Checking files",
    );
    notif.trace_id = Some("t1".to_owned());
    let with_notif = vec![asked[0].clone(), notif];
    assert!(
        !run_just_spoke(&run, &with_notif),
        "progress notifications must not hide the live status bar"
    );

    // A canonical assistant message hides the status bar only once no tool or plan step is active.
    let mut canonical = make_msg("msg-1", ChatRole::Assistant, "Hello world");
    canonical.trace_id = Some("t1".to_owned());
    let answered = vec![asked[0].clone(), canonical];
    assert!(run_just_spoke(&run, &answered));

    run.plan.push(RunPlanStep {
        title: "Validating tests".to_owned(),
        status: "in_progress".to_owned(),
    });
    assert!(
        !run_just_spoke(&run, &answered),
        "an active step keeps the pinned status visible"
    );

    run.plan.clear();
    run.active_tool = Some("read".to_owned());
    assert!(
        !run_just_spoke(&run, &answered),
        "an active tool keeps the pinned status visible"
    );
}

#[test]
fn peer_transcript_includes_computer_and_question_requests() {
    use super::transcript::{TranscriptRow, build_transcript_plan};

    let agent = make_agent("builder", "Builder");
    let options = build_bot_options(std::slice::from_ref(&agent));
    let peer = active_bot_option(&options, Some("builder"));
    let request = |id: &str, computer: serde_json::Value| {
        serde_json::from_value(json!({
            "requestId": id, "agentId": "builder", "conversationId": "bot:builder",
            "computer": computer,
            "payload": {"spec": {"title": "Continue?", "fields": []}}
        }))
        .unwrap()
    };
    let requests = vec![
        request("computer", json!({"kind": "capabilities"})),
        request("question", serde_json::Value::Null),
    ];
    let plan = build_transcript_plan(&peer, &[], &[], &[agent], None, &requests, 60, false, false);
    let shown: Vec<_> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::PendingInputRequest { request, .. } => Some(request.request_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, ["computer", "question"]);
}

#[test]
fn uuid_main_uses_home_and_peers_keep_uuid_identity() {
    let mut main = make_agent("11111111-1111-1111-1111-111111111111", "Dino");
    main.is_main = true;
    main.slug = "main".into();
    let mut peer = make_agent("22222222-2222-2222-2222-222222222222", "Builder");
    peer.slug = "builder".into();
    let agents = vec![main.clone(), peer.clone()];
    let options = build_bot_options(&agents);
    assert_eq!(options.len(), 2);
    assert!(options[0].is_main);
    assert_eq!(options[0].id, "main");
    assert_eq!(options[1].id, peer.id);
    assert_eq!(crate::models::agent_display_name("main", &agents), "Dino");
    assert_eq!(
        crate::models::agent_display_name(&peer.id, &agents),
        "Builder"
    );
    assert_eq!(
        crate::models::agent_display_name("33333333-3333-4333-8333-333333333333", &agents),
        "Deleted bot"
    );
    assert_eq!(crate::models::team_order(&agents, &[&peer])[0].1, 1);
    assert_eq!(
        super::bot_form::new_bot_id("Builder", &agents).as_deref(),
        Some("builder-2")
    );
}

#[test]
fn agent_response_accepts_legacy_and_uuid_identity() {
    let old: AgentSummary =
        serde_json::from_value(serde_json::json!({"id": "main", "name": "Dino"})).unwrap();
    assert!(old.is_main());
    assert_eq!(old.mention_slug(), "main");
    let new: AgentSummary = serde_json::from_value(serde_json::json!({
        "id": "11111111-1111-1111-1111-111111111111", "slug": "main", "name": "Dino", "isMain": true
    }))
    .unwrap();
    assert!(new.is_main());
    assert!(new.matches_id("main"));
    assert_eq!(new.mention_slug(), "main");
}

#[test]
fn live_chat_paces_main_replies_and_peer_rows_but_opens_history_immediately() {
    use super::motion::ReplyPacer;
    use super::transcript::{TranscriptRow, build_transcript_plan_with_older};
    let designer: AgentSummary = serde_json::from_value(serde_json::json!({
        "id":"designer", "slug":"designer", "name":"Designer", "isMain":false
    }))
    .unwrap();
    let bots = build_bot_options(&[designer]);
    let main = ["a", "b", "c"].map(|id| make_msg(id, ChatRole::Assistant, id));
    let peer =
        ["a", "b", "c"].map(|id| make_team_msg(id, "designer", "operator", "2026-11-29T10:00:10Z"));
    for bot in &bots[..2] {
        let plan = |pacer: &mut ReplyPacer| {
            let plan = build_transcript_plan_with_older(
                bot,
                &main,
                &peer,
                &[],
                None,
                None,
                &[],
                60,
                false,
                false,
                false,
                pacer,
            );
            let expected = match (bot.is_main, pacer.wake_at.is_some()) {
                (true, true) => "a",
                (true, false) => "c",
                (false, true) => "msg a",
                (false, false) => "msg c",
            };
            assert_eq!(
                super::roster::displayed_preview(&plan.rows).as_deref(),
                Some(expected)
            );
            plan.rows
                .iter()
                .map(|row| match row {
                    TranscriptRow::MainAgentTurn { replies, .. } => replies.len(),
                    TranscriptRow::PeerBotReply { .. } => 1,
                    _ => 0,
                })
                .sum::<usize>()
        };
        let mut live = ReplyPacer::default();
        live.visible(&[], std::time::Instant::now(), |_| unreachable!());
        assert_eq!(plan(&mut live), 1);
        assert!(live.wake_at.is_some());
        let mut reopened = ReplyPacer::default();
        assert_eq!(plan(&mut reopened), 3);
        assert!(reopened.wake_at.is_none());
    }
}

#[test]
fn slack_rows_group_consecutive_same_sender_and_reset_on_gap_or_day_change() {
    use chrono::{Local, TimeZone as _};

    use super::transcript::{TranscriptRow, build_transcript_plan};

    let local_iso = |year: i32, month: u32, day: u32, hour: u32, min: u32| -> String {
        Local
            .with_ymd_and_hms(year, month, day, hour, min, 0)
            .single()
            .expect("valid local datetime")
            .to_rfc3339()
    };

    let bots = build_bot_options(&[make_agent("designer", "Mica")]);
    let main_bot = active_bot_option(&bots, None);
    let peer_bot = active_bot_option(&bots, Some("designer"));

    let mut u1 = make_msg("u1", ChatRole::User, "First");
    u1.created_at = Some(local_iso(2026, 11, 29, 10, 0));
    let mut u2 = make_msg("u2", ChatRole::User, "Second quickly");
    u2.created_at = Some(local_iso(2026, 11, 29, 10, 2));
    let mut u3 = make_msg("u3", ChatRole::User, "Third after gap");
    u3.created_at = Some(local_iso(2026, 11, 29, 10, 10));
    let mut a1 = make_msg("a1", ChatRole::Assistant, "Reply");
    a1.created_at = Some(local_iso(2026, 11, 29, 10, 11));
    let mut u4 = make_msg("u4", ChatRole::User, "Next day");
    u4.created_at = Some(local_iso(2026, 11, 30, 9, 0));
    let mut u5 = make_msg("u5", ChatRole::User, "Next day follow-up");
    u5.created_at = Some(local_iso(2026, 11, 30, 9, 3));

    let main_plan = build_transcript_plan(
        &main_bot,
        &[u1, u2, u3, a1, u4, u5],
        &[],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );
    let main_flags: Vec<(&str, bool)> = main_plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::MainUserTurn { id, compact, .. } => Some((id.as_str(), *compact)),
            TranscriptRow::MainAgentTurn {
                turn_id, compact, ..
            } => Some((turn_id.as_str(), *compact)),
            _ => None,
        })
        .collect();
    assert_eq!(
        main_flags,
        vec![
            ("u1", false),
            ("u2", true),
            ("u3", false),
            ("a1", false),
            ("u4", false),
            ("u5", true),
        ]
    );
    assert_eq!(
        main_plan
            .rows
            .iter()
            .filter(|r| matches!(r, TranscriptRow::DayDivider(_)))
            .count(),
        2
    );

    let peer_plan = build_transcript_plan(
        &peer_bot,
        &[],
        &[
            make_team_msg(
                "p1",
                "operator",
                "designer",
                &local_iso(2026, 11, 29, 10, 0),
            ),
            make_team_msg(
                "p2",
                "operator",
                "designer",
                &local_iso(2026, 11, 29, 10, 2),
            ),
            make_team_msg(
                "p3",
                "designer",
                "operator",
                &local_iso(2026, 11, 29, 10, 3),
            ),
            make_team_msg(
                "p4",
                "designer",
                "operator",
                &local_iso(2026, 11, 29, 10, 4),
            ),
            make_team_msg(
                "p5",
                "designer",
                "operator",
                &local_iso(2026, 11, 29, 10, 12),
            ),
        ],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );
    let peer_flags: Vec<(&str, bool)> = peer_plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::PeerOperatorMessage { id, compact, .. } => Some((id.as_str(), *compact)),
            TranscriptRow::PeerBotReply { id, compact, .. } => Some((id.as_str(), *compact)),
            _ => None,
        })
        .collect();
    assert_eq!(
        peer_flags,
        vec![
            ("p1", false),
            ("p2", true),
            ("p3", false),
            ("p4", true),
            ("p5", false),
        ]
    );
}

#[test]
fn starts_message_group_triggers_on_sender_change_or_pause() {
    use super::transcript::{TranscriptRow, build_transcript_plan, starts_message_group};

    let main_id = "main";
    let main_agent: AgentSummary = serde_json::from_value(serde_json::json!({
        "id": main_id,
        "slug": "main",
        "name": "Zulius",
        "isMain": true
    }))
    .unwrap();
    let ethan = make_agent("ethan", "Ethan");
    let agents = vec![main_agent, ethan];
    let options = build_bot_options(&agents);
    let main_bot = active_bot_option(&options, Some("main"));
    let peer_bot = active_bot_option(&options, Some("ethan"));

    let mut u1 = make_msg("u1", ChatRole::User, "Hello");
    u1.created_at = Some("2026-11-29T10:00:00Z".to_owned());
    let mut a1 = make_msg("a1", ChatRole::Assistant, "Hi there");
    a1.created_at = Some("2026-11-29T10:01:00Z".to_owned());
    let mut u2 = make_msg("u2", ChatRole::User, "First follow-up");
    u2.created_at = Some("2026-11-29T10:02:00Z".to_owned());
    let mut u3 = make_msg("u3", ChatRole::User, "Compact follow-up");
    u3.created_at = Some("2026-11-29T10:04:00Z".to_owned());
    let mut u4 = make_msg("u4", ChatRole::User, "Later message");
    u4.created_at = Some("2026-11-29T10:15:00Z".to_owned());
    let mut a2 = make_msg("a2", ChatRole::Assistant, "Done");
    a2.created_at = Some("2026-11-29T10:17:00Z".to_owned());

    let main_plan = build_transcript_plan(
        &main_bot,
        &[u1, a1, u2, u3, u4, a2],
        &[],
        &agents,
        None,
        &[],
        60,
        false,
        false,
    );

    let main_groups: Vec<(&str, bool)> = main_plan
        .rows
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let prev = ix.checked_sub(1).and_then(|i| main_plan.rows.get(i));
            let label = match row {
                TranscriptRow::DayDivider(_) => "day",
                TranscriptRow::MainUserTurn { id, .. } => id.as_str(),
                TranscriptRow::MainAgentTurn { .. } => "agent",
                _ => "other",
            };
            (label, starts_message_group(prev, row))
        })
        .collect();

    assert_eq!(
        main_groups,
        vec![
            ("day", false),
            ("u1", false),
            ("agent", true),
            ("u2", true),
            ("u3", false),
            ("u4", true),
            ("agent", true),
        ]
    );

    let peer_op = make_team_msg("p-op", "operator", "ethan", "2026-11-29T10:00:00Z");
    let peer_b1 = make_team_msg("p-b1", "ethan", "operator", "2026-11-29T10:01:00Z");
    let peer_b2 = make_team_msg("p-b2", "ethan", "operator", "2026-11-29T10:03:00Z");
    let peer_b3 = make_team_msg("p-b3", "ethan", "operator", "2026-11-29T10:04:00Z");
    let peer_b4 = make_team_msg("p-b4", "ethan", "operator", "2026-11-29T10:15:00Z");

    let peer_plan = build_transcript_plan(
        &peer_bot,
        &[],
        &[peer_op, peer_b1, peer_b2, peer_b3, peer_b4],
        &agents,
        None,
        &[],
        60,
        false,
        false,
    );

    let peer_groups: Vec<(&str, bool)> = peer_plan
        .rows
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let prev = ix.checked_sub(1).and_then(|i| peer_plan.rows.get(i));
            let label = match row {
                TranscriptRow::DayDivider(_) => "day",
                TranscriptRow::PeerOperatorMessage { id, .. } => id.as_str(),
                TranscriptRow::PeerBotReply { id, .. } => id.as_str(),
                _ => "other",
            };
            (label, starts_message_group(prev, row))
        })
        .collect();

    assert_eq!(
        peer_groups,
        vec![
            ("day", false),
            ("p-op", false),
            ("p-b1", true),
            ("p-b2", false),
            ("p-b3", false),
            ("p-b4", true),
        ]
    );
}
