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
        group_note: false,
        question: None,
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
fn accepted_inactive_question_stays_retired_without_erasing_later_edits() {
    let dir = tempfile::tempdir().unwrap();
    let store = ComposerDraftStore::new(dir.path().join("store"));
    let state = Mutex::new(DraftState::default());
    let sent = ComposerDraft {
        text: "yes".into(),
        question: Some(("q1".into(), "Proceed?".into())),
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

#[test]
fn image_attachment_and_drop_overlay_copy_detect_file_kinds() {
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

    let tmp_dir = std::env::temp_dir();
    assert_eq!(
        drop_overlay_copy(&[tmp_dir]),
        (KitIcon::Folder, "Drop to attach folder".to_owned())
    );
}

#[test]
fn attachment_category_size_and_badges_cover_rich_file_types() {
    assert_eq!(
        attachment_category("contract.pdf", false),
        AttachmentCategory::Pdf
    );
    assert_eq!(
        attachment_category("proposal.docx", false),
        AttachmentCategory::Document
    );
    assert_eq!(
        attachment_category("sheet.xlsx", false),
        AttachmentCategory::Spreadsheet
    );
    assert_eq!(
        attachment_category("schema.json", false),
        AttachmentCategory::Data
    );
    assert_eq!(
        attachment_category("main.rs", false),
        AttachmentCategory::Code
    );
    assert_eq!(
        attachment_category("voice.mp3", false),
        AttachmentCategory::Audio
    );
    assert_eq!(
        attachment_category("demo.mp4", false),
        AttachmentCategory::Video
    );
    assert_eq!(
        attachment_category("bundle.zip", false),
        AttachmentCategory::Archive
    );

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

    assert_eq!(format_file_size(512), "512 B");
    assert_eq!(format_file_size(1536), "2 KB");
    assert_eq!(format_file_size(2 * 1024 * 1024 + 512 * 1024), "2.5 MB");

    let base = std::env::temp_dir().join(format!("composer-meta-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let pdf = base.join("brief.pdf");
    std::fs::write(&pdf, b"0123456789").unwrap();
    let attachment = Attachment::from_path(&pdf);
    assert_eq!(attachment.category(), AttachmentCategory::Pdf);
    assert_eq!(attachment.size_bytes, Some(10));
    assert_eq!(attachment.subtitle(), "PDF, 10 B");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn the_mention_button_opens_the_picker_wherever_the_caret_is() {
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

#[test]
fn the_dictation_wave_stays_in_its_row_and_fades_at_both_ends() {
    let count = 120;
    for step in 0..40 {
        let t = step as f32 * 0.137;
        for i in 0..count {
            let h = wave_bar_height(i, count, t);
            assert!(
                (WAVE_REST..=WAVE_HEIGHT).contains(&h),
                "bar {i} at {t}: {h}"
            );
        }
        let faded = WAVE_REST + (WAVE_HEIGHT - WAVE_REST) / 6.0 + 0.001;
        assert!(wave_bar_height(0, count, t) <= faded);
        assert!(wave_bar_height(count - 1, count, t) <= faded);
    }
    // Bars move on their own: a frame later the wave has changed.
    let a: Vec<f32> = (0..count).map(|i| wave_bar_height(i, count, 1.0)).collect();
    let b: Vec<f32> = (0..count).map(|i| wave_bar_height(i, count, 1.1)).collect();
    assert_ne!(a, b);
}

#[test]
fn rapid_draft_edits_coalesce_and_flush_latest_state() {
    let base = std::env::temp_dir().join(format!("composer-coalesce-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let store = ComposerDraftStore::new(base.join("store"));
    let state = Mutex::new(DraftState::default());
    let io_lock = Mutex::new(());
    let scope = "chat-coalesce".to_owned();

    // Queue 20 rapid edits before any disk write happens.
    for i in 1..=20 {
        let mut locked = state.lock().unwrap();
        let rev = locked.next_revision;
        locked.next_revision = locked.next_revision.wrapping_add(1);
        locked.drafts.insert(
            scope.clone(),
            ComposerDraft {
                text: format!("draft {i}"),
                request_id: format!("req-{i}"),
                ..Composer::empty_draft()
            },
        );
        locked.dirty_scopes.insert(scope.clone(), rev);
    }

    // One save cycle persists the latest coalesced revision and clears dirty_scopes.
    let (_scope, rev, draft) = {
        let locked = state.lock().unwrap();
        let (k, &rev) = locked.dirty_scopes.iter().next().unwrap();
        (k.clone(), rev, locked.drafts.get(k).cloned().unwrap())
    };
    let _io = io_lock.lock().unwrap();
    store.save(&scope, &draft).unwrap();
    {
        let mut locked = state.lock().unwrap();
        if locked.dirty_scopes.get(&scope) == Some(&rev) {
            locked.dirty_scopes.remove(&scope);
        }
    }
    drop(_io);

    assert!(state.lock().unwrap().dirty_scopes.is_empty());
    let restored = store.load(&scope).unwrap().unwrap();
    assert_eq!(restored.text, "draft 20");
    assert_eq!(restored.request_id, "req-20");

    // Second lock/save reuses existing directories without failing.
    let updated = ComposerDraft {
        text: "draft 21".into(),
        request_id: "req-21".into(),
        ..restored
    };
    store.save(&scope, &updated).unwrap();
    assert_eq!(store.load(&scope).unwrap().unwrap().text, "draft 21");

    std::fs::remove_dir_all(base).unwrap();
}

// Failure case: the chat box shows what is picked, and the bots never hear of it.
#[test]
fn a_message_names_what_is_picked_in_the_file() {
    assert_eq!(selected_text("Louder", None), "Louder");
    assert_eq!(
        selected_text("Louder", Some(&"Chorus, line 2".to_owned().into())),
        "Louder\n\nSelected in the file: Chorus, line 2"
    );
}
