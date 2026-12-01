use serde_json::json;

use super::model::{
    TelegramConnection, bot_link, connect_body, pair_command, paired_line, pair_label,
    submit_label, validate_token,
};

fn status(value: serde_json::Value) -> TelegramConnection {
    serde_json::from_value(value).expect("status parses")
}

#[test]
fn parses_the_server_status_in_camel_case() {
    let s = status(json!({
        "agentId": "main",
        "connected": false,
        "state": "pairing",
        "botUsername": "dino_bot",
        "paired": false,
        "pairingCode": "AB12CD",
        "tokenConfigured": true,
    }));
    assert_eq!(s.state, "pairing");
    assert_eq!(pair_command(&s).as_deref(), Some("/pair AB12CD"));
    assert!(s.token_configured);
}

#[test]
fn an_expired_code_has_no_command() {
    let s = status(json!({ "state": "pairing", "paired": false, "tokenConfigured": true }));
    assert_eq!(pair_command(&s), None);
}

#[test]
fn token_is_trimmed_and_required() {
    assert_eq!(validate_token("  123:ABC  "), Ok("123:ABC".to_owned()));
    assert_eq!(
        validate_token("   "),
        Err("Enter a Telegram bot token from @BotFather.")
    );
    assert_eq!(connect_body("123:ABC"), json!({ "botToken": "123:ABC" }));
}

#[test]
fn paired_line_prefers_the_username_then_the_chat() {
    let mut s = status(json!({ "state": "connected", "paired": true, "tokenConfigured": true }));
    assert_eq!(paired_line(&s), "Private DM paired");
    s.allowed_chat_id = Some(42);
    assert_eq!(paired_line(&s), "Chat ID 42");
    s.allowed_username = Some("operator".to_owned());
    assert_eq!(paired_line(&s), "Paired with @operator");
}

#[test]
fn labels_follow_the_web_dialog() {
    assert_eq!(submit_label(false, false), "Connect");
    assert_eq!(submit_label(true, false), "Save token");
    assert_eq!(submit_label(true, true), "Connecting…");
    assert_eq!(pair_label(true, false), "Pair another chat");
    assert_eq!(pair_label(false, false), "New code");
    assert_eq!(pair_label(false, true), "Generating…");
}

#[test]
fn bot_link_goes_only_to_a_plain_telegram_username() {
    assert_eq!(bot_link("dino_bot").as_deref(), Some("https://t.me/dino_bot"));
    assert_eq!(bot_link("evil.com/x"), None);
    assert_eq!(bot_link("a b"), None);
    assert_eq!(bot_link(""), None);
    assert_eq!(bot_link(&"a".repeat(65)), None);
}

#[test]
fn debug_output_never_shows_a_pairing_code() {
    let s = status(json!({ "state": "pairing", "paired": false, "pairingCode": "SECRET", "tokenConfigured": true }));
    assert!(!format!("{s:?}").contains("SECRET"));
}

#[test]
fn the_dialog_stays_open_while_a_request_runs() {
    use super::model::may_close;
    assert!(!may_close(true));
    assert!(may_close(false));
}

#[test]
fn a_status_read_sent_before_an_action_is_dropped() {
    use super::model::read_is_current;
    assert!(read_is_current(3, 3));
    assert!(!read_is_current(2, 3), "an action started after the read");
}

#[test]
fn routes_keep_the_token_in_the_body_and_escape_the_bot_id() {
    use crate::client::ApiClient;
    assert_eq!(ApiClient::telegram_path("main", ""), "/api/agents/main/telegram");
    assert_eq!(ApiClient::telegram_path("a/b", "/pair"), "/api/agents/a%2Fb/telegram/pair");
    assert_eq!(super::model::connect_body("123:ABC"), serde_json::json!({ "botToken": "123:ABC" }));
}

#[test]
fn enter_connects_only_when_the_form_is_shown_and_idle() {
    use super::model::enter_submits;
    assert!(enter_submits(true, false));
    assert!(!enter_submits(false, false), "status unknown: no form to submit");
    assert!(!enter_submits(true, true), "a request is running");
}
