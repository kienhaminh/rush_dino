use super::*;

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
