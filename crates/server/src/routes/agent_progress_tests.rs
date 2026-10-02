use chrono::{Duration, Utc};

use rushdino_agent::{
    agent_progress::build_lanes_from_events, AgentProgressAgentIdentity, AgentProgressEvent,
};

#[test]
fn finished_cards_go_to_recent_or_blocked_by_outcome() {
    let now = Utc::now();
    for (started, completed, is_error) in [
        (Duration::minutes(4), Duration::minutes(3), false),
        (Duration::seconds(40), Duration::seconds(10), true),
    ] {
        let lanes = build_lanes_from_events(
            vec![AgentProgressAgentIdentity {
                id: "researcher".to_owned(),
                name: "Researcher".to_owned(),
                emoji: "🧭".to_owned(),
            }],
            vec![AgentProgressEvent {
                id: "card-1".to_owned(),
                agent_id: "researcher".to_owned(),
                title: "Compile source notes".to_owned(),
                source_tool: "delegate_to_agent".to_owned(),
                conversation_id: "conv-1".to_owned(),
                started_at: now - started,
                completed_at: now - completed,
                is_error,
            }],
            8,
            90,
            now,
        );

        let lane = lanes
            .into_iter()
            .find(|item| item.agent_id == "researcher")
            .expect("researcher lane exists");
        let (filled, empty) = if is_error {
            (&lane.columns.blocked, &lane.columns.recent)
        } else {
            (&lane.columns.recent, &lane.columns.blocked)
        };
        assert_eq!(filled.len(), 1, "is_error={is_error}");
        assert_eq!(filled[0].is_error, is_error);
        assert_eq!(empty.len(), 0, "is_error={is_error}");
        assert_eq!(lane.columns.now.len(), 0, "is_error={is_error}");
    }
}

#[test]
fn unknown_agent_fallback_creates_lane() {
    let now = Utc::now();
    let lanes = build_lanes_from_events(
        vec![],
        vec![AgentProgressEvent {
            id: "card-1".to_owned(),
            agent_id: "nonexistent-agent".to_owned(),
            title: "Compile source notes".to_owned(),
            source_tool: "delegate_to_agent".to_owned(),
            conversation_id: "conv-1".to_owned(),
            started_at: now - Duration::seconds(80),
            completed_at: now - Duration::seconds(20),
            is_error: false,
        }],
        8,
        90,
        now,
    );

    let lane = lanes
        .into_iter()
        .find(|item| item.agent_id == "nonexistent-agent")
        .expect("fallback lane exists");
    assert_eq!(lane.name, "Nonexistent Agent");
    assert_eq!(lane.emoji, "❔");
    assert_eq!(lane.columns.now.len(), 1);
}
