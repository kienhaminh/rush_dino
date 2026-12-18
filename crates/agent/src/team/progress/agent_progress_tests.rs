use std::collections::HashSet;

use super::*;
use crate::system_broker::{InputRequestKind, InputRequestPayload, InputRequestSpec};

fn input_req(conversation_id: &str, title: &str) -> InputRequest {
    InputRequest {
        computer: None,
        approval: None,
        paused: None,
        request_id: "req-1".to_owned(),
        agent_id: None,
        session_id: conversation_id.to_owned(),
        conversation_id: conversation_id.to_owned(),
        run_id: None,
        payload: InputRequestPayload {
            spec: InputRequestSpec {
                version: 1,
                columns: 1,
                kind: InputRequestKind::Question,
                title: title.to_owned(),
                description: None,
                submit_label: None,
                cancel_label: None,
                fields: vec![],
                sections: vec![],
            },
        },
        created_at: "2026-11-25T00:00:00Z".to_owned(),
    }
}

fn run_signal(state: RunState, active_tool: Option<&str>) -> ActiveRunSignal {
    ActiveRunSignal {
        id: "run-1".to_owned(),
        state,
        session_id: Some("scout".to_owned()),
        conversation_id: Some("inbox-scout@desktop".to_owned()),
        source: None,
        title: "Inspecting release notes".to_owned(),
        active_tool: active_tool.map(str::to_owned),
        current_step: None,
    }
}

#[test]
fn derives_all_six_working_moods_with_clear_precedence() {
    // 1. Idle when nothing is active.
    let empty_paused = HashSet::new();
    let idle =
        derive_agent_live_status("scout", ItemHealth::default(), &[], &[], &[], &empty_paused);
    assert_eq!(idle.mood, AgentMood::Idle);
    assert_eq!(idle.pending_inbox_count, 0);
    assert_eq!(idle.active_task, None);

    // 2. Focused when running an ordinary tool or processing an operator request.
    let focused = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[run_signal(RunState::Running, Some("write"))],
        &[ActiveMessageSignal {
            from_agent: "operator".to_owned(),
            to_agent: "scout".to_owned(),
            content: "queued work".to_owned(),
            state: AgentMessageState::Pending,
            kind: "request".to_owned(),
            is_reply: false,
        }],
        &[],
        &empty_paused,
    );
    assert_eq!(focused.mood, AgentMood::Focused);
    assert_eq!(focused.pending_inbox_count, 1);
    assert_eq!(
        focused.active_task.as_deref(),
        Some("Inspecting release notes")
    );

    // 3. Researching when running web/file inspection tools.
    let researching = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[run_signal(RunState::Running, Some("web_search"))],
        &[],
        &[],
        &empty_paused,
    );
    assert_eq!(researching.mood, AgentMood::Researching);

    // 4. Collaborating when calling message_agent or trading messages with peers.
    let collaborating = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[],
        &[ActiveMessageSignal {
            from_agent: "scout".to_owned(),
            to_agent: "scribe".to_owned(),
            content: "Draft summary from these notes".to_owned(),
            state: AgentMessageState::Pending,
            kind: "handoff".to_owned(),
            is_reply: false,
        }],
        &[],
        &empty_paused,
    );
    assert_eq!(collaborating.mood, AgentMood::Collaborating);
    assert_eq!(
        collaborating.active_task.as_deref(),
        Some("Draft summary from these notes")
    );

    // 5. WaitingApproval takes precedence over running tools.
    let waiting = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[run_signal(RunState::Running, Some("web_search"))],
        &[],
        &[input_req("desktop", "Scout wants to run a risky command")],
        &empty_paused,
    );
    assert_eq!(waiting.mood, AgentMood::WaitingApproval);
    assert_eq!(
        waiting.active_task.as_deref(),
        Some("Scout wants to run a risky command")
    );

    // 6. Blocked (auto_pause) overrides everything else.
    let blocked = derive_agent_live_status(
        "scout",
        ItemHealth {
            consecutive_failures: 3,
            failing_run_ids: vec!["r1".to_owned()],
            paused_reason: Some("auto_paused_failures".to_owned()),
            paused_at: Some("2026-11-25T00:00:00Z".to_owned()),
        },
        &[run_signal(RunState::Running, Some("web_search"))],
        &[],
        &[input_req("desktop", "Scout wants to run a risky command")],
        &empty_paused,
    );
    assert_eq!(blocked.mood, AgentMood::Blocked);
}

