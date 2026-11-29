use super::*;

#[test]
fn a_channel_conversation_and_its_lanes_name_the_channel() {
    assert_eq!(channel_of_conversation("channel-abc"), Some("abc"));
    assert_eq!(
        channel_of_conversation("inbox-sales@channel-abc"),
        Some("abc")
    );
    assert_eq!(channel_of_conversation("desktop"), None);
    assert_eq!(channel_of_conversation("inbox-sales@desktop"), None);
    assert_eq!(channel_of_conversation("inbox-sales"), None);
    assert_eq!(channel_of_conversation("channel-"), None);
}

#[test]
fn a_channel_sender_round_trips() {
    let sender = channel_sender("abc");
    assert_eq!(sender, "channel:abc");
    assert_eq!(channel_of_sender(&sender), Some("abc"));
    assert_eq!(channel_of_sender("main"), None);
    assert_eq!(channel_of_sender("channel:"), None);
}

#[test]
fn an_empty_or_marked_answer_says_nothing() {
    assert!(is_no_reply("  "));
    assert!(is_no_reply("[no_reply]"));
    assert!(!is_no_reply("Hello"));
}

#[test]
fn the_card_comes_before_the_outside_text() {
    let input = channel_turn_input(Some("Platform: Telegram"), "hi");
    let card = input.find("Platform: Telegram").unwrap();
    let text = input.find("## Message\nhi").unwrap();
    assert!(card < text);
}
