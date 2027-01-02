use super::*;

#[test]
fn composer_message_into_text_appends_attachment_paths() {
    let message = ComposerMessage {
        request_id: "test".into(),
        draft: None,
        text: "Lift the melody".into(),
        skill_names: Vec::new(),
        attachments: vec![Attachment {
            path: "/tmp/lyrics-v2.md".into(),
            name: "lyrics-v2.md".into(),
            is_dir: false,
            size_bytes: None,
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
        skill_names: Vec::new(),
        attachments: Vec::new(),
    };
    assert_eq!(plain.into_text(), "hi");
}

#[test]
fn pending_copy_remains_snapshotted_during_an_intervening_edit() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.txt");
    std::fs::write(&original, b"selected bytes").unwrap();
    let store = ComposerDraftStore::new(dir.path().join("store"));
    let snapshot = store.snapshot(&original).unwrap();
    let visible = vec![Attachment::from_path(&original)];
    let pending = vec![("copy".into(), original.clone(), Some(snapshot.clone()))];
    let draft = ComposerDraft {
        text: "edited while copy finishes".into(),
        group_note: false,
        attachments: durable_paths(&visible, &pending),
        tokens: Vec::new(),
        request_id: "request".into(),
        skill_names: Vec::new(),
    };
    store.save("scope", &draft).unwrap();
    std::fs::write(&original, b"changed later").unwrap();
    let restored = store.load("scope").unwrap().unwrap();
    assert_eq!(
        std::fs::read(&restored.attachments[0]).unwrap(),
        b"selected bytes"
    );
    assert_eq!(restored.text, "edited while copy finishes");
}

#[test]
fn submitted_draft_retirement_preserves_later_edits_and_other_scopes() {
    let sent_empty = Composer::empty_draft();
    let mut state = DraftState::default();
    state.drafts.insert("first".into(), sent_empty.clone());
    assert!(draft_is_unchanged(
        &state,
        Some("first"),
        "first",
        &sent_empty
    ));
    assert!(!draft_is_unchanged(
        &state,
        Some("second"),
        "first",
        &sent_empty
    ));
    state.drafts.get_mut("first").unwrap().text = "later edit".into();
    assert!(!draft_is_unchanged(
        &state,
        Some("first"),
        "first",
        &sent_empty
    ));

    let dir = tempfile::tempdir().unwrap();
    let store = ComposerDraftStore::new(dir.path().join("store"));
    let state = Mutex::new(DraftState::default());
    let sent = ComposerDraft {
        text: "yes".into(),
        ..Composer::empty_draft()
    };
    let next = ComposerDraft {
        text: "new message".into(),
        ..Composer::empty_draft()
    };
    for (cached, saved, retired) in [
        (&sent, &sent, true),
        (&sent, &next, true),
        (&next, &next, false),
    ] {
        store.save("a", saved).unwrap();
        state
            .lock()
            .unwrap()
            .drafts
            .insert("a".into(), cached.clone());
        assert_eq!(retire_submitted_draft(&state, &store, "a", &sent), retired);
        assert_eq!(
            store.load("a").unwrap().as_ref(),
            (saved == &next).then_some(&next)
        );
        assert_eq!(
            state.lock().unwrap().drafts.get("a"),
            (!retired).then_some(&next)
        );
    }
}

#[test]
fn out_of_order_copy_completion_persists_selection_order_across_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = ["first.txt", "second.txt", "third.txt"]
        .iter()
        .map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, name).unwrap();
            path
        })
        .collect();
    let store = ComposerDraftStore::new(dir.path().join("store"));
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
    let restored = ComposerDraftStore::new(dir.path().join("store"))
        .load("one")
        .unwrap()
        .unwrap();
    assert_eq!(restored.attachments, snapshots);
    assert_eq!(state.drafts.get("two"), Some(&other));
}

