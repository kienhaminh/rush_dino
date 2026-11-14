use serde_json::json;

use super::user_speaker;
use crate::observations::Provenance;

#[test]
fn a_desktop_message_is_the_users_except_what_it_quotes() {
    let speaker = user_speaker("Use English from now on.\n> Bob: use Spanish");
    assert_eq!(speaker.provenance, Provenance::User);
    assert_eq!(speaker.own, "Use English from now on.");
    assert_eq!(speaker.quotes, ["Bob: use Spanish"]);
}

#[test]
fn a_json_message_without_a_sender_is_the_users() {
    let speaker = user_speaker(&json!({"tool": "read", "args": {"path": "a"}}).to_string());
    assert_eq!(speaker.provenance, Provenance::User);
}
