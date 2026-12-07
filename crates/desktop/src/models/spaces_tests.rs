use std::collections::HashSet;

use serde_json::json;

use super::*;

fn entry(path: &str, kind: FileKind) -> TreeEntry {
    TreeEntry { path: path.into(), kind, ..Default::default() }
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
    assert_eq!(entry_detail(&tree.entries[0]), "4 files");
    assert_eq!(entry_detail(&tree.entries[1]), "Song · 2 KB");
    assert_eq!(tree.entries[2].kind, FileKind::Other);
}

#[test]
fn folders_come_first_and_children_show_only_when_open() {
    let entries = sample();
    let closed = visible_rows(&entries, &HashSet::new(), FileFilter::All);
    assert_eq!(
        closed.iter().map(|r| r.entry.path.as_str()).collect::<Vec<_>>(),
        ["assets", "reports", "App.canvas", "Release notes.md"]
    );
    let open = visible_rows(&entries, &HashSet::from(["assets".to_owned()]), FileFilter::All);
    assert_eq!(open[1].entry.path, "assets/hero.png");
    assert_eq!(open[1].depth, 1);
    assert!(open[0].expanded);
}

#[test]
fn a_filter_lists_matching_files_flat() {
    let entries = sample();
    let docs = visible_rows(&entries, &HashSet::new(), FileFilter::Docs);
    assert_eq!(docs.iter().map(|r| r.entry.path.as_str()).collect::<Vec<_>>(), ["Release notes.md", "reports/fix.md"]);
    assert_eq!(filter_count(&entries, FileFilter::All), 4);
    assert_eq!(filter_count(&entries, FileFilter::Canvas), 1);
    assert_eq!(filter_count(&entries, FileFilter::Media), 1);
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
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
    assert_eq!(ago("2026-12-06T11:55:00Z", now), "5m");
    assert_eq!(ago("2026-12-06T10:00:00Z", now), "2h");
    assert_eq!(ago("2026-12-05T10:00:00Z", now), "yesterday");
    assert_eq!(ago("2026-12-01T10:00:00Z", now), "5d");
    assert_eq!(ago("nope", now), "");
    let e = TreeEntry { last_editor: Some("Dino".into()), modified_at: Some("2026-12-04T10:00:00Z".into()), ..entry("a", FileKind::Doc) };
    assert_eq!(entry_meta(&e, now), "Dino · 2d");
}

#[test]
fn space_file_links_round_trip_and_refuse_escapes() {
    let link = space_file_link("s1", "reports/onboarding review.md");
    assert_eq!(link, "rushdino://space/s1/reports%2Fonboarding%20review.md");
    assert_eq!(message_link(&link), MessageLink::SpaceFile { space_id: "s1".into(), path: "reports/onboarding review.md".into() });
    assert_eq!(message_link("rushdino://space/s1/..%2Fsecret"), MessageLink::Ignored);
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
    assert_eq!(read.file.modified_at.as_deref(), Some("2026-12-07T01:00:00.123Z"));
}

#[test]
fn presence_says_where_a_bot_works() {
    let in_file = SpacePresence { bot_id: "designer".into(), path: Some("App.canvas".into()), ..Default::default() };
    assert_eq!(presence_line(&in_file), "in App.canvas");
    let in_chat = SpacePresence { bot_id: "main".into(), conversation_title: Some("Fix Safari login".into()), ..Default::default() };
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
        list: vec![FolderSpace { id: "a".into(), name: "A".into(), ..Default::default() }],
        ..Default::default()
    };
    let tree = SpaceTree {
        entries: vec![
            TreeEntry { modified_at: Some("2026-12-01T00:00:00Z".into()), ..entry("old.md", FileKind::Doc) },
            TreeEntry { modified_at: Some("2026-12-05T00:00:00Z".into()), ..entry("new.md", FileKind::Doc) },
        ],
        ..Default::default()
    };
    data.trees.insert("a".into(), Load::Ready(tree));
    let files = data.recent_files();
    assert_eq!(files[0].1.path, "new.md");
    assert_eq!(data.selected_space().map(|s| s.id.as_str()), Some("a"));
}

#[test]
fn a_new_file_takes_the_first_free_name() {
    let tree = [entry("notes/Untitled.md", FileKind::Doc), entry("notes/untitled 2.md", FileKind::Doc), entry("Untitled.song", FileKind::Song)];
    assert_eq!(NewFileKind::Doc.free_name(&tree, "notes"), "Untitled 3.md");
    assert_eq!(NewFileKind::Doc.free_name(&tree, ""), "Untitled.md");
    assert_eq!(NewFileKind::Song.free_name(&tree, ""), "Untitled 2.song");
    assert_eq!(NewFileKind::Canvas.free_name(&tree, "notes"), "Untitled.canvas");
}

#[test]
fn a_sent_tag_reads_as_its_label() {
    let link = space_file_link("s1", "art/Logo board.canvas");
    let sent = format!("look at [Logo board.canvas]({link}) and [x](https://e.com) [a");
    assert_eq!(tags_as_text(&sent), "look at @Logo board.canvas and [x](https://e.com) [a");
    assert_eq!(tags_as_text("plain"), "plain");
}
