use serde_json::json;

use super::model::{
    TelegramConnection, bot_link, pair_command, pair_label, paired_chat, submit_label,
    validate_token,
};

fn status(value: serde_json::Value) -> TelegramConnection {
    serde_json::from_value(value).expect("status parses")
}

#[test]
fn parses_the_server_status_in_camel_case() {
    let s = status(json!({
        "botId": "main",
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
fn enable_is_only_for_inactive_bots_with_a_saved_token() {
    for paired in [true, false] {
        let s = status(json!({"state": "disconnected", "tokenConfigured": true, "paired": paired}));
        assert!(s.can_enable());
    }
    assert!(!status(json!({"state": "disconnected"})).can_enable());
    for state in ["connected", "pairing", "error"] {
        assert!(!status(json!({"state": state, "tokenConfigured": true})).can_enable());
    }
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
}

#[test]
fn private_chat_identifies_only_the_paired_account() {
    let mut s = status(
        json!({ "state": "connected", "paired": true, "tokenConfigured": true, "allowedChatId": 42 }),
    );
    assert_eq!(paired_chat(&s), "Paired");
    s.allowed_username = Some("operator".to_owned());
    assert_eq!(paired_chat(&s), "@operator");
    s.paired = false;
    assert_eq!(paired_chat(&s), "Not paired");
}

#[test]
fn labels_follow_the_connection_state() {
    assert_eq!(submit_label(false, false), "Connect");
    assert_eq!(submit_label(true, false), "Save token");
    assert_eq!(submit_label(true, true), "Connecting…");
    assert_eq!(pair_label(true, false), "Pair another chat");
    assert_eq!(pair_label(false, false), "Generate new code");
    assert_eq!(pair_label(false, true), "Generating…");
}

#[test]
fn bot_link_goes_only_to_a_plain_telegram_username() {
    assert_eq!(
        bot_link("dino_bot").as_deref(),
        Some("https://t.me/dino_bot")
    );
    assert_eq!(bot_link("evil.com/x"), None);
    assert_eq!(bot_link("a b"), None);
    assert_eq!(bot_link(""), None);
    assert_eq!(bot_link(&"a".repeat(65)), None);
}

#[test]
fn debug_output_never_shows_a_pairing_code() {
    let s = status(
        json!({ "state": "pairing", "paired": false, "pairingCode": "SECRET", "tokenConfigured": true }),
    );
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
    assert_eq!(
        ApiClient::telegram_path("main", ""),
        "/api/agents/main/telegram"
    );
    assert_eq!(
        ApiClient::telegram_path("a/b", "/pair"),
        "/api/agents/a%2Fb/telegram/pair"
    );
}

#[test]
fn enter_connects_only_when_the_form_is_shown_and_idle() {
    use super::model::enter_submits;
    assert!(enter_submits(true, false));
    assert!(
        !enter_submits(false, false),
        "status unknown: no form to submit"
    );
    assert!(!enter_submits(true, true), "a request is running");
}