#[test]
fn attachments_detect_kinds_badges_sizes_and_drop_overlay_copy() {
    assert!(is_image_attachment_path("/tmp/photo.PNG"));
    assert!(is_image_attachment_path("/tmp/photo.webp"));
    assert!(!is_image_attachment_path("/tmp/notes.md"));

    let img_attachment = Attachment {
        path: "/tmp/screenshot.jpg".into(),
        name: "screenshot.jpg".into(),
        is_dir: false,
        size_bytes: Some(2_048),
    };
    assert!(img_attachment.is_image());
    assert_eq!(img_attachment.subtitle(), "JPG, 2 KB");

    let dir_attachment = Attachment {
        path: "/tmp/images.png".into(),
        name: "images.png".into(),
        is_dir: true,
        size_bytes: None,
    };
    assert!(!dir_attachment.is_image());
    assert_eq!(dir_attachment.category(), AttachmentCategory::Folder);
    assert_eq!(dir_attachment.subtitle(), "Folder");

    for (name, category) in [
        ("contract.pdf", AttachmentCategory::Pdf),
        ("proposal.docx", AttachmentCategory::Document),
        ("sheet.xlsx", AttachmentCategory::Spreadsheet),
        ("schema.json", AttachmentCategory::Data),
        ("main.rs", AttachmentCategory::Code),
        ("voice.mp3", AttachmentCategory::Audio),
        ("demo.mp4", AttachmentCategory::Video),
        ("bundle.zip", AttachmentCategory::Archive),
    ] {
        assert_eq!(attachment_category(name, false), category, "{name}");
    }

    assert_eq!(AttachmentCategory::Pdf.badge_label("contract.pdf"), "PDF");
    assert_eq!(
        AttachmentCategory::Document.badge_label("notes.markdown"),
        "DOC"
    );
    assert_eq!(
        AttachmentCategory::Document.kind_description("notes.markdown"),
        "Markdown"
    );
    assert_eq!(
        AttachmentCategory::Document.kind_description("proposal.docx"),
        "Document"
    );
    assert_eq!(
        AttachmentCategory::Spreadsheet.kind_description("budget.csv"),
        "Spreadsheet"
    );

    for (bytes, label) in [
        (512, "512 B"),
        (1536, "2 KB"),
        (2 * 1024 * 1024 + 512 * 1024, "2.5 MB"),
    ] {
        assert_eq!(format_file_size(bytes), label);
    }

    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("brief.pdf");
    std::fs::write(&pdf, b"0123456789").unwrap();
    let attachment = Attachment::from_path(&pdf);
    assert_eq!(attachment.category(), AttachmentCategory::Pdf);
    assert_eq!(attachment.size_bytes, Some(10));
    assert_eq!(attachment.subtitle(), "PDF, 10 B");

    assert_eq!(
        drop_overlay_copy(&[PathBuf::from("/tmp/a.png")]),
        (KitIcon::Image, "Drop to attach image".to_owned())
    );
    assert_eq!(
        drop_overlay_copy(&[PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.jpeg")]),
        (KitIcon::Images, "Drop to attach 2 images".to_owned())
    );
    assert_eq!(
        drop_overlay_copy(&[PathBuf::from("/tmp/report.pdf")]),
        (KitIcon::FileText, "Drop to attach PDF".to_owned())
    );
    assert_eq!(
        drop_overlay_copy(&[
            PathBuf::from("/tmp/brief.docx"),
            PathBuf::from("/tmp/notes.md")
        ]),
        (KitIcon::FileText, "Drop to attach 2 documents".to_owned())
    );
    assert_eq!(
        drop_overlay_copy(&[PathBuf::from("/tmp/budget.xlsx")]),
        (
            KitIcon::FileSpreadsheet,
            "Drop to attach spreadsheet".to_owned()
        )
    );
    assert_eq!(
        drop_overlay_copy(&[PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/spec.md")]),
        (KitIcon::Files, "Drop to attach 2 files".to_owned())
    );
    assert_eq!(
        drop_overlay_copy(&[std::env::temp_dir()]),
        (KitIcon::Folder, "Drop to attach folder".to_owned())
    );
}

#[test]
fn mention_typing_inserts_trigger_recognized_by_mention_query() {
    for before in ["", "Check ", "Check", "line one\n", "Ask @Designer"] {
        let typed = mention_typing(before);
        let text = format!("{before}{typed}");
        assert_eq!(
            mention_query(&text, text.len()),
            Some((text.len() - 1, "")),
            "{before:?} + {typed:?}"
        );
    }
    assert_eq!(mention_typing("Check"), " @");
    assert_eq!(mention_typing("Check "), "@");
}
