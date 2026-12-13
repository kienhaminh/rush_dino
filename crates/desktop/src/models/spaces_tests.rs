use serde_json::json;

use super::*;

fn entry(path: &str, kind: FileKind) -> TreeEntry {
    TreeEntry {
        path: path.into(),
        kind,
        ..Default::default()
    }
}

fn sample() -> Vec<TreeEntry> {
    vec![
        entry("Release notes.md", FileKind::Doc),
        entry("assets", FileKind::Folder),
        entry("assets/hero.png", FileKind::Image),
        entry("App.canvas", FileKind::Canvas),
        entry("reports", FileKind::Folder),
        entry("reports/fix.md", FileKind::Doc),
    ]
}

#[test]
fn reads_the_tree_route_shape() {
    let tree: SpaceTree = serde_json::from_value(json!({
        "space": { "id": "s1", "name": "RushDino app", "path": "/Users/k/Code/RushDino" },
        "entries": [
            { "path": "assets", "kind": "folder", "childCount": 4 },
            { "path": "Launch theme.song", "kind": "song", "size": 2048, "modifiedAt": "2026-12-06T10:00:00Z", "lastEditor": "Songwriter" },
            { "path": "x.weird", "kind": "hologram" }
        ],
        "truncated": false
    }))
    .unwrap();
    assert_eq!(tree.entries[0].kind, FileKind::Folder);
    assert_eq!(entry_detail(&tree.entries[0]), "4 items");
    assert_eq!(entry_detail(&tree.entries[1]), "Song · 2 KB");
    assert_eq!(tree.entries[2].kind, FileKind::Other);
}

#[test]
fn folder_contents_show_direct_entries_and_ordered_previews() {
    let mut entries = sample();
    entries.extend([
        entry("assets/z.png", FileKind::Image),
        entry("assets/B", FileKind::Folder),
        entry("assets/a", FileKind::Folder),
        entry("assets/a/nested.md", FileKind::Doc),
        entry("empty", FileKind::Folder),
        entry("app.canvas", FileKind::Canvas),
    ]);
    let root = folder_contents(&entries, "", FileFilter::All);
    assert_eq!(
        root.folders
            .iter()
            .map(|f| f.entry.path.as_str())
            .collect::<Vec<_>>(),
        ["assets", "empty", "reports"]
    );
    assert_eq!(root.folders[0].sample, ["a", "B"]);
    assert!(root.folders[1].sample.is_empty());
    assert_eq!(
        root.counts,
        [
            (FileFilter::All, 7),
            (FileFilter::Docs, 3),
            (FileFilter::Media, 2),
            (FileFilter::Canvas, 2)
        ]
    );
    assert_eq!(
        root.files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        ["App.canvas", "app.canvas", "Release notes.md"]
    );
    let assets = folder_contents(&entries, "assets", FileFilter::All);
    assert_eq!(
        assets
            .folders
            .iter()
            .map(|f| f.entry.name())
            .collect::<Vec<_>>(),
        ["a", "B"]
    );
    assert_eq!(assets.folders[0].sample, ["nested.md"]);
    assert_eq!(
        assets.files.iter().map(|f| f.name()).collect::<Vec<_>>(),
        ["hero.png", "z.png"]
    );
}

