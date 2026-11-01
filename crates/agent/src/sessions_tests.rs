use super::*;

fn agent_in(project: Option<&str>) -> Caller {
    Caller {
        actor: "bronto".into(),
        project: project.map(str::to_owned),
        ..Default::default()
    }
}

#[test]
fn a_filter_lists_one_project_or_only_general_sessions() {
    let all = SessionFilter::default();
    let one = SessionFilter {
        project: Some("p1".into()),
        global: false,
    };
    let general = SessionFilter {
        project: Some("p1".into()),
        global: true,
    };
    assert!(all.admits(Some("p2"), None));
    assert!(all.admits(None, None));
    assert!(one.admits(Some("p1"), None));
    assert!(!one.admits(Some("p2"), None));
    assert!(!one.admits(None, None));
    assert!(general.admits(None, None));
    assert!(!general.admits(Some("p1"), None));
}

#[test]
fn an_agent_lists_only_its_project_s_sessions_and_main_in_a_project_also_general_ones() {
    let inside = agent_in(Some("p1"));
    let outside = agent_in(None);
    let all = SessionFilter::default();
    // Negative first: an agent other than Main never lists a general session.
    assert!(!all.admits(None, Some(&inside)));
    assert!(!all.admits(Some("p2"), Some(&inside)));
    assert!(!all.admits(None, Some(&outside)));
    assert!(!all.admits(Some("p2"), Some(&outside)));
    let other = SessionFilter {
        project: Some("p2".into()),
        global: false,
    };
    assert!(!other.admits(Some("p2"), Some(&inside)));
    assert!(all.admits(Some("p1"), Some(&inside)));

    let main_in = |project: Option<&str>| Caller {
        actor: crate::caller::MAIN.into(),
        project: project.map(str::to_owned),
        turn: crate::caller::Turn::Main,
        ..Default::default()
    };
    assert!(all.admits(None, Some(&main_in(Some("p1")))));
    assert!(!all.admits(Some("p2"), Some(&main_in(Some("p1")))));
    assert!(all.admits(Some("p2"), Some(&main_in(None))));
}

#[test]
fn status_prefers_archived_then_waiting_then_activity() {
    let now = Utc::now();
    let old = now - Duration::hours(2);
    assert_eq!(
        session_status(true, &[RunState::Running], now, now),
        "archived"
    );
    assert_eq!(
        session_status(
            false,
            &[RunState::Blocked, RunState::AwaitingInput],
            old,
            now
        ),
        "awaiting_input"
    );
    assert_eq!(
        session_status(false, &[RunState::Blocked], old, now),
        "blocked"
    );
    assert_eq!(
        session_status(false, &[RunState::Running], old, now),
        "active"
    );
    assert_eq!(session_status(false, &[], now, now), "active");
    assert_eq!(
        session_status(false, &[RunState::Completed], old, now),
        "idle"
    );
}
