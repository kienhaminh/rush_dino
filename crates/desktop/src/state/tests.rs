use std::sync::Arc;

use super::types::{OptimisticDirectMessage, OptimisticMessage};
use super::*;
use crate::client::{FeedSnapshot, LiveStreamDraft};
use crate::models::{
    AgentSummary, ChatMessage, ChatRole, ConversationRun, ConversationState, TeamMessage,
};

fn test_message(id: &str, role: ChatRole, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.to_owned(),
        role,
        content: content.to_owned(),
        tool_calls: None,
        rich_content: None,
        thinking: None,
        created_at: None,
        trace_id: None,
    }
}

fn test_run(id: &str, state: &str) -> ConversationRun {
    ConversationRun {
        id: id.to_owned(),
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
    }
}

#[test]
fn files_keep_their_host_without_exposing_the_folder_browser() {
    use crate::views::file_page::{FilePlace, FileRequest};
    let mut state = AppState::new_idle();
    state.plugins.items = crate::models::Load::Ready(vec![]);
    state.active_section = NavSection::Spaces;
    assert!(!state.plugins.section_enabled(NavSection::Spaces));
    assert!(!state.file_host_active());
    for from in [NavSection::Chat, NavSection::Tasks] {
        let file = FilePlace {
            space_id: "personal".into(),
            path: "readme.md".into(),
            from,
        };
        state.file_request = Some(FileRequest::Open(file.clone()));
        assert!(state.file_host_active());
        state.file_request = None;
        state.file_page = Some(file);
        assert!(state.file_host_active());
        state.file_page = None;
        state.file_request = Some(FileRequest::ShowFolder);
        assert!(!state.file_host_active());
    }
}

