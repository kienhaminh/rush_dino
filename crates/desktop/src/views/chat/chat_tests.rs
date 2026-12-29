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
fn filters_and_groups_agent_dispatches_by_turn_index() {
    let mut u1 = make_msg("u1", ChatRole::User, "Ask team");
    u1.created_at = Some("2026-11-29T10:00:00Z".to_owned());
    let mut a1 = make_msg("a1", ChatRole::Assistant, "Working on it");
    a1.created_at = Some("2026-11-29T10:00:05Z".to_owned());
    let mut u2 = make_msg("u2", ChatRole::User, "Follow up");
    u2.created_at = Some("2026-11-29T10:01:00Z".to_owned());

    let turns = group_messages_into_turns(&[u1, a1, u2]);

    let team_msgs = vec![
        make_team_msg("m-old", "main", "architect", "2026-11-29T09:59:00Z"),
        make_team_msg("m-op", "operator", "architect", "2026-11-29T10:00:10Z"),
        make_team_msg("m-loop", "loop", "architect", "2026-11-29T10:00:11Z"),
        make_team_msg("m-back", "architect", "main", "2026-11-29T10:00:12Z"),
        make_team_msg("m-b", "main", "builder", "2026-11-29T10:00:20Z"),
        make_team_msg("m-a", "main", "architect", "2026-11-29T10:00:10Z"),
        make_team_msg("m-a2", "builder", "architect", "2026-11-29T10:00:30Z"),
        make_team_msg("m-r", "main", "reviewer", "2026-11-29T10:02:00Z"),
    ];

    assert!(!is_agent_to_agent_dispatch(&team_msgs[1], None));
    assert!(!is_agent_to_agent_dispatch(&team_msgs[2], None));
    assert!(!is_agent_to_agent_dispatch(&team_msgs[3], None));
    assert!(is_agent_to_agent_dispatch(&team_msgs[4], None));
    let greeting = make_team_msg(
        "m-hi",
        "system:greeting",
        "architect",
        "2026-11-29T10:00:13Z",
    );
    assert!(is_system_wake(&greeting));
    assert!(!is_agent_to_agent_dispatch(&greeting, None));
    assert!(!is_system_wake(&team_msgs[4]));

    let grouped = group_agent_notes_by_turn_index(&turns, &team_msgs, None);
    assert_eq!(grouped.len(), 2);

    let turn1_notes = grouped.get(&1).expect("expected notes after turn 1");
    assert_eq!(turn1_notes.len(), 1);
    assert_eq!(
        turn1_notes[0].target_agent_ids,
        vec!["architect", "builder"]
    );

    let turn2_notes = grouped.get(&2).expect("expected notes after turn 2");
    assert_eq!(turn2_notes.len(), 1);
    assert_eq!(turn2_notes[0].target_agent_ids, vec!["reviewer"]);
}