#[test]
fn main_bot_tracks_desktop_runs_and_pending_approvals() {
    let empty_paused = HashSet::new();
    let mut main_run = run_signal(RunState::Running, Some("web_search"));
    main_run.conversation_id = Some("desktop".to_owned());
    main_run.session_id = Some("desktop".to_owned());
    main_run.source = Some("desktop".to_owned());
    let researching = derive_agent_live_status(
        "main",
        ItemHealth::default(),
        &[main_run],
        &[],
        &[],
        &empty_paused,
    );
    assert_eq!(researching.mood, AgentMood::Researching);

    let waiting = derive_agent_live_status(
        "main",
        ItemHealth::default(),
        &[],
        &[],
        &[
            input_req("desktop", "Confirm shell command"),
            input_req("desktop", "Scout wants to run a risky command"),
        ],
        &empty_paused,
    );
    assert_eq!(waiting.mood, AgentMood::WaitingApproval);
    assert_eq!(waiting.pending_approval_count, 1);

    let scout_waiting = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[],
        &[],
        &[input_req("desktop", "Scout wants to run a risky command")],
        &empty_paused,
    );
    assert_eq!(scout_waiting.mood, AgentMood::WaitingApproval);
    assert_eq!(scout_waiting.pending_approval_count, 1);
}

#[test]
fn own_reply_waiting_for_a_busy_recipient_does_not_keep_sender_collaborating() {
    let empty_paused = HashSet::new();
    let deliverable = ActiveMessageSignal {
        from_agent: "scout".to_owned(),
        to_agent: "main".to_owned(),
        content: "Here is the finished summary".to_owned(),
        state: AgentMessageState::Pending,
        kind: "response".to_owned(),
        is_reply: true,
    };
    let scout = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[],
        std::slice::from_ref(&deliverable),
        &[],
        &empty_paused,
    );
    assert_eq!(scout.mood, AgentMood::Idle);
    assert_eq!(scout.active_task, None);

    // A new request the bot sent still counts as collaborating.
    let request = ActiveMessageSignal {
        is_reply: false,
        ..deliverable
    };
    let scout = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[],
        std::slice::from_ref(&request),
        &[],
        &empty_paused,
    );
    assert_eq!(scout.mood, AgentMood::Collaborating);
}

#[test]
fn sender_is_not_stuck_collaborating_when_recipient_is_paused() {
    let paused = HashSet::from(["scribe"]);
    let msg = ActiveMessageSignal {
        from_agent: "scout".to_owned(),
        to_agent: "scribe".to_owned(),
        content: "Waiting on paused peer".to_owned(),
        state: AgentMessageState::Pending,
        kind: "request".to_owned(),
        is_reply: false,
    };
    let scout = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[],
        std::slice::from_ref(&msg),
        &[],
        &paused,
    );
    assert_eq!(scout.mood, AgentMood::Idle);
    assert_eq!(scout.active_task, None);

    let scribe = derive_agent_live_status(
        "scribe",
        ItemHealth {
            consecutive_failures: 3,
            failing_run_ids: vec!["r1".to_owned()],
            paused_reason: Some("auto_paused_failures".to_owned()),
            paused_at: Some("2026-11-25T00:00:00Z".to_owned()),
        },
        &[],
        &[msg],
        &[],
        &paused,
    );
    assert_eq!(scribe.mood, AgentMood::Blocked);
    assert_eq!(scribe.pending_inbox_count, 1);
}

