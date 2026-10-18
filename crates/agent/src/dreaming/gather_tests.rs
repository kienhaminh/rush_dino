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
fn in_a_telegram_group_only_the_owner_speaks_for_the_user() {
    let group = |owner: bool| {
        json!({"chat": {"id": 7}, "sender": {"id": 9, "name": "Ana", "owner": owner},
               "text": "Keep replies short.\n> Bob: write more"})
        .to_string()
    };
    let owner = user_speaker(&group(true));
    assert_eq!(owner.provenance, Provenance::User);
    assert_eq!(owner.own, "Keep replies short.");
    assert_eq!(owner.quotes, ["Bob: write more"]);

    let member = user_speaker(&group(false));
    assert_eq!(member.provenance, Provenance::ThirdParty);
    assert!(
        member.own.starts_with("Keep replies short."),
        "{}",
        member.own
    );
    assert!(member.quotes.is_empty());
}

#[test]
fn a_json_message_without_a_sender_is_the_users() {
    let speaker = user_speaker(&json!({"tool": "read", "args": {"path": "a"}}).to_string());
    assert_eq!(speaker.provenance, Provenance::User);
}