#[test]
fn feed_snapshot_marks_refresh_on_new_message_or_run_transition_only() {
    let mut state = AppState::new_idle();
    let conv_id = state.active_conversation_id.clone();

    let initial = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: Arc::new(vec![test_message("m1", ChatRole::User, "rename bots")]),
        state: Some(ConversationState {
            active_run: Some(test_run("r1", "running")),
            epoch_id: None,
        }),
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    assert!(state.apply_feed_snapshot(initial.clone()));
    assert!(!state.apply_feed_snapshot(initial));

    let completed = FeedSnapshot {
        conversation_id: conv_id,
        messages: Arc::new(vec![
            test_message("m1", ChatRole::User, "rename bots"),
            test_message("m2", ChatRole::Assistant, "done"),
        ]),
        state: Some(ConversationState {
            active_run: Some(test_run("r1", "completed")),
            epoch_id: None,
        }),
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    assert!(state.apply_feed_snapshot(completed.clone()));
    assert!(!state.apply_feed_snapshot(completed.clone()));

    // Run-only transition with the same message count triggers refresh.
    let next_run = FeedSnapshot {
        conversation_id: completed.conversation_id.clone(),
        messages: completed.messages.clone(),
        state: Some(ConversationState {
            active_run: Some(test_run("r2", "running")),
            epoch_id: None,
        }),
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    assert!(state.apply_feed_snapshot(next_run));

    // Snapshot for a different conversation is ignored without overwriting messages.
    let other_conv = FeedSnapshot {
        conversation_id: "other-conv".to_owned(),
        messages: Arc::new(Vec::new()),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    assert!(!state.apply_feed_snapshot(other_conv));
    assert_eq!(state.messages.len(), 2);
}

#[test]
fn classify_snapshot_metadata_refresh_distinguishes_terminal_and_mid_turn() {
    // Mid-turn message delta -> debounced.
    assert_eq!(
        classify_snapshot_metadata_refresh(true, true, true, false),
        SnapshotMetadataRefresh::Debounced
    );
    // Active run transitioned to terminal/None -> immediate!
    assert_eq!(
        classify_snapshot_metadata_refresh(true, false, false, true),
        SnapshotMetadataRefresh::Immediate
    );
    assert_eq!(
        classify_snapshot_metadata_refresh(true, false, true, true),
        SnapshotMetadataRefresh::Immediate
    );
    // No change -> none.
    assert_eq!(
        classify_snapshot_metadata_refresh(false, false, false, false),
        SnapshotMetadataRefresh::None
    );
}

#[test]
fn sort_agents_list_places_main_first_and_sorts_peers_case_insensitively() {
    let agent = |id: &str, name: &str| AgentSummary {
        id: id.to_owned(),
        slug: String::new(),
        is_main: false,
        name: name.to_owned(),
        emoji: String::new(),
        workspace: String::new(),
        description: String::new(),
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
    };
    let mut list = vec![
        agent("z", "zeta"),
        agent("b", "Alpha"),
        agent("main", "Dino"),
        agent("a", "alpha"),
    ];
    sort_agents_list(&mut list);
    let ids: Vec<&str> = list.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, vec!["main", "a", "b", "z"]);
}

#[test]
fn live_draft_updates_version_without_triggering_metadata_refresh() {
    let mut state = AppState::new_idle();
    let conv_id = state.active_conversation_id.clone();

    let stream_snap = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: state.messages.clone(),
        state: None,
        live_draft: Some(LiveStreamDraft {
            run_id: "r1".to_owned(),
            text: "streaming...".to_owned(),
            thinking: String::new(),
        }),
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    let outcome = state.apply_feed_snapshot_outcome(stream_snap);
    assert!(outcome.notify);
    assert_eq!(outcome.refresh, SnapshotMetadataRefresh::None);
    assert_eq!(state.live_draft_version, 1);
    assert_eq!(
        state.live_draft.as_ref().map(|d| d.text.as_str()),
        Some("streaming...")
    );

    let cleared_snap = FeedSnapshot {
        conversation_id: conv_id,
        messages: Arc::new(vec![test_message(
            "m1",
            ChatRole::Assistant,
            "streaming... done",
        )]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    let outcome2 = state.apply_feed_snapshot_outcome(cleared_snap);
    assert!(outcome2.notify);
    assert_eq!(state.live_draft_version, 2);
    assert!(state.live_draft.is_none());
}

#[test]
fn optimistic_message_survives_stale_snapshot_and_reconciles_when_persisted() {
    let mut state = AppState::new_idle();
    let conv_id = state.active_conversation_id.clone();

    state.messages = Arc::new(vec![test_message("m1", ChatRole::User, "hi")]);
    state.pending_optimistic_messages.push(OptimisticMessage {
        conversation_id: conv_id.clone(),
        base_len: state.server_message_count(),
        message: test_message("optimistic-1", ChatRole::User, "hello world"),
    });

    // Stale snapshot (before server persisted "hello world"): optimistic message stays.
    let stale = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: Arc::new(vec![test_message("m1", ChatRole::User, "hi")]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(stale);
    assert_eq!(state.messages.len(), 2);
    assert_eq!(state.messages[1].id, "optimistic-1");
    assert_eq!(state.pending_optimistic_messages.len(), 1);

    // Snapshot now contains the persisted user message: optimistic entry is pruned cleanly.
    let persisted = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: Arc::new(vec![
            test_message("m1", ChatRole::User, "hi"),
            test_message("m2", ChatRole::User, "hello world"),
        ]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(persisted);
    assert_eq!(state.messages.len(), 2);
    assert_eq!(state.messages[1].id, "m2");
    assert!(state.pending_optimistic_messages.is_empty());

    // Trimmed server content still reconciles against padded optimistic text.
    state.pending_optimistic_messages.push(OptimisticMessage {
        conversation_id: conv_id.clone(),
        base_len: state.server_message_count(),
        message: test_message("optimistic-2", ChatRole::User, "  hello  "),
    });
    let trimmed = FeedSnapshot {
        conversation_id: conv_id,
        messages: Arc::new(vec![
            test_message("m1", ChatRole::User, "hi"),
            test_message("m2", ChatRole::User, "hello world"),
            test_message("m3", ChatRole::User, "hello"),
        ]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(trimmed);
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[2].id, "m3");
    assert!(state.pending_optimistic_messages.is_empty());
}

fn test_direct_message(id: &str, from: &str, to: &str, content: &str) -> TeamMessage {
    TeamMessage {
        id: id.to_owned(),
        from_agent: from.to_owned(),
        to_agent: to.to_owned(),
        content: content.to_owned(),
        read: true,
        created_at: "2026-12-26T00:00:00Z".to_owned(),
        state: "pending".to_owned(),
        reply_to_message_id: None,
        failure_reason: None,
        kind: None,
        mission_id: None,
        loop_id: None,
        rich_content: None,
    }
}

#[test]
fn bot_status_delay_leaves_natural_reading_beat_after_user_message() {
    use std::time::{Duration, Instant};

    use crate::theme::{BOT_STATUS_DELAY, SENT_MESSAGE_ENTER};

    assert!(BOT_STATUS_DELAY > SENT_MESSAGE_ENTER.duration);
    assert!(BOT_STATUS_DELAY >= Duration::from_millis(750));
    assert!(BOT_STATUS_DELAY <= Duration::from_millis(1200));

    let mut state = AppState::new_idle();
    let sent_at = Instant::now();
    assert!(!state.main_status_held(sent_at));

    state.hold_main_status_until(sent_at + BOT_STATUS_DELAY);
    assert!(state.main_status_held(sent_at));
    assert!(state.main_status_held(sent_at + BOT_STATUS_DELAY - Duration::from_millis(1)));
    assert!(!state.main_status_held(sent_at + BOT_STATUS_DELAY));

    state.clear_main_status_hold();
    assert!(!state.main_status_held(sent_at));
}

#[test]
fn duplicate_optimistic_messages_reconcile_one_to_one() {
    let mut state = AppState::new_idle();
    let conv_id = state.active_conversation_id.clone();

    state.messages = Arc::new(vec![test_message("m1", ChatRole::User, "start")]);
    state.pending_optimistic_messages.push(OptimisticMessage {
        conversation_id: conv_id.clone(),
        base_len: state.server_message_count(),
        message: test_message("optimistic-1", ChatRole::User, "ok"),
    });
    state.pending_optimistic_messages.push(OptimisticMessage {
        conversation_id: conv_id.clone(),
        base_len: state.server_message_count(),
        message: test_message("optimistic-2", ChatRole::User, "ok"),
    });

    // First server snapshot persists only the first "ok": second optimistic entry stays.
    let one_persisted = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: Arc::new(vec![
            test_message("m1", ChatRole::User, "start"),
            test_message("m2", ChatRole::User, "ok"),
        ]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(one_persisted.clone());
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[1].id, "m2");
    assert_eq!(state.messages[2].id, "optimistic-2");
    assert_eq!(state.pending_optimistic_messages.len(), 1);

    // A repeated stale snapshot with only the first "ok" must not prune optimistic-2.
    state.apply_feed_snapshot_outcome(one_persisted);
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[2].id, "optimistic-2");
    assert_eq!(state.pending_optimistic_messages.len(), 1);

    // Once both are persisted, the second optimistic entry is pruned cleanly.
    let both_persisted = FeedSnapshot {
        conversation_id: conv_id,
        messages: Arc::new(vec![
            test_message("m1", ChatRole::User, "start"),
            test_message("m2", ChatRole::User, "ok"),
            test_message("m3", ChatRole::User, "ok"),
        ]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(both_persisted);
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[1].id, "m2");
    assert_eq!(state.messages[2].id, "m3");
    assert!(state.pending_optimistic_messages.is_empty());
}

#[test]
fn optimistic_direct_messages_survive_stale_refresh_and_reconcile_one_to_one() {
    let mut state = AppState::new_idle();
    let bot_id = "reviewer";

    state.direct_bot_messages = vec![test_direct_message("d1", "operator", bot_id, "hi")];
    state
        .pending_optimistic_direct_messages
        .push(OptimisticDirectMessage {
            bot_id: bot_id.to_owned(),
            base_len: state.server_direct_message_count(),
            message: test_direct_message("optimistic-1", "operator", bot_id, "ping"),
        });
    state
        .pending_optimistic_direct_messages
        .push(OptimisticDirectMessage {
            bot_id: bot_id.to_owned(),
            base_len: state.server_direct_message_count(),
            message: test_direct_message("optimistic-2", "operator", bot_id, "ping"),
        });

    // Stale refresh before server writes either message: both optimistic rows stay.
    let stale = state.apply_optimistic_to_direct_messages(
        bot_id,
        vec![test_direct_message("d1", "operator", bot_id, "hi")],
    );
    assert_eq!(stale.len(), 3);
    assert_eq!(stale[1].id, "optimistic-1");
    assert_eq!(stale[2].id, "optimistic-2");

    // Server persists the first "ping": only optimistic-1 is pruned.
    let first_only = state.apply_optimistic_to_direct_messages(
        bot_id,
        vec![
            test_direct_message("d1", "operator", bot_id, "hi"),
            test_direct_message("d2", "operator", bot_id, "ping"),
        ],
    );
    assert_eq!(first_only.len(), 3);
    assert_eq!(first_only[1].id, "d2");
    assert_eq!(first_only[2].id, "optimistic-2");

    // Repeated stale refresh with only d2 still preserves optimistic-2.
    let first_again = state.apply_optimistic_to_direct_messages(
        bot_id,
        vec![
            test_direct_message("d1", "operator", bot_id, "hi"),
            test_direct_message("d2", "operator", bot_id, "ping"),
        ],
    );
    assert_eq!(first_again.len(), 3);
    assert_eq!(first_again[2].id, "optimistic-2");

    // Both persisted: queue clears completely.
    let both = state.apply_optimistic_to_direct_messages(
        bot_id,
        vec![
            test_direct_message("d1", "operator", bot_id, "hi"),
            test_direct_message("d2", "operator", bot_id, "ping"),
            test_direct_message("d3", "operator", bot_id, "ping"),
        ],
    );
    assert_eq!(both.len(), 3);
    assert_eq!(both[2].id, "d3");
    assert!(state.pending_optimistic_direct_messages.is_empty());
}

#[test]
fn unloaded_feed_snapshot_preserves_hydrated_cached_messages() {
    let mut state = AppState::new_idle();
    let conv_id = state.active_conversation_id.clone();
    state.messages = Arc::new(vec![test_message("cached-1", ChatRole::Assistant, "hi")]);
    state.has_older_messages = true;
    state.messages_loaded = true;

    let empty_unloaded = FeedSnapshot {
        conversation_id: conv_id.clone(),
        messages: Arc::new(Vec::new()),
        state: None,
        live_draft: None,
        loaded: false,
        has_older: false,
        loading_older: false,
        connected: false,
        error: None,
        failed_runs: Vec::new(),
    };
    let outcome = state.apply_feed_snapshot_outcome(empty_unloaded);
    assert_eq!(state.messages.len(), 1);
    assert_eq!(state.messages[0].id, "cached-1");
    assert!(state.has_older_messages);
    assert_eq!(outcome.refresh, SnapshotMetadataRefresh::None);

    let synced = FeedSnapshot {
        conversation_id: conv_id,
        messages: Arc::new(vec![test_message("live-1", ChatRole::Assistant, "fresh")]),
        state: None,
        live_draft: None,
        loaded: true,
        has_older: false,
        loading_older: false,
        connected: true,
        error: None,
        failed_runs: Vec::new(),
    };
    state.apply_feed_snapshot_outcome(synced);
    assert_eq!(state.messages.len(), 1);
    assert_eq!(state.messages[0].id, "live-1");
    assert!(!state.has_older_messages);
}