#[test]
fn a_working_run_reports_what_the_bot_is_doing() {
    let empty_paused = HashSet::new();
    let activity = |tool: Option<&str>| {
        derive_agent_live_status(
            "scout",
            ItemHealth::default(),
            &[run_signal(RunState::Running, tool)],
            &[],
            &[],
            &empty_paused,
        )
        .activity
    };
    for tool in ["grep", "web_search", "glob", "skill_search"] {
        assert_eq!(activity(Some(tool)), Some(AgentActivity::Searching));
    }
    assert_eq!(activity(Some("read")), Some(AgentActivity::Reading));
    assert_eq!(activity(Some("web_fetch")), Some(AgentActivity::Reading));
    assert_eq!(activity(Some("edit")), Some(AgentActivity::Writing));
    assert_eq!(activity(Some("write")), Some(AgentActivity::Writing));
    assert_eq!(activity(Some("bash")), Some(AgentActivity::Running));
    assert_eq!(
        activity(Some("background_process")),
        Some(AgentActivity::Running)
    );
    assert_eq!(
        activity(Some("message_agent")),
        Some(AgentActivity::Talking)
    );
    assert_eq!(activity(None), Some(AgentActivity::Thinking));

    // Nothing working, nothing to act out.
    let idle =
        derive_agent_live_status("scout", ItemHealth::default(), &[], &[], &[], &empty_paused);
    assert_eq!(idle.activity, None);
    let queued = derive_agent_live_status(
        "scout",
        ItemHealth::default(),
        &[run_signal(RunState::Queued, None)],
        &[],
        &[],
        &empty_paused,
    );
    assert_eq!(queued.activity, None);
}

#[test]
fn the_latest_finished_work_gives_the_outcome() {
    assert_eq!(latest_outcome(Vec::new()), None);
    let picked = latest_outcome(vec![
        (AgentOutcome::Success, "2026-11-29T10:00:00Z".to_owned()),
        (AgentOutcome::Failed, "2026-11-29T10:05:00Z".to_owned()),
        (AgentOutcome::Success, "2026-11-29T09:00:00Z".to_owned()),
    ]);
    assert_eq!(
        picked,
        Some((AgentOutcome::Failed, "2026-11-29T10:05:00Z".to_owned()))
    );
}

#[test]
fn a_teammates_question_on_the_desktop_chat_is_the_teammate_waiting_not_main() {
    let empty_paused = HashSet::new();
    let beta_run = ActiveRunSignal {
        id: "beta-run".to_owned(),
        session_id: Some("inbox-beta@desktop".to_owned()),
        conversation_id: Some("inbox-beta@desktop".to_owned()),
        source: Some("agent:beta".to_owned()),
        ..run_signal(RunState::Running, Some("request_user_input"))
    };
    let question = InputRequest {
        run_id: Some("beta-run".to_owned()),
        ..input_req("desktop", "Ship the release?")
    };
    let runs = [beta_run];
    let requests = [question];
    let main = derive_agent_live_status(
        "main",
        ItemHealth::default(),
        &runs,
        &[],
        &requests,
        &empty_paused,
    );
    assert_eq!(main.pending_approval_count, 0);
    assert_ne!(main.mood, AgentMood::WaitingApproval);
    let beta = derive_agent_live_status(
        "beta",
        ItemHealth::default(),
        &runs,
        &[],
        &requests,
        &empty_paused,
    );
    assert_eq!(beta.mood, AgentMood::WaitingApproval);
    assert_eq!(beta.pending_approval_count, 1);

    // Main's own question on the desktop chat is still Main's.
    let main_question = InputRequest {
        run_id: None,
        ..input_req("desktop", "Which branch?")
    };
    let main = derive_agent_live_status(
        "main",
        ItemHealth::default(),
        &[],
        &[],
        std::slice::from_ref(&main_question),
        &empty_paused,
    );
    assert_eq!(main.mood, AgentMood::WaitingApproval);
}

#[test]
fn uuid_main_owns_desktop_activity_but_not_a_peers_explicit_request() {
    let main_id = "00000000-0000-4000-8000-000000000001";
    let peer_id = "00000000-0000-4000-8000-000000000002";
    let mut main_run = run_signal(RunState::Running, Some("web_search"));
    main_run.conversation_id = Some("desktop".into());
    main_run.session_id = Some("desktop".into());
    main_run.source = Some("desktop".into());
    let status = super::live_status::derive_agent_live_status_with_main(
        main_id,
        ItemHealth::default(),
        &[main_run],
        &[],
        &[],
        &HashSet::new(),
        main_id,
    );
    assert_eq!(status.mood, AgentMood::Researching);
    let req = InputRequest {
        agent_id: Some(peer_id.into()),
        ..input_req("desktop", "Approve?")
    };
    let status = super::live_status::derive_agent_live_status_with_main(
        main_id,
        ItemHealth::default(),
        &[],
        &[],
        &[req],
        &HashSet::new(),
        main_id,
    );
    assert_eq!(status.pending_approval_count, 0);
}
