use serde_json::json;

use super::model::{TelegramConnection, bot_link, pair_command};

fn status(value: serde_json::Value) -> TelegramConnection {
    serde_json::from_value(value).expect("status parses")
}

#[test]
fn telegram_connection_deserializes_camel_case_and_formats_pair_command() {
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
fn bot_link_accepts_only_valid_telegram_usernames() {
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
fn telegram_connection_debug_redacts_pairing_code() {
    let s = status(
        json!({ "state": "pairing", "paired": false, "pairingCode": "SECRET", "tokenConfigured": true }),
    );
    assert!(!format!("{s:?}").contains("SECRET"));
}

#[test]
fn telegram_path_percent_encodes_bot_id() {
    use crate::client::ApiClient;
    assert_eq!(
        ApiClient::telegram_path("main", ""),
        "/api/bots/main/telegram"
    );
    assert_eq!(
        ApiClient::telegram_path("a/b", "/pair"),
        "/api/bots/a%2Fb/telegram/pair"
    );
}
