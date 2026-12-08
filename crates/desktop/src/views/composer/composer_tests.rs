use super::*;

#[test]
fn attachments_follow_the_text_by_their_local_paths() {
    let message = ComposerMessage {
        text: "Lift the melody".into(),
        attachments: vec![Attachment {
            path: "/tmp/lyrics-v2.md".into(),
            name: "lyrics-v2.md".into(),
            is_dir: false,
        }],
    };
    assert_eq!(
        message.into_text(),
        "Lift the melody\n\nAttached:\n- /tmp/lyrics-v2.md"
    );
    let plain = ComposerMessage {
        text: "hi".into(),
        attachments: Vec::new(),
    };
    assert_eq!(plain.into_text(), "hi");
}

#[test]
fn tags_wear_their_kind_icon() {
    assert_eq!(token_icon("s1\u{1f}App.canvas"), KitIcon::PanelsTopLeft);
    assert_eq!(token_icon("s1\u{1f}assets"), KitIcon::Folder);
    assert_eq!(token_icon("s1\u{1f}"), KitIcon::Folder);
    assert_eq!(token_icon("s1\u{1f}a/song.song"), KitIcon::Music);
}
