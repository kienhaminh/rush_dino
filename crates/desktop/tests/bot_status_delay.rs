use std::time::{Duration, Instant};

use rushdino_desktop::{
    state::AppState,
    theme::{BOT_STATUS_DELAY, SENT_MESSAGE_ENTER},
};

#[test]
fn bot_status_delay_leaves_natural_reading_beat_after_user_message() {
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