#[test]
fn folder_counts_and_filtered_files_include_only_its_subtree() {
    let mut entries = sample();
    entries.extend([
        entry("reports/nested", FileKind::Folder),
        entry("reports/nested/A.md", FileKind::Doc),
        entry("reports/nested/b.song", FileKind::Song),
        entry("reports/unknown", FileKind::Other),
        entry("reports/nested/code.rs", FileKind::Code),
        entry("reports2/outside.md", FileKind::Doc),
    ]);
    let docs = folder_contents(&entries, "reports", FileFilter::Docs);
    assert!(docs.folders.is_empty());
    assert_eq!(
        docs.files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        ["reports/fix.md", "reports/nested/A.md"]
    );
    assert_eq!(
        docs.counts,
        [
            (FileFilter::All, 5),
            (FileFilter::Docs, 2),
            (FileFilter::Code, 1),
            (FileFilter::Songs, 1),
            (FileFilter::Other, 1)
        ]
    );
    for (filter, expected) in [
        (FileFilter::Code, "reports/nested/code.rs"),
        (FileFilter::Other, "reports/unknown"),
    ] {
        let filtered = folder_contents(&entries, "reports", filter);
        assert_eq!(
            filtered
                .files
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            [expected]
        );
        assert!(filtered.folders.is_empty());
    }
    assert_eq!(FileFilter::Docs.label(), "Documents");
    assert_eq!(FileFilter::Canvas.label(), "Canvases");
    let empty = folder_contents(&entries, "missing", FileFilter::All);
    assert!(empty.files.is_empty() && empty.folders.is_empty());
    assert_eq!(empty.counts, [(FileFilter::All, 0)]);
    assert_eq!(
        entry_detail(&TreeEntry {
            child_count: Some(1),
            ..entry("f", FileKind::Folder)
        }),
        "1 item"
    );
}

#[test]
fn paths_split_and_join() {
    assert_eq!(file_name("a/b/c.md"), "c.md");
    assert_eq!(parent_path("a/b/c.md"), "a/b");
    assert_eq!(parent_path("c.md"), "");
    assert_eq!(join_path("", "x"), "x");
    assert_eq!(join_path("a/", "x"), "a/x");
    assert!(valid_entry_name("designs"));
    assert!(!valid_entry_name("a/b"));
    assert!(!valid_entry_name(".."));
    assert!(!valid_entry_name("  "));
}

#[test]
fn says_how_long_ago() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(ago("2026-12-06T11:55:00Z", now), "5m");
    assert_eq!(ago("2026-12-06T10:00:00Z", now), "2h");
    assert_eq!(ago("2026-12-05T10:00:00Z", now), "yesterday");
    assert_eq!(ago("2026-12-01T10:00:00Z", now), "5d");
    assert_eq!(ago("nope", now), "");
    let e = TreeEntry {
        last_editor: Some("Dino".into()),
        modified_at: Some("2026-12-04T10:00:00Z".into()),
        ..entry("a", FileKind::Doc)
    };
    assert_eq!(entry_meta(&e, now), "Dino · 2d");
}

#[test]
fn space_file_links_round_trip_and_refuse_escapes() {
    let link = space_file_link("s1", "reports/onboarding review.md");
    assert_eq!(link, "rushdino://space/s1/reports%2Fonboarding%20review.md");
    assert_eq!(
        message_link(&link),
        MessageLink::SpaceFile {
            space_id: "s1".into(),
            path: "reports/onboarding review.md".into()
        }
    );
    assert_eq!(
        message_link("rushdino://space/s1/..%2Fsecret"),
        MessageLink::Ignored
    );
    // A bot's link can never name a path outside its Space.
    for escape in [
        "rushdino://space/s1/%2FApplications%2FCalculator.app",
        "rushdino://space/s1/%2Fetc%2Fpasswd",
        "rushdino://space/s1/C%3A%5CWindows%5Cnotepad.exe",
        "rushdino://space/s1/a%5C..%5C..%5Cx",
        "rushdino://space/s1/a%2F%2Fb",
        "rushdino://space/s1/.%2Fa",
        "rushdino://space/s1/a%00b",
    ] {
        assert_eq!(message_link(escape), MessageLink::Ignored, "{escape}");
    }
    assert_eq!(message_link("https://x.dev"), MessageLink::External);
    assert_eq!(message_link("file:///etc/passwd"), MessageLink::Ignored);
}

#[test]
fn server_answers_parse_as_the_server_sends_them() {
    // Presence: `botName` is null for a bot without a display name.
    let presence: Vec<SpacePresence> = serde_json::from_value(json!([
        { "botId": "designer", "botName": null, "path": "App.canvas", "conversationId": "c", "state": "running", "runId": "r" }
    ]))
    .unwrap();
    assert_eq!(presence[0].bot_name, "");
    assert_eq!(presence[0].path.as_deref(), Some("App.canvas"));
    // A file read: the version sits inside `file`.
    let read: FileContent = serde_json::from_value(json!({
        "kind": "doc",
        "file": { "path": "a.md", "size": 3, "binary": false, "truncated": false, "content": "hi\n", "modifiedAt": "2026-12-07T01:00:00.123Z" }
    }))
    .unwrap();
    assert_eq!(
        read.file.modified_at.as_deref(),
        Some("2026-12-07T01:00:00.123Z")
    );
}