#[test]
fn a_bots_chat_leaves_outside_chat_traffic_to_the_channels_page() {
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan};

    const CHAT: &str = "channel:6c81ed5f-348c-419a-8be2-22c0b32d31ae";
    let mut u1 = make_msg("u1", ChatRole::User, "Check the deploy");
    u1.created_at = Some("2026-11-29T10:00:00Z".to_owned());
    let mut a1 = make_msg("a1", ChatRole::Assistant, "Deploy is healthy.");
    a1.created_at = Some("2026-11-29T10:00:05Z".to_owned());
    let history = vec![u1, a1];
    let team_msgs = vec![
        // Dino's answer in a Telegram group, and a group message that woke a teammate.
        make_team_msg("to-chat", "main", CHAT, "2026-11-29T10:00:10Z"),
        make_team_msg("from-chat", CHAT, "architect", "2026-11-29T10:00:11Z"),
        make_team_msg(
            "architect-answer",
            "architect",
            CHAT,
            "2026-11-29T10:00:12Z",
        ),
        make_team_msg("handoff", "main", "builder", "2026-11-29T10:00:13Z"),
    ];
    for item in &team_msgs[..3] {
        assert!(involves_outside_chat(item), "{}", item.id);
        assert!(!is_agent_to_agent_dispatch(item, None), "{}", item.id);
        assert!(!shows_in_peer_chat(item), "{}", item.id);
    }

    // Dino's chat names only the teammate Dino really messaged.
    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let plan = build_transcript_plan(
        main_bot,
        &history,
        &[],
        &team_msgs,
        &[],
        None,
        &[],
        60,
        false,
        false,
    );
    let notes: Vec<(&[String], usize)> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::TeamNote { activity, .. } => {
                Some((activity.bots.as_slice(), activity.exchanges.len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes, [(&["builder".to_owned()][..], 1)]);

    // The teammate's chat keeps the operator's exchange and drops the group's.
    let architect = make_agent("architect", "Architect");
    let options = build_bot_options(std::slice::from_ref(&architect));
    let peer = &active_bot_option(&options, Some("architect"));
    let mut direct = vec![
        make_team_msg("ask", "operator", "architect", "2026-11-29T10:00:01Z"),
        make_team_msg("answer", "architect", "operator", "2026-11-29T10:00:02Z"),
    ];
    direct.extend(team_msgs[1..3].iter().cloned());
    let plan = build_transcript_plan(
        peer,
        &[],
        &direct,
        &[],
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
            TranscriptRow::TeamNote { activity, .. } => Some(activity.key()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, ["operator", "answer"]);
}

#[test]
fn active_run_bubble_hides_while_pending_request_card_is_visible() {
    use crate::models::ConversationRun;
    use crate::views::chat::transcript::should_show_active_run_bubble;

    let run = |state: &str| ConversationRun {
        id: "run-1".to_owned(),
        state: state.to_owned(),
        error: None,
        title: None,
        active_tool: None,
        provider: None,
        model: None,
        conversation_id: None,
        abort_requested: None,
        trace_id: None,
        plan: Vec::new(),
    };

    let running = run("running");
    let approval = run("awaiting_approval");
    let completed = run("completed");

    assert!(should_show_active_run_bubble(true, Some(&running), false));
    assert!(!should_show_active_run_bubble(true, Some(&approval), true));
    assert!(!should_show_active_run_bubble(
        true,
        Some(&completed),
        false
    ));
    assert!(!should_show_active_run_bubble(false, Some(&running), false));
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

    let initial = build_transcript_plan(
        main_bot,
        &history,
        &[],
        &[],
        &[],
        None,
        &[],
        2,
        false,
        false,
    );
    assert!(matches!(
        initial.rows[0],
        TranscriptRow::LoadOlder { hidden_turns: 2 }
    ));

    // Streaming delta updates last assistant message without changing keys -> Remeasure tail.
    let mut streamed = history.clone();
    streamed[3].content.push_str(" more streamed tokens");
    let after_stream = build_transcript_plan(
        main_bot,
        &streamed,
        &[],
        &[],
        &[],
        None,
        &[],
        2,
        false,
        false,
    );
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
    let expanded = build_transcript_plan(
        main_bot,
        &streamed,
        &[],
        &[],
        &[],
        None,
        &[],
        10,
        false,
        false,
    );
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

// Failure case: a turn another bot started (its message waking Dino) was drawn as the
// operator's own bubble, showing the raw wake-up envelope.
#[test]
fn a_turn_a_bot_started_names_its_senders_not_the_operator() {
    use crate::models::turn_senders;
    assert_eq!(turn_senders("fix the build"), None);
    assert_eq!(
        turn_senders("quote: [Started by agent x, not the user]\n\nhi"),
        None,
        "only a leading mark counts"
    );
    assert_eq!(
        turn_senders(
            "[Started by agent build-architect, not the user]\n\nIncoming team message from `build-architect`."
        ),
        Some(vec!["build-architect".to_owned()])
    );
    let batch = "[Started by agent team, not the user]\n\nIncoming team updates (3 deliverables).\n\n\
                 ### Message from `reviewer`\nFrom: reviewer\n\nok\n\n\
                 ### Message from `system:process`\nFrom: system:process\n\nexited\n\n\
                 ### Message from `builder`\nFrom: builder\n\nok\n\n\
                 ### Message from `reviewer`\nFrom: reviewer\n\nmore";
    assert_eq!(
        turn_senders(batch),
        Some(vec!["reviewer".to_owned(), "builder".to_owned()])
    );
    let system_only_batch = "[Started by agent team, not the user]\n\n\
                             ### Message from `system:process`\nFrom: system:process\n\nexited";
    assert_eq!(turn_senders(system_only_batch), Some(Vec::new()));
    for actor in [
        "recovery",
        "loop",
        "channel:c1",
        "trigger:t1",
        "system:process",
        "system:board",
        "system:greeting",
        "system:group",
        "system:room",
    ] {
        assert_eq!(
            turn_senders(&format!("[Started by agent {actor}, not the user]\n\nbody")),
            Some(Vec::new()),
            "{actor} is the app, not a bot"
        );
    }
}

#[test]
fn system_process_wake_renders_no_team_note_or_operator_bubble() {
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan};

    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let history = vec![
        make_msg("u1", ChatRole::User, "dựng video"),
        make_msg("a1", ChatRole::Assistant, "Mình đã giao cho Minh."),
        make_msg(
            "u2",
            ChatRole::User,
            "[Started by agent system:process, not the user]\n\nBackground process exited.",
        ),
    ];
    let plan = build_transcript_plan(
        main_bot,
        &history,
        &[],
        &[],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );

    let operator_bubbles: Vec<&str> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::MainUserTurn { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(operator_bubbles, ["u1"]);
    assert!(
        !plan
            .rows
            .iter()
            .any(|row| matches!(row, TranscriptRow::TeamNote { .. }))
    );
}

#[test]
fn a_bot_started_turn_shows_in_the_header_of_the_reply_it_led_to() {
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan};

    let options = build_bot_options(&[]);
    let main_bot = &active_bot_option(&options, None);
    let history = vec![
        make_msg("u1", ChatRole::User, "check the diff"),
        make_msg("a1", ChatRole::Assistant, "Asked Architect."),
        make_msg(
            "u2",
            ChatRole::User,
            "[Started by agent build-architect, not the user]\n\nIncoming team message from `build-architect`.",
        ),
        make_msg("a2", ChatRole::Assistant, "Architect found two issues."),
        make_msg(
            "u3",
            ChatRole::User,
            "[Started by agent recovery, not the user]\n\nretry",
        ),
        make_msg("a3", ChatRole::Assistant, "Done."),
    ];
    let plan = build_transcript_plan(
        main_bot,
        &history,
        &[],
        &[],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );

    let operator_bubbles: Vec<&str> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::MainUserTurn { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(operator_bubbles, ["u1"]);
    // The bot's message moves into the header of the reply it led to: no row of its own.
    assert!(
        !plan
            .rows
            .iter()
            .any(|row| matches!(row, TranscriptRow::TeamNote { .. }))
    );
    // Each reply: who started it (if a bot did) and whether it hides its header.
    let replies: Vec<(Option<&str>, bool)> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::MainAgentTurn { team, compact, .. } => Some((
                team.as_ref().map(|t| t.exchanges[0].from.as_str()),
                *compact,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        replies,
        [
            (None, false),
            (Some("build-architect"), false),
            (None, true),
        ],
        "a reply with a team line always shows its header"
    );
    let retry_prompts: Vec<Option<&str>> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::MainAgentTurn {
                last_user_prompt, ..
            } => Some(last_user_prompt.as_ref().map(|p| p.as_ref())),
            _ => None,
        })
        .collect();
    assert!(
        retry_prompts.iter().all(|p| *p == Some("check the diff")),
        "retry resends the operator's words, never a bot's: {retry_prompts:?}"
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
            "requestId": id, "agentId": "builder", "conversationId": "desktop-peer:builder",
            "computer": computer,
            "payload": {"spec": {"title": "Continue?", "fields": []}}
        }))
        .unwrap()
    };
    let requests = vec![
        request("computer", json!({"kind": "capabilities"})),
        request("question", serde_json::Value::Null),
    ];
    let plan = build_transcript_plan(
        &peer,
        &[],
        &[],
        &[],
        &[agent],
        None,
        &requests,
        60,
        false,
        false,
    );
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
fn uuid_main_messages_keep_main_routing_semantics() {
    let main = "11111111-1111-1111-1111-111111111111";
    let message = make_team_msg("reply", "builder", main, "2026-11-29T10:00:10Z");
    assert!(is_human_or_main(main, Some(main)));
    assert!(!is_agent_to_agent_dispatch(&message, Some(main)));
    assert!(is_agent_to_agent_dispatch(&message, None));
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
fn ui_widget_bubbles_suppress_duplicate_fallback_in_main_and_peer_chats() {
    use crate::models::{RichContent, RichContentBlock, TextFormat};
    use crate::views::chat::transcript::{TranscriptRow, build_transcript_plan};

    let designer: AgentSummary = serde_json::from_value(serde_json::json!({
        "id": "designer",
        "slug": "designer",
        "name": "Designer",
        "isMain": false
    }))
    .unwrap();
    let options = build_bot_options(&[designer]);
    let main_bot = &options[0];
    let peer_bot = &options[1];

    // Main chat: widget-only message does not duplicate fallback_text as prose.
    let mut main_msg = make_msg("a1", ChatRole::Assistant, "Calculator\nSummary");
    main_msg.rich_content = Some(RichContent {
        fallback_text: "Calculator\nSummary".into(),
        blocks: vec![RichContentBlock::UiWidget {
            id: "ui:1".into(),
            title: "Calculator".into(),
            spec: serde_json::json!({
                "children": [{ "type": "kpi", "label": "Total", "value": 2 }]
            }),
            summary: "Summary".into(),
        }],
    });
    let main_plan = build_transcript_plan(
        main_bot,
        &[make_msg("u1", ChatRole::User, "Calc"), main_msg],
        &[],
        &[],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );
    let reply = main_plan
        .rows
        .iter()
        .find_map(|r| match r {
            TranscriptRow::MainAgentTurn { replies, .. } => replies.first(),
            _ => None,
        })
        .expect("main reply row");
    assert_eq!(reply.markdown, "");
    assert_eq!(reply.ui_widgets.len(), 1);
    assert_eq!(reply.ui_widgets[0].title, "Calculator");

    // Peer chat: prose + widget keeps prose and extracts UiWidget without duplicating summary.
    let mut peer_msg = make_team_msg("p1", "designer", "operator", "2026-11-29T10:00:10Z");
    let preview = format!(
        "Here is the preview.\n\n![sales.png](rushdino://source/{})",
        "a".repeat(64)
    );
    peer_msg.content = format!("{preview}\n\nChart\nSales chart");
    peer_msg.rich_content = Some(RichContent {
        fallback_text: peer_msg.content.clone(),
        blocks: vec![
            RichContentBlock::FormattedText {
                text: preview.clone(),
                format: TextFormat::Markdown,
            },
            RichContentBlock::UiWidget {
                id: "ui:2".into(),
                title: "Chart".into(),
                spec: serde_json::json!({
                    "children": [{
                        "type": "chart",
                        "kind": "bar",
                        "labels": ["Q1"],
                        "series": [{ "name": "Sales", "values": [10] }]
                    }]
                }),
                summary: "Sales chart".into(),
            },
        ],
    });
    let peer_plan = build_transcript_plan(
        peer_bot,
        &[],
        &[peer_msg],
        &[],
        &[],
        None,
        &[],
        60,
        false,
        false,
    );
    let (peer_content, peer_widgets, bubbles) = peer_plan
        .rows
        .iter()
        .find_map(|r| match r {
            TranscriptRow::PeerBotReply {
                content,
                ui_widgets,
                bubbles,
                ..
            } => Some((content, ui_widgets, bubbles)),
            _ => None,
        })
        .expect("peer reply row");
    assert_eq!(peer_content.as_ref(), preview.as_str());
    assert!(matches!(
        bubbles.as_slice(),
        [
            super::bubbles::MessageBubble::Prose(_),
            super::bubbles::MessageBubble::Image { .. }
        ]
    ));
    assert_eq!(peer_widgets.len(), 1);
    assert_eq!(peer_widgets[0].title, "Chart");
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
fn peer_chat_attributes_main_bot_messages_to_main_not_operator() {
    use super::transcript::{TranscriptRow, build_transcript_plan};

    let main_id = "11111111-1111-1111-1111-111111111111";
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
    let peer = active_bot_option(&options, Some("ethan"));

    let plan = build_transcript_plan(
        &peer,
        &[],
        &[
            make_team_msg("op1", "operator", "ethan", "2026-11-29T10:00:00Z"),
            make_team_msg("m1", main_id, "ethan", "2026-11-29T10:01:00Z"),
            make_team_msg("m2", "main", "ethan", "2026-11-29T10:02:00Z"),
            make_team_msg("r1", "ethan", main_id, "2026-11-29T10:03:00Z"),
            make_team_msg("r2", "ethan", "operator", "2026-11-29T10:04:00Z"),
        ],
        &[],
        &agents,
        None,
        &[],
        60,
        false,
        false,
    );

    let kinds: Vec<(&str, &str)> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::PeerOperatorMessage { id, .. } => Some(("operator", id.as_str())),
            TranscriptRow::TeamNote { activity, .. } => Some(("note", activity.key())),
            TranscriptRow::PeerBotReply { id, .. } => Some(("peer", id.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, vec![("operator", "op1"), ("peer", "r2")]);

    // Main reads as one bot under its id or `main`; the reply names it once.
    let team = plan
        .rows
        .iter()
        .find_map(|row| match row {
            TranscriptRow::PeerBotReply { team, .. } => team.as_ref(),
            _ => None,
        })
        .expect("the reply carries the team line");
    assert_eq!(team.bots, [main_id]);
    let exchanges: Vec<(&str, &str, &str)> = team
        .exchanges
        .iter()
        .map(|e| (e.id.as_str(), e.from.as_str(), e.to.as_str()))
        .collect();
    assert_eq!(
        exchanges,
        [
            ("m1", main_id, "ethan"),
            ("m2", "main", "ethan"),
            ("r1", "ethan", main_id),
        ]
    );
}

#[test]
fn peer_chat_hides_board_task_wakes_while_keeping_direct_and_bot_handoffs() {
    use super::transcript::{TranscriptRow, build_transcript_plan};

    let main_id = "11111111-1111-1111-1111-111111111111";
    let main_agent: AgentSummary = serde_json::from_value(serde_json::json!({
        "id": main_id,
        "slug": "main",
        "name": "Zulius",
        "isMain": true
    }))
    .unwrap();
    let ethan = make_agent("ethan", "Ethan");
    let owen = make_agent("owen", "Owen");
    let agents = vec![main_agent, ethan, owen];
    let options = build_bot_options(&agents);
    let peer = active_bot_option(&options, Some("ethan"));

    let mut legacy_board_wake = make_team_msg(
        "legacy-board-1",
        "operator",
        "ethan",
        "2026-11-29T10:00:00Z",
    );
    legacy_board_wake.content =
        "[Board task: Show shell fence]\nTask ID: t-1\n\nImplement web diff.".to_owned();

    let mut legacy_board_reply = make_team_msg(
        "legacy-board-reply-1",
        "ethan",
        "operator",
        "2026-11-29T10:01:00Z",
    );
    legacy_board_reply.reply_to_message_id = Some("legacy-board-1".to_owned());
    legacy_board_reply.content = "Done on board.".to_owned();

    let mut system_board_wake = make_team_msg(
        "sys-board-1",
        "system:board",
        "ethan",
        "2026-11-29T10:02:00Z",
    );
    system_board_wake.content = "[Board task: Audit codebase]\nTask ID: t-2".to_owned();

    let mut system_board_reply = make_team_msg(
        "sys-board-reply-1",
        "ethan",
        "system:board",
        "2026-11-29T10:03:00Z",
    );
    system_board_reply.reply_to_message_id = Some("sys-board-1".to_owned());

    let mut bot_board_wake = make_team_msg("bot-board-1", main_id, "ethan", "2026-11-29T10:04:00Z");
    bot_board_wake.content = "[Board task: Follow-up]\nTask ID: t-3".to_owned();

    let direct_op = make_team_msg("op-real", "operator", "ethan", "2026-11-29T10:05:00Z");
    let direct_owen_in = make_team_msg("owen-in", "owen", "ethan", "2026-11-29T10:06:00Z");
    let direct_owen_out = make_team_msg("owen-out", "ethan", "owen", "2026-11-29T10:07:00Z");
    let mut greeting_reply =
        make_team_msg("greet-reply", "ethan", "operator", "2026-11-29T10:08:00Z");
    greeting_reply.reply_to_message_id = Some("greet-wake".to_owned());
    let direct_reply = make_team_msg("bot-real", "ethan", "operator", "2026-11-29T10:09:00Z");

    let plan = build_transcript_plan(
        &peer,
        &[],
        &[
            legacy_board_wake,
            legacy_board_reply,
            system_board_wake,
            system_board_reply,
            bot_board_wake,
            direct_op,
            direct_owen_in,
            direct_owen_out,
            greeting_reply,
            direct_reply,
        ],
        &[],
        &agents,
        None,
        &[],
        60,
        false,
        false,
    );

    let shown: Vec<(&str, &str)> = plan
        .rows
        .iter()
        .filter_map(|row| match row {
            TranscriptRow::PeerOperatorMessage { id, .. } => Some(("operator", id.as_str())),
            TranscriptRow::TeamNote { activity, .. } => Some(("note", activity.key())),
            TranscriptRow::PeerBotReply { id, team, .. } => Some((
                if team.is_some() { "peer+team" } else { "peer" },
                id.as_str(),
            )),
            _ => None,
        })
        .collect();

    assert_eq!(
        shown,
        vec![
            ("operator", "op-real"),
            ("peer+team", "greet-reply"),
            ("peer", "bot-real"),
        ]
    );
    let handoffs: Vec<&str> = plan
        .rows
        .iter()
        .find_map(|row| match row {
            TranscriptRow::PeerBotReply { team: Some(t), .. } => {
                Some(t.exchanges.iter().map(|e| e.id.as_str()).collect())
            }
            _ => None,
        })
        .unwrap_or_default();
    assert_eq!(handoffs, ["owen-in", "owen-out"]);
}

#[test]
fn a_new_sender_or_a_long_pause_starts_a_message_group() {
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
    let owen = make_agent("owen", "Owen");
    let agents = vec![main_agent, ethan, owen];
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
    let mut handoff_note = make_team_msg("note-1", "main", "ethan", "2026-11-29T10:16:00Z");
    handoff_note.content = "Check this".to_owned();
    let mut a2 = make_msg("a2", ChatRole::Assistant, "Done");
    a2.created_at = Some("2026-11-29T10:17:00Z".to_owned());

    let main_plan = build_transcript_plan(
        &main_bot,
        &[u1, a1, u2, u3, u4, a2],
        &[],
        &[handoff_note],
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
                TranscriptRow::TeamNote { .. } => "note",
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
    let peer_handoff = make_team_msg("p-hand", "ethan", "owen", "2026-11-29T10:02:00Z");
    let peer_b2 = make_team_msg("p-b2", "ethan", "operator", "2026-11-29T10:03:00Z");
    let peer_b3 = make_team_msg("p-b3", "ethan", "operator", "2026-11-29T10:04:00Z");
    let peer_b4 = make_team_msg("p-b4", "ethan", "operator", "2026-11-29T10:15:00Z");

    let peer_plan = build_transcript_plan(
        &peer_bot,
        &[],
        &[peer_op, peer_b1, peer_handoff, peer_b2, peer_b3, peer_b4],
        &[],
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
                TranscriptRow::TeamNote { activity, .. } => activity.key(),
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
            ("p-b2", true),
            ("p-b3", false),
            ("p-b4", true),
        ]
    );
}

// Failure case: every message bots sent each other drew a centred row of its own, so a lead
// bot's chat read as a column of "Messaged …" / "Message from …" lines between its replies.
#[test]
fn bot_messages_between_two_replies_read_as_one_line_in_the_reply_they_led_to() {
    use super::transcript::{TranscriptRow, build_transcript_plan};

    let main_id = "main-uuid";
    let zulius: AgentSummary = serde_json::from_value(json!({
        "id": main_id,
        "slug": "main",
        "name": "Zulius",
        "isMain": true
    }))
    .unwrap();
    let agents = vec![
        zulius,
        make_agent("ethan", "Ethan"),
        make_agent("owen", "Owen"),
        make_agent("nora", "Nora"),
    ];
    let options = build_bot_options(&agents);
    let main_bot = active_bot_option(&options, None);
    let at = |id: &str, role: ChatRole, content: &str, time: &str| {
        let mut msg = make_msg(id, role, content);
        msg.created_at = Some(format!("2026-12-19T{time}Z"));
        msg
    };
    let wake = |id: &str, from: &str, time: &str| {
        at(
            id,
            ChatRole::User,
            &format!(
                "[Started by agent {from}, not the user]\n\nIncoming team message from `{from}`."
            ),
            time,
        )
    };
    let history = vec![
        at("u1", ChatRole::User, "xong chưa", "14:23:00"),
        at("a1", ChatRole::Assistant, "Chưa xong.", "14:23:30"),
        wake("w1", "ethan", "14:23:50"),
        at(
            "a2",
            ChatRole::Assistant,
            "Ethan đã yêu cầu Owen.",
            "14:23:55",
        ),
        wake("w2", "ethan", "14:40:00"),
        at(
            "a3",
            ChatRole::Assistant,
            "Server vừa khởi động lại.",
            "14:50:00",
        ),
    ];
    let team = |id: &str, from: &str, to: &str, time: &str| {
        make_team_msg(id, from, to, &format!("2026-12-19T{time}Z"))
    };
    let mut ethan_report = team("e1", "ethan", main_id, "14:23:48");
    ethan_report.content = "Owen's write approval\n\nexpired after 30 minutes.".to_owned();
    let activity = vec![
        team("d1", main_id, "ethan", "14:23:10"),
        team("d2", main_id, "owen", "14:23:40"),
        ethan_report,
        team("d3", main_id, "ethan", "14:30:00"),
        team("d4", main_id, "owen", "14:45:00"),
        // After the last reply, and one teammate to another.
        team("d5", main_id, "nora", "14:52:00"),
        team("d6", "ethan", "owen", "14:53:00"),
    ];
    let plan = build_transcript_plan(
        &main_bot,
        &history,
        &[],
        &activity,
        &agents,
        None,
        &[],
        60,
        false,
        false,
    );

    let shape: Vec<(String, Vec<&str>, Vec<&str>)> = plan
        .rows
        .iter()
        .filter_map(|row| {
            let (label, team) = match row {
                TranscriptRow::MainUserTurn { id, .. } => (id.clone(), None),
                TranscriptRow::MainAgentTurn { turn_id, team, .. } => {
                    (turn_id.clone(), team.as_ref())
                }
                TranscriptRow::TeamNote { activity, .. } => ("line".to_owned(), Some(activity)),
                _ => return None,
            };
            let bots = team.map_or_else(Vec::new, |t| t.bots.iter().map(String::as_str).collect());
            let ids = team.map_or_else(Vec::new, |t| {
                t.exchanges.iter().map(|e| e.id.as_str()).collect()
            });
            Some((label, bots, ids))
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            ("u1".to_owned(), vec![], vec![]),
            ("a1".to_owned(), vec!["ethan"], vec!["d1"]),
            (
                "a2".to_owned(),
                vec!["owen", "ethan"],
                vec!["d2", "w1:ethan"]
            ),
            (
                "a3".to_owned(),
                vec!["ethan", "owen"],
                vec!["d3", "w2:ethan", "d4"]
            ),
            // Nothing followed yet: one line of its own for the whole stretch.
            (
                "line".to_owned(),
                vec!["nora", "ethan", "owen"],
                vec!["d5", "d6"]
            ),
        ]
    );

    // The bot-started turn shows the message that started it.
    let a2_team = plan
        .rows
        .iter()
        .find_map(|row| match row {
            TranscriptRow::MainAgentTurn { turn_id, team, .. } if turn_id == "a2" => team.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        a2_team.exchanges[1].text.as_deref(),
        Some("Owen's write approval expired after 30 minutes.")
    );
    assert_eq!(a2_team.chat_bot, main_id);
    // A later turn by the same bot never borrows a message an earlier turn already showed.
    let a3_wake = plan
        .rows
        .iter()
        .find_map(|row| match row {
            TranscriptRow::MainAgentTurn { turn_id, team, .. } if turn_id == "a3" => {
                team.as_ref().map(|t| t.exchanges[1].text.clone())
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(a3_wake, None);

    // A reply with a team line shows its header and reads as a new message group; the line of
    // its own keeps its first note's key so it holds its place in the list.
    for row in &plan.rows {
        if let TranscriptRow::MainAgentTurn {
            team: Some(_),
            compact,
            ..
        } = row
        {
            assert!(!compact);
        }
    }
    let line_at = plan
        .rows
        .iter()
        .position(|row| matches!(row, TranscriptRow::TeamNote { .. }))
        .unwrap();
    assert!(
        plan.keys[line_at].starts_with("note:"),
        "{}",
        plan.keys[line_at]
    );
    assert_eq!(plan.keys.len(), plan.rows.len());
}

#[test]
fn a_team_line_names_its_bots_and_counts_its_messages() {
    use super::team_line::{TeamActivity, TeamExchange, one_line};

    let agents = vec![
        make_agent("ethan", "Ethan"),
        make_agent("owen", "Owen"),
        make_agent("nora", "Nora"),
        make_agent("pip", "Pip"),
    ];
    let exchange = |id: &str| TeamExchange {
        id: id.to_owned(),
        from: "main".to_owned(),
        to: "ethan".to_owned(),
        text: None,
        at: None,
    };
    let line = |bots: &[&str], messages: usize| TeamActivity {
        exchanges: (0..messages).map(|i| exchange(&format!("m{i}"))).collect(),
        bots: bots.iter().map(|b| (*b).to_owned()).collect(),
        chat_bot: "main".to_owned(),
    };
    assert_eq!(line(&["ethan"], 1).names(&agents), "Ethan");
    assert_eq!(line(&["ethan"], 1).count_label(), "1 message");
    assert_eq!(line(&["ethan", "owen"], 3).names(&agents), "Ethan and Owen");
    assert_eq!(line(&["ethan", "owen"], 3).count_label(), "3 messages");
    assert_eq!(
        line(&["owen", "ethan", "nora"], 4).names(&agents),
        "Owen, Ethan and Nora"
    );
    assert_eq!(
        line(&["owen", "ethan", "nora", "pip"], 4).names(&agents),
        "Owen, Ethan +2"
    );

    // Absorbing a later stretch keeps the first key and names new bots after the known ones.
    let mut first = line(&["ethan"], 1);
    let mut later = line(&["owen", "ethan"], 2);
    later.exchanges[0].id = "later".to_owned();
    first.absorb(later);
    assert_eq!(first.key(), "m0");
    assert_eq!(first.bots, ["ethan", "owen"]);
    assert_eq!(first.exchanges.len(), 3);

    assert_eq!(
        one_line("Check   this\n\n- first\n- second").as_deref(),
        Some("Check this - first - second")
    );
    assert_eq!(one_line(" \n "), None);
    let long = one_line(&"word ".repeat(100)).unwrap();
    assert!(long.ends_with('…'));
    assert!(long.chars().count() <= 241);
}
