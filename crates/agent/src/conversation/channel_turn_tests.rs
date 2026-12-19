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
fn telegram_chats_their_lanes_and_cards_serve_telegram() {
    let chat = |id: &str| ToolExecutionContext {
        conversation_id: Some(id.to_owned()),
        ..Default::default()
    };
    for id in [
        "channel-abc",
        "inbox-sales@channel-abc",
        "telegram-dm:main:1:2",
        "inbox-sales@telegram-dm:sales:1:2",
    ] {
        assert!(serves_telegram(&chat(id)), "{id}");
    }
    for id in [
        "desktop",
        "session-1",
        "desktop-peer:sales",
        "group:g1:main",
        "inbox-sales@desktop",
    ] {
        assert!(!serves_telegram(&chat(id)), "{id}");
    }
    assert!(!serves_telegram(&ToolExecutionContext::default()));
    assert!(serves_telegram(&ToolExecutionContext {
        channel_group: true,
        ..chat("desktop")
    }));
    assert!(serves_telegram(&ToolExecutionContext {
        channel_receipt_id: Some("receipt".into()),
        ..Default::default()
    }));
    assert!(serves_telegram(&ToolExecutionContext {
        telegram_card_dm_id: Some("telegram-dm:main:1:2".into()),
        ..Default::default()
    }));
    assert!(serves_telegram(&ToolExecutionContext {
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: None,
            conversation_id: "telegram-dm:main:1:2".into(),
        }),
        ..chat("inbox-sales@main")
    }));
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

#[test]
fn channel_workspace_accepts_only_the_speaking_bots_real_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let main = home.join("work");
    let alice = home.join("agents/alice/workspace");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(&alice).unwrap();
    assert_eq!(channel_workspace(&home, "main", None, true).unwrap(), main);
    assert_eq!(
        channel_workspace(&home, "alice", Some(&alice), false).unwrap(),
        alice
    );
    assert!(channel_workspace(&home, "alice", None, false).is_err());
    assert!(channel_workspace(&home, "alice", Some(&main), false).is_err());
    assert!(channel_workspace(&home, "main", Some(&main), false).is_err());
    assert_eq!(
        channel_workspace(&home, "uuid-main", None, true).unwrap(),
        main
    );
    assert!(channel_workspace(&home, "../alice", Some(&alice), false).is_err());
    #[cfg(unix)]
    {
        let bob = home.join("agents/bob/workspace");
        std::fs::create_dir_all(bob.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&alice, &bob).unwrap();
        assert!(channel_workspace(&home, "bob", Some(&bob), false).is_err());
    }
}