#[test]
fn presence_says_where_a_bot_works() {
    let in_file = SpacePresence {
        bot_id: "designer".into(),
        path: Some("App.canvas".into()),
        ..Default::default()
    };
    assert_eq!(presence_line(&in_file), "in App.canvas");
    let in_chat = SpacePresence {
        bot_id: "main".into(),
        conversation_title: Some("Fix Safari login".into()),
        ..Default::default()
    };
    assert_eq!(presence_line(&in_chat), "in chat “Fix Safari login”");
}

#[test]
fn the_team_is_everyone_with_a_post_or_task() {
    let detail: FileDetail = serde_json::from_value(json!({
        "file": { "id": "f", "spaceId": "s", "path": "App.canvas", "kind": "canvas", "conversationId": "c" },
        "tasks": [ { "id": "t", "title": "Draw", "status": "todo", "assignedAgent": "qa" } ],
        // The server sends agent message store rows as they are: snake_case, every field.
        "teamMessages": [ {
            "id": "p", "from_agent": "main", "to_agent": "designer", "content": "go", "read": false,
            "created_at": "2026-12-07T01:00:00Z", "state": "processed", "reply_to_message_id": null,
            "failure_reason": null, "assignment_tier": null, "assignment_profile_id": null,
            "assignment_model": null, "mission_id": "m", "root_chat_conversation_id": "c",
            "root_run_id": null, "loop_id": null, "kind": "request", "expected_proof": null,
            "boundaries": null, "artifact_refs": [], "hop_count": 1, "channel_card": null
        } ],
        "activeRun": { "id": "r1", "state": "running" }
    }))
    .unwrap();
    assert_eq!(file_team(&detail), ["main", "designer", "qa"]);
    assert_eq!(detail.active_run.map(|r| r.id), Some("r1".to_owned()));
}

