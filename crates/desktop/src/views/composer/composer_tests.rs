use super::*;

#[test]
fn attachments_follow_the_text_by_their_local_paths() {
    let message = ComposerMessage {
        request_id: "test".into(),
        draft: None,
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
        request_id: "test".into(),
        draft: None,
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

#[test]
fn attachments_are_listed_after_the_text_by_their_paths() {
    assert_eq!(super::attached_text("hi", &[]), "hi");
    assert_eq!(
        super::attached_text("look", &["/data/home/work/uploads/a.png".to_owned()]),
        "look\n\nAttached:\n- /data/home/work/uploads/a.png"
    );
}

#[test]
fn pending_copy_remains_snapshotted_during_an_intervening_edit() {
    let base = std::env::temp_dir().join(format!("composer-race-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let original = base.join("original.txt");
    std::fs::write(&original, b"selected bytes").unwrap();
    let store = ComposerDraftStore::new(base.join("store"));
    let snapshot = store.snapshot(&original).unwrap();
    let visible = vec![Attachment::from_path(&original)];
    let pending = vec![("copy".into(), original.clone(), Some(snapshot.clone()))];
    let draft = ComposerDraft {
        text: "edited while copy finishes".into(),
        attachments: durable_paths(&visible, &pending),
        tokens: Vec::new(),
        request_id: "request".into(),
    };
    store.save("scope", &draft).unwrap();
    std::fs::write(&original, b"changed later").unwrap();
    let restored = store.load("scope").unwrap().unwrap();
    assert_eq!(
        std::fs::read(&restored.attachments[0]).unwrap(),
        b"selected bytes"
    );
    assert_eq!(restored.text, "edited while copy finishes");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn completion_only_clears_unchanged_originating_draft() {
    let sent = Composer::empty_draft();
    let mut state = DraftState::default();
    state.drafts.insert("first".into(), sent.clone());
    assert!(draft_is_unchanged(&state, Some("first"), "first", &sent));
    assert!(!draft_is_unchanged(&state, Some("second"), "first", &sent));
    state.drafts.get_mut("first").unwrap().text = "later edit".into();
    assert!(!draft_is_unchanged(&state, Some("first"), "first", &sent));
}

#[test]
fn out_of_order_copy_completion_persists_selection_order_across_scopes() {
    let base = std::env::temp_dir().join(format!("composer-order-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let paths: Vec<_> = ["first.txt", "second.txt", "third.txt"]
        .iter()
        .map(|name| {
            let path = base.join(name);
            std::fs::write(&path, name).unwrap();
            path
        })
        .collect();
    let store = ComposerDraftStore::new(base.join("store"));
    let snapshots: Vec<_> = paths
        .iter()
        .map(|path| store.snapshot(path).unwrap())
        .collect();
    let mut state = DraftState::default();
    state.ordered.insert(
        "one".into(),
        paths
            .iter()
            .map(|path| Attachment::from_path(path))
            .collect(),
    );
    state.pending.insert(
        "one".into(),
        paths
            .iter()
            .enumerate()
            .map(|(i, path)| (i.to_string(), path.clone(), None))
            .collect(),
    );
    let other = ComposerDraft {
        text: "other scope".into(),
        ..Composer::empty_draft()
    };
    state.drafts.insert("two".into(), other.clone());
    for i in [2, 0, 1] {
        assert!(record_snapshot(
            &mut state,
            "one",
            &i.to_string(),
            &snapshots[i]
        ));
        store.save("one", state.drafts.get("one").unwrap()).unwrap();
    }
    let restored = ComposerDraftStore::new(base.join("store"))
        .load("one")
        .unwrap()
        .unwrap();
    assert_eq!(restored.attachments, snapshots);
    assert_eq!(state.drafts.get("two"), Some(&other));
    std::fs::remove_dir_all(base).unwrap();
}
