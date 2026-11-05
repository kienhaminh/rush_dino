use super::*;
use grammers_session::Session;

#[tokio::test]
async fn session_auth_keys_survive_reload_and_cannot_overwrite_rotated_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("config.toml");
    let credentials_path = temp.path().join("credentials.toml");
    let mut credentials = CredentialsConfig {
        telegram_bot_token: Some("123456789:abcdefghijklmnopqrstuvwxyz123456789".into()),
        telegram_api_id: Some(123),
        telegram_api_hash: Some("0123456789abcdef0123456789abcdef".into()),
        ..Default::default()
    };
    credentials.save_to_path(&credentials_path).unwrap();
    let session = DurableSession::load(&config_path, &credentials_path, &credentials).unwrap();
    let mut dc = session.dc_option(2).unwrap().unwrap();
    dc.auth_key = Some([42; 256]);
    session.set_dc_option(&dc).await.unwrap();
    session.set_home_dc_id(2).await.unwrap();
    let stored = CredentialsConfig::load_from_path(&credentials_path).unwrap();
    let reopened = DurableSession::load(&config_path, &credentials_path, &stored).unwrap();
    assert_eq!(reopened.home_dc_id().unwrap(), 2);
    assert_eq!(
        reopened.dc_option(2).unwrap().unwrap().auth_key,
        Some([42; 256])
    );
    credentials.telegram_api_hash = Some("1123456789abcdef0123456789abcdef".into());
    credentials.telegram_mtproto_session = None;
    credentials.save_to_path(&credentials_path).unwrap();
    assert!(session.set_home_dc_id(3).await.is_err());
    assert!(CredentialsConfig::load_from_path(&credentials_path)
        .unwrap()
        .telegram_mtproto_session
        .is_none());
}

#[test]
fn outgoing_rpc_keeps_durable_id_and_forum_reply_destination() {
    let request = send_request(1122334455, "hello", Some(22), Some(31), -8723).unwrap();
    assert_eq!(request.random_id, -8723);
    assert_eq!(request.message, "hello");
    assert!(
        matches!(request.peer, tl::enums::InputPeer::User(ref user) if user.user_id == 1122334455)
    );
    assert!(
        matches!(request.reply_to, Some(tl::enums::InputReplyTo::Message(ref reply)) if reply.reply_to_msg_id == 31 && reply.top_msg_id == Some(22))
    );
    let request = send_request(-1001234567890, "topic", Some(22), None, 817).unwrap();
    assert!(
        matches!(request.peer, tl::enums::InputPeer::Channel(ref channel) if channel.channel_id == 1234567890)
    );
    assert!(
        matches!(request.reply_to, Some(tl::enums::InputReplyTo::Message(ref reply)) if reply.reply_to_msg_id == 22 && reply.top_msg_id.is_none())
    );
    assert!(send_request(0, "invalid", None, None, 1).is_err());
    assert!(send_request(1, "invalid", None, None, 0).is_err());
}

#[test]
fn only_matching_server_message_ack_confirms_delivery() {
    let ack = |random_id| {
        tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![tl::types::UpdateMessageId { random_id, id: 45 }.into()],
            users: vec![],
            chats: vec![],
            date: 0,
            seq: 0,
        })
    };
    assert!(acknowledges(&ack(123), 123));
    assert!(!acknowledges(&ack(124), 123));
    assert!(!acknowledges(&tl::enums::Updates::TooLong, 123));
}