#[test]
fn recent_files_come_from_every_read_space_newest_first() {
    let mut data = SpacesData {
        list: vec![FolderSpace {
            id: "a".into(),
            name: "A".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let tree = SpaceTree {
        entries: vec![
            TreeEntry {
                modified_at: Some("2026-12-01T00:00:00Z".into()),
                ..entry("old.md", FileKind::Doc)
            },
            TreeEntry {
                modified_at: Some("2026-12-05T00:00:00Z".into()),
                ..entry("new.md", FileKind::Doc)
            },
        ],
        ..Default::default()
    };
    data.trees.insert("a".into(), Load::Ready(tree));
    let files = data.recent_files();
    assert_eq!(files[0].1.path, "new.md");
    assert!(data.selected_space().is_none());
    data.selected = Some("a".into());
    assert_eq!(data.selected_space().unwrap().id, "a");
    data.selected = Some("removed".into());
    assert!(data.selected_space().is_none());
}

#[test]
fn personal_files_never_target_a_same_named_or_missing_folder() {
    let mut data = SpacesData::default();
    data.list.push(FolderSpace {
        id: "existing".into(),
        name: "My Space".into(),
        managed: true,
        ..Default::default()
    });
    assert!(data.current_folder().is_none());
    data.list.push(FolderSpace {
        id: FolderSpace::PERSONAL_ID.into(),
        name: "Renamed".into(),
        managed: true,
        ..Default::default()
    });
    assert!(data.current_folder().unwrap().is_personal());
    data.selected = Some("existing".into());
    assert_eq!(data.current_folder().unwrap().id, "existing");
    data.selected = Some("removed".into());
    assert!(data.current_folder().is_none());
}

#[test]
fn overview_recent_files_span_available_folders_and_exclude_undated_entries() {
    let mut data = SpacesData::default();
    for id in ["a", "b", "missing"] {
        data.list.push(FolderSpace {
            id: id.into(),
            ..Default::default()
        });
    }
    for (id, date) in [("a", "2026-12-01"), ("b", "2026-12-02")] {
        let entries = vec![
            TreeEntry {
                modified_at: Some(format!("{date}T01:00:00Z")),
                ..entry("report.md", FileKind::Doc)
            },
            TreeEntry {
                modified_at: Some("2026-12-07T00:00:00Z".into()),
                ..entry("folder", FileKind::Folder)
            },
            entry("undated.txt", FileKind::Text),
        ];
        data.trees.insert(
            id.into(),
            Load::Ready(SpaceTree {
                entries,
                ..Default::default()
            }),
        );
    }
    data.trees
        .insert("missing".into(), Load::Failed(TreeError::FolderMissing));
    assert_eq!(data.latest_files(6).len(), 2);
    let latest = data.latest_files(1);
    assert_eq!(
        (latest[0].0.id.as_str(), latest[0].1.path.as_str()),
        ("b", "report.md")
    );
}

#[test]
fn search_ranks_filenames_and_matches_terms_across_cached_fields() {
    let mut data = SpacesData {
        loaded: true,
        list: vec![FolderSpace {
            id: "s".into(),
            name: "Project Alpha".into(),
            path: "/work/my project".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    data.trees.insert(
        "s".into(),
        Load::Ready(SpaceTree {
            entries: vec![
                TreeEntry {
                    modified_at: Some("2026-12-08".into()),
                    ..entry("report/other.md", FileKind::Doc)
                },
                entry("reporting.md", FileKind::Doc),
                entry("my-report.md", FileKind::Doc),
                entry("report", FileKind::Doc),
                TreeEntry {
                    last_editor: Some("Dino".into()),
                    ..entry("notes/Meeting Notes.md", FileKind::Doc)
                },
                entry("report-folder", FileKind::Folder),
            ],
            ..Default::default()
        }),
    );
    let found = data.search("REPORT", 3);
    assert_eq!(found.file_count, 4);
    assert_eq!(
        found
            .files
            .iter()
            .map(|(_, e)| e.path.as_str())
            .collect::<Vec<_>>(),
        ["report", "reporting.md", "my-report.md"]
    );
    assert!(!found.partial);
    assert_eq!(
        data.search("dino alpha meeting", 10).files[0].1.path,
        "notes/Meeting Notes.md"
    );
    assert_eq!(data.search("project alpha", 10).spaces.len(), 1);
    for path in [
        "notes/Meeting Notes.md",
        "/work/my project/notes/Meeting Notes.md",
        "/work/my project/no",
    ] {
        assert_eq!(
            data.search(path, 10).files[0].1.path,
            "notes/Meeting Notes.md"
        );
    }
    assert_eq!(data.search("report", 0).file_count, 4);
    assert!(data.search("report", 0).files.is_empty());
}

#[test]
fn search_reports_incomplete_caches_and_ignores_stale_trees() {
    let mut data = SpacesData {
        loaded: true,
        list: vec![FolderSpace {
            id: "a".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    data.trees.insert(
        "stale".into(),
        Load::Ready(SpaceTree {
            entries: vec![entry("match.md", FileKind::Doc)],
            ..Default::default()
        }),
    );
    assert!(data.search("match", 10).partial);
    assert!(data.search("match", 10).files.is_empty());
    for tree in [
        Load::Loading,
        Load::Failed(TreeError::FolderMissing),
        Load::Ready(SpaceTree {
            truncated: true,
            ..Default::default()
        }),
    ] {
        data.trees.insert("a".into(), tree);
        assert!(data.search("match", 10).partial);
    }
    data.trees
        .insert("a".into(), Load::Ready(SpaceTree::default()));
    assert!(!data.search("match", 10).partial);
    data.list_error = Some("unavailable".into());
    assert!(data.search("match", 10).partial);
    data.list_error = None;
    data.loaded = false;
    let blank = data.search("  ", 10);
    assert!(blank.partial);
    assert!(blank.spaces.is_empty() && blank.files.is_empty() && blank.file_count == 0);
}

#[test]
fn search_breaks_equal_rank_by_recency_then_space_and_path() {
    let mut data = SpacesData {
        loaded: true,
        ..Default::default()
    };
    for id in ["b", "a"] {
        data.list.push(FolderSpace {
            id: id.into(),
            ..Default::default()
        });
        data.trees.insert(
            id.into(),
            Load::Ready(SpaceTree {
                entries: vec![
                    entry("z-report.md", FileKind::Doc),
                    entry("a-report.md", FileKind::Doc),
                    TreeEntry {
                        modified_at: Some("2026-12-08".into()),
                        ..entry("new-report.md", FileKind::Doc)
                    },
                ],
                ..Default::default()
            }),
        );
    }
    let found = data.search("report", 4);
    assert_eq!(found.file_count, 6);
    assert_eq!(
        found
            .files
            .iter()
            .map(|(s, e)| (s.id.as_str(), e.path.as_str()))
            .collect::<Vec<_>>(),
        [
            ("a", "new-report.md"),
            ("b", "new-report.md"),
            ("a", "a-report.md"),
            ("a", "z-report.md")
        ]
    );
}

#[test]
fn a_new_file_takes_the_first_free_name() {
    let tree = [
        entry("notes/Untitled.md", FileKind::Doc),
        entry("notes/untitled 2.md", FileKind::Doc),
        entry("Untitled.song", FileKind::Song),
    ];
    assert_eq!(NewFileKind::Doc.free_name(&tree, "notes"), "Untitled 3.md");
    assert_eq!(NewFileKind::Doc.free_name(&tree, ""), "Untitled.md");
    assert_eq!(NewFileKind::Song.free_name(&tree, ""), "Untitled 2.song");
    assert_eq!(
        NewFileKind::Canvas.free_name(&tree, "notes"),
        "Untitled.canvas"
    );
}

#[test]
fn a_sent_tag_reads_as_its_label() {
    let link = space_file_link("s1", "art/Logo board.canvas");
    let sent = format!("look at [Logo board.canvas]({link}) and [x](https://e.com) [a");
    assert_eq!(
        tags_as_text(&sent),
        "look at @Logo board.canvas and [x](https://e.com) [a"
    );
    assert_eq!(tags_as_text("plain"), "plain");
}

#[test]
fn managed_spaces_and_create_requests_are_backward_compatible() {
    let legacy: FolderSpace =
        serde_json::from_value(serde_json::json!({"id":"old", "name":"Old", "path":"/work/old"}))
            .unwrap();
    assert!(!legacy.managed);
    let managed: FolderSpace = serde_json::from_value(
        serde_json::json!({"id":"new", "name":"New", "path":"/internal/new", "managed":true}),
    )
    .unwrap();
    assert!(managed.managed);
    let data = SpacesData {
        loaded: true,
        list: vec![managed],
        ..Default::default()
    };
    assert!(data.search("/internal/new", 10).spaces.is_empty());
    assert_eq!(
        serde_json::to_value(AddSpaceRequest {
            path: None,
            name: Some("New".into()),
            git_url: None,
        })
        .unwrap(),
        serde_json::json!({"name":"New"})
    );
    assert_eq!(
        serde_json::to_value(AddSpaceRequest {
            path: Some("/work/old".into()),
            name: None,
            git_url: None,
        })
        .unwrap(),
        serde_json::json!({"path":"/work/old"})
    );
    assert_eq!(
        serde_json::to_value(AddSpaceRequest {
            path: Some("/srv/code".into()),
            name: None,
            git_url: Some("git@github.com:acme/app.git".into()),
        })
        .unwrap(),
        serde_json::json!({"path":"/srv/code", "gitUrl":"git@github.com:acme/app.git"})
    );
    assert_eq!(
        serde_json::to_value(NewFileRequest {
            parent_path: "nested".into(),
            name: "notes.xyz".into(),
            kind: NewFileKind::File
        })
        .unwrap(),
        serde_json::json!({"parentPath":"nested", "name":"notes.xyz", "kind":"file"})
    );
}

fn knowledge_page(space: &str, path: &str, revision: &str) -> KnowledgePage {
    serde_json::from_value(json!({
        "spaceId": space, "path": path, "title": path, "revision": revision
    }))
    .unwrap()
}

#[test]
fn a_page_knows_whether_the_team_catalogue_holds_it() {
    let shared = vec![
        knowledge_page("s1", "deploy.md", "r2"),
        knowledge_page("s1", "style.md", "r1"),
    ];
    let state =
        |space, path, revision| share_state(&shared, &knowledge_page(space, path, revision));
    assert_eq!(state("s1", "deploy.md", "r2"), ShareState::Shared);
    assert_eq!(state("s1", "style.md", "r3"), ShareState::SharedEarlier);
    assert_eq!(state("s1", "notes.md", "r1"), ShareState::NotShared);
    // The same path in another Space is a different page.
    assert_eq!(state("s2", "deploy.md", "r2"), ShareState::NotShared);
    assert_eq!(ShareState::NotShared.label(), None);
    assert_eq!(
        ShareState::SharedEarlier.label(),
        Some("Shared (earlier version)")
    );
}

#[test]
fn a_space_lists_its_pending_proposals_and_finds_the_applied_one_behind_a_page() {
    let items: Vec<KnowledgePromotion> = serde_json::from_value(json!([
        { "id": "a", "spaceId": "s1", "text": "Cite sources", "status": "pending" },
        { "id": "b", "spaceId": "s1", "text": "Use UTC", "status": "applied",
          "pageId": "knowledge-promotion-b.md" },
        { "id": "c", "spaceId": "s1", "text": "Old", "status": "rejected", "reason": "Wrong" },
        { "id": "d", "spaceId": "s1", "text": "Undone", "status": "undone",
          "pageId": "knowledge-promotion-d.md" },
        { "id": "e", "spaceId": "s2", "text": "Other Space", "status": "pending" }
    ]))
    .unwrap();
    let pending: Vec<_> = pending_promotions(&items, "s1")
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(pending, ["a"]);
    assert!(pending_promotions(&items, "s3").is_empty());
    let applied = |path| applied_promotion(&items, "s1", path).map(|p| p.id.as_str());
    assert_eq!(applied("knowledge-promotion-b.md"), Some("b"));
    // An undone proposal's page is gone, and another Space's page is not this one.
    assert_eq!(applied("knowledge-promotion-d.md"), None);
    assert_eq!(
        applied_promotion(&items, "s2", "knowledge-promotion-b.md").map(|p| p.id.as_str()),
        None
    );
    assert_eq!(evidence_source("user"), "You said");
    assert_eq!(evidence_source("whatever"), "System");
}

#[test]
fn only_markdown_changes_touch_the_knowledge_signature() {
    let tree = |entries: serde_json::Value| -> SpaceTree {
        serde_json::from_value(json!({ "entries": entries })).unwrap()
    };
    let before = tree(json!([
        { "path": "a.md", "kind": "doc", "size": 10, "modifiedAt": "t1" },
        { "path": "logo.png", "kind": "image", "size": 5, "modifiedAt": "t1" }
    ]));
    let image_changed = tree(json!([
        { "path": "a.md", "kind": "doc", "size": 10, "modifiedAt": "t1" },
        { "path": "logo.png", "kind": "image", "size": 6, "modifiedAt": "t2" }
    ]));
    let page_changed = tree(json!([
        { "path": "a.md", "kind": "doc", "size": 12, "modifiedAt": "t2" },
        { "path": "logo.png", "kind": "image", "size": 5, "modifiedAt": "t1" }
    ]));
    assert_eq!(
        markdown_signature(&before),
        markdown_signature(&image_changed)
    );
    assert_ne!(
        markdown_signature(&before),
        markdown_signature(&page_changed)
    );
}

#[test]
fn a_new_knowledge_page_is_named_after_its_title() {
    assert_eq!(
        knowledge_page_path("", "Deploy checklist"),
        (
            "Deploy checklist".to_owned(),
            "Deploy checklist.md".to_owned()
        )
    );
    assert_eq!(
        knowledge_page_path("knowledge", " Style.md "),
        ("Style".to_owned(), "knowledge/Style.md".to_owned())
    );
    // A slash in the title never makes a folder.
    assert_eq!(
        knowledge_page_path("", "CI/CD"),
        ("CI/CD".to_owned(), "CI-CD.md".to_owned())
    );
}
