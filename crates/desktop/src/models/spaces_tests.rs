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
        entry("reports/nested/page.html", FileKind::from_name("page.html")),
        entry("reports2/outside.md", FileKind::Doc),
    ]);
    let docs = folder_contents(&entries, "reports", FileFilter::Docs);
    assert!(docs.folders.is_empty());
    assert_eq!(
        docs.files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        [
            "reports/fix.md",
            "reports/nested/A.md",
            "reports/nested/page.html"
        ]
    );
    assert_eq!(
        docs.counts,
        [
            (FileFilter::All, 5),
            (FileFilter::Docs, 3),
            (FileFilter::Songs, 1),
            (FileFilter::Other, 1)
        ]
    );
    for (filter, expected) in [
        (FileFilter::Songs, "reports/nested/b.song"),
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
fn paths_split_join_validate_and_pick_free_names() {
    assert_eq!(file_name("a/b/c.md"), "c.md");
    assert_eq!(parent_path("a/b/c.md"), "a/b");
    assert_eq!(parent_path("c.md"), "");
    assert_eq!(join_path("", "x"), "x");
    assert_eq!(join_path("a/", "x"), "a/x");
    assert!(valid_entry_name("designs"));
    for invalid in ["a/b", "..", "  "] {
        assert!(!valid_entry_name(invalid), "{invalid}");
    }

    let tree = [
        entry("notes/Untitled.md", FileKind::Doc),
        entry("notes/untitled 2.md", FileKind::Doc),
        entry("Untitled.song", FileKind::Song),
    ];
    for (kind, folder, expected) in [
        (NewFileKind::Doc, "notes", "Untitled 3.md"),
        (NewFileKind::Doc, "", "Untitled.md"),
        (NewFileKind::Song, "", "Untitled 2.song"),
        (NewFileKind::Canvas, "notes", "Untitled.canvas"),
    ] {
        assert_eq!(kind.free_name(&tree, folder), expected);
    }
}

#[test]
fn space_file_links_round_trip_refuse_escapes_and_format_tags() {
    let link = space_file_link("s1", "reports/onboarding review.md");
    assert_eq!(link, "rushdino://space/s1/reports%2Fonboarding%20review.md");
    assert_eq!(
        message_link(&link),
        MessageLink::SpaceFile {
            space_id: "s1".into(),
            path: "reports/onboarding review.md".into()
        }
    );
    // A bot's link can never name a path outside its Space.
    for escape in [
        "rushdino://space/s1/..%2Fsecret",
        "rushdino://space/s1/%2FApplications%2FCalculator.app",
        "rushdino://space/s1/%2Fetc%2Fpasswd",
        "rushdino://space/s1/C%3A%5CWindows%5Cnotepad.exe",
        "rushdino://space/s1/a%5C..%5C..%5Cx",
        "rushdino://space/s1/a%2F%2Fb",
        "rushdino://space/s1/.%2Fa",
        "rushdino://space/s1/a%00b",
        "file:///etc/passwd",
    ] {
        assert_eq!(message_link(escape), MessageLink::Ignored, "{escape}");
    }
    assert_eq!(message_link("https://x.dev"), MessageLink::External);
    #[cfg(unix)]
    {
        for (url, expected) in [
            (
                "file:///Users/alice/Video/4858/IMG_4858-Shorts-Linh.mp4",
                "/Users/alice/Video/4858/IMG_4858-Shorts-Linh.mp4",
            ),
            (
                "file:///Users/alice/My%20Video.mp4",
                "/Users/alice/My Video.mp4",
            ),
            ("file://localhost/tmp/clip.mp4", "/tmp/clip.mp4"),
        ] {
            assert_eq!(
                message_link(url),
                MessageLink::LocalFile(std::path::PathBuf::from(expected)),
                "{url}"
            );
        }
        for blocked in [
            "file:///Users/alice/../etc/passwd",
            "file:///System/Library/foo",
            "file://evil.example/share/a.mp4",
            "file:///Users/alice/a%00b",
            "file:///",
        ] {
            assert_eq!(message_link(blocked), MessageLink::Ignored, "{blocked}");
        }
    }
    for safe in ["/tmp/clip.mp4", "/tmp/notes.MD"] {
        assert!(is_safe_openable_local_file(std::path::Path::new(safe)));
    }
    for unsafe_path in [
        "/tmp/App.app",
        "/tmp/run.sh",
        "/tmp/script.command",
        "/tmp/installer.dmg",
        "/tmp/setup.pkg",
        "/tmp/page.html",
        "/tmp/noext",
    ] {
        assert!(
            !is_safe_openable_local_file(std::path::Path::new(unsafe_path)),
            "{unsafe_path}"
        );
    }

    let canvas_link = space_file_link("s1", "art/Logo board.canvas");
    let sent = format!("look at [Logo board.canvas]({canvas_link}) and [x](https://e.com) [a");
    assert_eq!(
        tags_as_text(&sent),
        "look at @Logo board.canvas and [x](https://e.com) [a"
    );
    assert_eq!(tags_as_text("plain"), "plain");
}

#[test]
fn personal_space_maps_aliases_and_ignores_same_named_folders() {
    let personal = FolderSpace::PERSONAL_ID;
    for alias in [
        personal, "personal", "space", "my-space", "my_space", "default", "PERSONAL",
    ] {
        assert_eq!(canonical_space_id(alias), personal, "alias={alias}");
    }
    assert_eq!(canonical_space_id("s1"), "s1");

    let mut data = SpacesData::default();
    data.list.push(FolderSpace {
        id: "existing".into(),
        name: "Space".into(),
        ..Default::default()
    });
    assert!(data.current_folder().is_none());
    data.list.push(FolderSpace {
        id: personal.into(),
        name: "Renamed".into(),
        ..Default::default()
    });
    assert!(data.current_folder().unwrap().is_personal());
    data.list.pop();
    assert!(data.current_folder().is_none());
}

#[test]
fn search_hides_personal_root_storage_path() {
    let mut data = SpacesData::default();
    data.list.push(FolderSpace {
        id: FolderSpace::PERSONAL_ID.into(),
        name: "Space".into(),
        path: "/internal/space".into(),
        ..Default::default()
    });
    data.trees.insert(
        FolderSpace::PERSONAL_ID.into(),
        Load::Ready(SpaceTree {
            entries: vec![
                entry("", FileKind::Folder),
                entry("Photos", FileKind::Folder),
                entry("Photos/print.png", FileKind::Image),
            ],
            ..Default::default()
        }),
    );
    let results = data.search("photos", 10);
    assert_eq!(results.file_count, 2);
    assert_eq!(results.files[0].1.path, "Photos");
    assert!(
        data.search("", 10)
            .files
            .iter()
            .all(|(_, e)| !e.path.is_empty())
    );
    assert!(data.search("/internal/space", 10).spaces.is_empty());
}

#[test]
fn search_ranks_filenames_matches_cached_fields_and_breaks_ties() {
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
                entry("notes/Meeting Notes.md", FileKind::Doc),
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
        data.search("alpha meeting", 10).files[0].1.path,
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

    let mut ties = SpacesData {
        loaded: true,
        ..Default::default()
    };
    for id in ["b", "a"] {
        ties.list.push(FolderSpace {
            id: id.into(),
            ..Default::default()
        });
        ties.trees.insert(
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
    let ranked = ties.search("report", 4);
    assert_eq!(ranked.file_count, 6);
    assert_eq!(
        ranked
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

// Failure cases: the server refuses a kind it has no name for, or a table comes back from it as a
// plain text.
#[test]
fn file_kinds_map_tables_source_files_office_and_media_for_server_and_ui() {
    assert_eq!(FileKind::from_name("Sales.CSV"), FileKind::Table);
    assert_eq!(serde_json::to_value(FileKind::Table).unwrap(), "text");
    let back: FileKind = serde_json::from_value("text".into()).unwrap();
    assert_eq!(back.of("reports/sales.tsv"), FileKind::Table);
    assert_eq!(back.of("reports/notes.txt"), FileKind::Text);
    assert_eq!(NewFileKind::Table.free_name(&[], ""), "Untitled.csv");
    assert!(has_versions("reports/sales.csv") && !has_versions("reports/notes.txt"));

    let previous: FileKind = serde_json::from_value(json!("code")).unwrap();
    for kind in [
        previous,
        FileKind::from_name("example.rs"),
        FileKind::from_name("page.HTML"),
        FileKind::from_name("Dockerfile"),
        FileKind::from_name("Makefile"),
        FileKind::from_name("Justfile"),
        FileKind::from_name("script.mjs"),
        FileKind::from_name("app.svelte"),
        FileKind::from_name("notes.rst"),
    ] {
        assert_eq!(kind, FileKind::Text);
        assert!(kind.opens_as_page());
        assert_eq!(json!(kind), "text");
    }
    // A server knows no such kind, and one that is told of it refuses the whole list.
    for name in ["Plan.PPTX", "letter.docx", "costs.xlsx", "old.doc"] {
        let kind = FileKind::from_name(name);
        assert_eq!(kind, FileKind::Office);
        assert_eq!(kind.opens_as_page(), cfg!(target_os = "macos"));
        assert_eq!(json!(kind), "other");
    }
    assert_eq!(FileKind::from_name("photo.heic"), FileKind::Image);
    assert_eq!(FileKind::from_name("track.ogg"), FileKind::Audio);
    assert_eq!(FileKind::from_name("song.midi"), FileKind::Audio);
}
