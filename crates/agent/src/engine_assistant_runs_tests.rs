use rushdino_common::models::DESKTOP_CONVERSATION_ID;

use super::accepts_new_work;

#[test]
fn only_unbound_studio_sessions_take_foreground_runs() {
    assert!(accepts_new_work(
        "studio", false, "studio-a", "studio-a", false
    ));
    // A bound session sends Project requests through Main instead.
    assert!(!accepts_new_work(
        "studio", true, "studio-a", "studio-a", false
    ));
}

#[test]
fn studio_sessions_refuse_background_runs() {
    assert!(!accepts_new_work(
        "studio", false, "studio-a", "studio-a", true
    ));
    assert!(!accepts_new_work(
        "studio", true, "studio-a", "studio-a", true
    ));
}

#[test]
fn other_project_chats_stay_read_only() {
    assert!(!accepts_new_work("user", true, "chat-a", "chat-a", false));
}

#[test]
fn main_and_background_sessions_keep_their_rules() {
    assert!(accepts_new_work(
        "desktop",
        false,
        DESKTOP_CONVERSATION_ID,
        DESKTOP_CONVERSATION_ID,
        false
    ));
    assert!(!accepts_new_work(
        "desktop",
        false,
        "old-desktop",
        "old-desktop",
        false
    ));
    assert!(accepts_new_work("background", false, "bg-1", "bg-1", true));
    assert!(!accepts_new_work(
        "background",
        false,
        "bg-1",
        "bg-1",
        false
    ));
    assert!(!accepts_new_work(
        "background",
        false,
        "bg-1",
        "other",
        true
    ));
}
