use std::collections::{HashMap, HashSet};

use serde_json::json;

use super::*;
use crate::models::space_pages::{SpaceGate, space_gate};
use crate::models::ConversationUpdates;

fn repo(id: &str, name: &str, updated: &str) -> BuildRepo {
    BuildRepo {
        id: id.into(),
        name: name.into(),
        path: format!("/code/{name}"),
        updated_at: updated.into(),
        ..Default::default()
    }
}

fn session(id: &str, repo: Option<&str>, status: &str, updated: &str) -> BuildSession {
    BuildSession {
        id: id.into(),
        title: format!("Session {id}"),
        repo_id: repo.map(Into::into),
        status: status.into(),
        updated_at: updated.into(),
        ..Default::default()
    }
}

fn chat(id: &str, role: &str, content: &str, at: &str) -> ChatMessage {
    serde_json::from_value(json!({ "id": id, "role": role, "content": content, "created_at": at }))
        .unwrap()
}

fn post(id: &str, at: &str) -> BuildAgentMessage {
    BuildAgentMessage {
        id: id.into(),
        from_agent: "build-lead".into(),
        to_agent: "build-engineer".into(),
        content: "Fix it".into(),
        created_at: at.into(),
        kind: "request".into(),
        ..Default::default()
    }
}

#[test]
fn counts_need_you_and_running() {
    let sessions = [
        session("a", None, "waiting_user", "1"),
        session("b", None, "building", "1"),
        session("c", None, "reviewing", "1"),
        session("d", None, "done", "1"),
        session("e", None, "intake", "1"),
    ];
    assert_eq!(sidebar_counts(&sessions), (1, 2));
    assert_eq!(status_tone("intake"), StatusTone::Idle);
    assert_eq!(status_tone("blocked"), StatusTone::Failed);
    assert_eq!(status_label("waiting_user"), "Waiting on you");
}

#[test]
fn titles_a_session_from_its_first_line() {
    assert_eq!(session_title_from_prompt("\n  Fix the IME  \nmore"), "Fix the IME");
    assert_eq!(session_title_from_prompt("   "), "New build session");
    let long = "x".repeat(70);
    let title = session_title_from_prompt(&long);
    assert_eq!(title.chars().count(), 64);
    assert!(title.ends_with("..."));
}

#[test]
fn recent_projects_are_newest_first_and_at_most_eight() {
    let repos: Vec<_> = (0..10).map(|i| repo(&format!("r{i}"), "p", &format!("2026-01-0{i}"))).collect();
    let recent = recent_projects(&repos);
    assert_eq!(recent.len(), 8);
    assert_eq!(recent[0].id, "r9");
}

#[test]
fn pinned_lists_oldest_pin_first_across_kinds() {
    let mut r = repo("r1", "alpha", "1");
    r.pinned_at = Some("2026-01-02".into());
    let mut s = session("s1", Some("r1"), "done", "1");
    s.pinned_at = Some("2026-01-01".into());
    let items = pinned_items(&[r, repo("r2", "beta", "1")], &[s, session("s2", None, "done", "1")]);
    assert_eq!(items.len(), 2);
    assert!(matches!(&items[0], PinnedItem::Session(s) if s.id == "s1"));
    assert!(matches!(&items[1], PinnedItem::Project(r) if r.id == "r1"));
}

#[test]
fn tree_groups_sessions_by_project_with_no_project_last() {
    let repos = [repo("r1", "alpha", "1"), repo("r2", "beta", "1")];
    let sessions = [
        session("old", Some("r1"), "done", "2026-01-01"),
        session("new", Some("r1"), "done", "2026-01-03"),
        session("gone", Some("deleted"), "done", "2026-01-02"),
        session("none", None, "done", "2026-01-04"),
    ];
    let tree = project_tree(&repos, &sessions);
    assert_eq!(tree.len(), 3);
    assert_eq!(tree[0].sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["new", "old"]);
    assert!(tree[1].sessions.is_empty());
    assert!(tree[2].repo.is_none());
    assert_eq!(tree[2].sessions.len(), 2);
}

#[test]
fn search_keeps_matching_projects_whole_and_matching_sessions() {
    let repos = [repo("r1", "alpha", "1"), repo("r2", "beta", "1")];
    let mut s1 = session("s1", Some("r2"), "done", "1");
    s1.title = "Fix upload".into();
    let tree = project_tree(&repos, &[s1, session("s2", Some("r1"), "done", "1")]);
    let hits = filter_tree(tree.clone(), "ALPHA");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].sessions.len(), 1);
    let hits = filter_tree(tree.clone(), "upload");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].repo.as_ref().unwrap().id, "r2");
    assert_eq!(filter_tree(tree, "  ").len(), 2);
}

#[test]
fn strips_the_build_session_header_only() {
    assert_eq!(operator_text("[Build Session: Fix · repo]\n\nPlease fix"), "Please fix");
    assert_eq!(operator_text("[Build Session: a\nb]\n\nx"), "[Build Session: a\nb]\n\nx");
    assert_eq!(operator_text("plain"), "plain");
}

#[test]
fn numbers_posts_and_finds_the_result() {
    let user = chat("u", "user", "Do it", "2026-01-01T10:00:00Z");
    let dino = chat("d", "assistant", "Done, PR open", "2026-01-01T10:09:00Z");
    let entries = timeline(&[&user, &dino], &[post("p2", "2026-01-01T10:05:00Z"), post("p1", "2026-01-01T10:01:00Z")]);
    assert!(matches!(&entries[1], TimelineEntry::Post(p, 1) if p.id == "p1"));
    assert!(matches!(&entries[2], TimelineEntry::Post(p, 2) if p.id == "p2"));
    assert_eq!(result_index(&entries, false), Some(3));
    assert_eq!(result_index(&entries, true), None);
    // Without a team post, Dino's reply is a plain reply.
    assert_eq!(result_index(&timeline(&[&user, &dino], &[]), false), None);
}

#[test]
fn thread_applies_snapshot_then_delta() {
    let mut thread = ThreadMessages::new("c1");
    let snap: ConversationUpdates = serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "1",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "hi" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "tool", "content": "ran" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ]
    })).unwrap();
    thread.apply(snap);
    assert_eq!(thread.chat().len(), 1);
    let delta: ConversationUpdates = serde_json::from_value(json!({
        "kind": "delta", "cursor": "2",
        "upserts": [ { "message": { "id": "m3", "role": "assistant", "content": "ok" }, "order": { "createdAtText": "", "stream": 0, "position": "3" } } ],
        "removedMessageIds": ["m1"]
    })).unwrap();
    thread.apply(delta);
    assert_eq!(thread.cursor.as_deref(), Some("2"));
    assert_eq!(thread.chat().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m3"]);
}

#[test]
fn steering_always_carries_a_request_id() {
    // Regression: the server's SteeringInput requires `requestId`; without it the steer is a 422.
    let body = steering_body("faster", Some("run-1"));
    assert_eq!(body["steering"]["runId"], "run-1");
    assert!(body["steering"]["requestId"].as_str().is_some_and(|s| !s.is_empty()));
    assert_ne!(body["steering"]["requestId"], steering_body("faster", Some("run-1"))["steering"]["requestId"]);
    assert!(steering_body("hi", None).get("steering").is_none());
}

#[test]
fn summarises_pull_request_proof() {
    let pr: BuildPullRequest = serde_json::from_value(json!({
        "number": 491, "title": "t", "state": "open", "headBranch": "fix/x", "baseBranch": "dev",
        "checks": [ { "name": "a", "result": "passed" }, { "name": "b", "result": "failed" } ],
        "reviews": [ { "author": "r", "state": "approved" } ]
    })).unwrap();
    let facts = pull_request_facts(&pr);
    assert_eq!(facts[0].0, "PR #491 · fix/x → dev");
    assert_eq!(facts[1], ("1 check failed".to_owned(), StatusTone::Failed));
    assert_eq!(facts[2], ("Approved".to_owned(), StatusTone::Done));
}

#[test]
fn reads_git_status_variants() {
    let status: BuildGitStatus = serde_json::from_value(json!({
        "changes": { "state": "ready", "files": [ { "path": "a.rs", "added": 3, "deleted": null } ], "totalFiles": 1 },
        "pullRequest": { "state": "unavailable", "reason": "gh_missing" }
    })).unwrap();
    assert!(matches!(status.changes, BuildChangesStatus::Ready { total_files: 1, .. }));
    assert!(matches!(status.pull_request, BuildPullRequestStatus::Unavailable { ref reason } if reason == "gh_missing"));
    let none: BuildPullRequestStatus = serde_json::from_value(json!({ "state": "none" })).unwrap();
    assert_eq!(none, BuildPullRequestStatus::None);
}

#[test]
fn panel_shortcuts_and_tab_steps() {
    assert_eq!(panel_shortcut("2"), Some(PanelShortcut::TabIndex(1)));
    assert_eq!(panel_shortcut("@"), Some(PanelShortcut::TabIndex(1)));
    assert_eq!(panel_shortcut("9"), Some(PanelShortcut::TabIndex(8)));
    assert_eq!(panel_shortcut("("), Some(PanelShortcut::TabIndex(8)));
    assert_eq!(panel_shortcut("."), Some(PanelShortcut::TogglePanel));
    assert_eq!(panel_shortcut("w"), Some(PanelShortcut::CloseTab));
    assert_eq!(panel_shortcut("W"), Some(PanelShortcut::CloseTab));
    assert_eq!(PanelTab::Overview.step(false), PanelTab::Processes);
    assert_eq!(PanelTab::Processes.step(true), PanelTab::Overview);

    let office = vec![
        OpenOfficeTab { page_id: "p1".into(), title: "Spec".into() },
        OpenOfficeTab { page_id: "p2".into(), title: "Notes".into() },
    ];
    assert_eq!(panel_tab_at(0, &office), Some(ActivePanelTab::Fixed(PanelTab::Overview)));
    assert_eq!(panel_tab_at(4, &office), Some(ActivePanelTab::OfficePage("p1".into())));
    assert_eq!(panel_tab_at(5, &office), Some(ActivePanelTab::OfficePage("p2".into())));
    assert_eq!(panel_tab_at(6, &office), None);
    assert_eq!(
        step_panel_tab(&ActivePanelTab::Fixed(PanelTab::Processes), true, &office),
        ActivePanelTab::OfficePage("p1".into())
    );
    assert_eq!(
        step_panel_tab(&ActivePanelTab::OfficePage("p2".into()), true, &office),
        ActivePanelTab::Fixed(PanelTab::Overview)
    );
    assert_eq!(
        step_panel_tab(&ActivePanelTab::Fixed(PanelTab::Overview), false, &office),
        ActivePanelTab::OfficePage("p2".into())
    );
}

#[test]
fn tree_rows_put_folders_first_and_hide_closed_ones() {
    let files = vec!["src/main.rs".to_owned(), "README.md".to_owned(), "src/lib/mod.rs".to_owned(), "a.txt".to_owned()];
    let rows = tree_rows(&files, &HashSet::new());
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["src", "README.md", "a.txt"]);
    let open: HashSet<String> = ["src".to_owned()].into();
    let rows = tree_rows(&files, &open);
    assert_eq!(rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), ["src", "src/lib", "src/main.rs", "README.md", "a.txt"]);
    assert_eq!(rows[1].depth, 1);
    assert!(rows[1].folder);
}

#[test]
fn docs_rank_readme_then_top_level_then_docs() {
    let files: Vec<String> = ["z/notes.md", "docs/b.md", "AGENTS.md", "README.md", "src/x.rs"].map(String::from).into();
    assert_eq!(doc_files(&files), ["README.md", "AGENTS.md", "docs/b.md", "z/notes.md"]);
}

#[test]
fn classifies_files_and_languages() {
    assert_eq!(file_kind("a/b.PNG"), FileKind::Image);
    assert_eq!(file_kind("logo.svg"), FileKind::Source);
    assert_eq!(file_kind("README.md"), FileKind::Markdown);
    for (path, expected) in [
        ("src/app.ts", Some("typescript")),
        ("src/app.tsx", Some("tsx")),
        ("src/app.js", Some("javascript")),
        ("src/app.jsx", Some("javascript")),
        ("src/main.rs", Some("rust")),
        ("script.py", Some("python")),
        ("cmd/main.go", Some("go")),
        ("App.swift", Some("swift")),
        ("Main.kt", Some("kotlin")),
        ("Main.java", Some("java")),
        ("lib.c", Some("c")),
        ("lib.cpp", Some("cpp")),
        ("app.rb", Some("ruby")),
        ("schema.sql", Some("sql")),
        ("styles.css", Some("css")),
        ("styles.scss", Some("scss")),
        ("index.html", Some("html")),
        ("data.xml", Some("html")),
        ("icon.svg", Some("html")),
        ("config.json", Some("json")),
        ("config.yaml", Some("yaml")),
        ("Cargo.toml", Some("toml")),
        ("setup.ini", Some("toml")),
        ("run.sh", Some("bash")),
        ("Dockerfile", Some("dockerfile")),
        ("fix.diff", Some("diff")),
        ("README.md", Some("markdown")),
        ("notes.markdown", Some("markdown")),
        ("LICENSE", None),
    ] {
        assert_eq!(language_for(path), expected, "{path}");
    }
}

#[test]
fn parses_a_patch_with_numbers() {
    let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,2 +3,3 @@ fn\n ctx\n-old\n+new\n+more\n\\ No newline";
    let lines = parse_patch(patch);
    assert_eq!(lines[0].kind, DiffLineKind::Hunk);
    assert_eq!(lines[1], DiffLine { kind: DiffLineKind::Context, text: "ctx".into(), old_line: Some(3), new_line: Some(3) });
    assert_eq!(lines[2].old_line, Some(4));
    assert_eq!(lines[3].new_line, Some(4));
    assert_eq!(lines[4].new_line, Some(5));
    assert_eq!(lines.len(), 5);
}

#[test]
fn ansi_keeps_sgr_and_drops_other_escapes() {
    let segs = parse_ansi("\u{1b}[1;31mFAIL\u{1b}[0m ok\u{1b}[2K\u{1b}]0;title\u{7}!");
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0].text, "FAIL");
    assert!(segs[0].bold);
    assert_eq!(segs[0].fg, Some(AnsiColor::Basic(1)));
    assert_eq!(segs[1].text, " ok!");
    assert_eq!(segs[1].fg, None);
    let rgb = parse_ansi("\u{1b}[38;2;1;2;3mx\u{1b}[38;5;196my\u{1b}[92mz");
    assert_eq!(rgb[0].fg, Some(AnsiColor::Rgb(1, 2, 3)));
    assert_eq!(rgb[1].fg, Some(AnsiColor::Rgb(255, 0, 0)));
    assert_eq!(rgb[2].fg, Some(AnsiColor::Basic(2)));
}

#[test]
fn sizes_and_refusals() {
    assert_eq!(disk_size(512), "512 B");
    assert_eq!(disk_size(3_565_158), "3.4 MB");
    assert_eq!(size_text(2048), "2 KB");
    assert!(needs_review(Some("project_needs_review")));
    assert!(needs_force_delete(Some(409), Some("worktree_has_changes")));
    assert!(!needs_force_delete(Some(500), Some("worktree_has_changes")));
    assert!(is_github_url(" https://github.com/a/b "));
    assert!(!is_github_url("/Users/me/code"));
}

#[test]
fn names_bots_and_counts_them() {
    let names: HashMap<String, String> = [("build-lead".to_owned(), "Build Lead".to_owned())].into();
    assert_eq!(bot_name("main", &names), "Dino");
    assert_eq!(bot_name("build-lead", &names), "Build Lead");
    assert_eq!(bot_name("x", &names), "x");
    assert_eq!(session_bot_count(&[], &[post("p", "1")]), 2);
}

#[test]
fn answers_open_questions_by_shape() {
    let choice: crate::models::InputRequest = serde_json::from_value(json!({
        "requestId": "q1",
        "payload": { "spec": { "kind": "question", "title": "Which?", "fields": [
            { "name": "pick", "label": "Pick", "type": "multiselect", "options": [ { "label": "A", "value": "a" } ] }
        ] } }
    })).unwrap();
    assert!(matches!(question_shape(&choice), QuestionShape::Choice { multi: true, .. }));
    assert_eq!(question_values(&choice, "a"), json!({ "pick": ["a"] }));
    let text: crate::models::InputRequest = serde_json::from_value(json!({
        "requestId": "q2",
        "payload": { "spec": { "title": "Name?", "fields": [ { "name": "n", "label": "Name", "type": "text" } ] } }
    })).unwrap();
    assert_eq!(question_values(&text, "Rex"), json!({ "n": "Rex" }));
}

fn space(installed: bool, enabled: bool) -> crate::models::spaces::SpaceView {
    serde_json::from_value(json!({
        "id": "build", "description": "", "installed": installed, "enabled": enabled, "screens": [], "bots": []
    }))
    .unwrap()
}

#[test]
fn gates_the_page_on_the_build_space() {
    assert_eq!(space_gate("build", &[], false), SpaceGate::Unknown);
    let other: crate::models::spaces::SpaceView =
        serde_json::from_value(json!({ "id": "office", "description": "", "installed": true, "enabled": true, "screens": [], "bots": [] })).unwrap();
    assert_eq!(space_gate("build", &[other], true), SpaceGate::NotInstalled);
    assert_eq!(space_gate("build", &[space(false, false)], true), SpaceGate::NotInstalled);
    assert_eq!(space_gate("build", &[space(true, false)], true), SpaceGate::Off);
    assert_eq!(space_gate("build", &[space(true, true)], true), SpaceGate::Ready);
}

/// Regression: uninstalling the only Space leaves the loaded list empty, which is not "still loading".
#[test]
fn an_empty_loaded_space_list_means_build_is_not_installed() {
    assert_eq!(space_gate("build", &[], true), SpaceGate::NotInstalled);
}

#[test]
fn composer_placeholder_follows_the_thread() {
    assert_eq!(composer_placeholder(false, false), "Describe a task or ask a question");
    assert_eq!(composer_placeholder(true, false), "Describe what to build, fix, or refactor…");
    assert_eq!(composer_placeholder(true, true), "Steer the active build run…");
}

/// Regression: a send error stayed after the operator cleared the composer and after the gate
/// turned the Space back on.
#[test]
fn a_send_error_clears_on_edit_and_when_the_gate_reopens() {
    use crate::models::space_pages::SpacePages;
    let mut pages = SpacePages::default();
    pages.build.action_error = Some("Choose a folder to work in first.".to_owned());
    pages.build.composer_edited();
    assert_eq!(pages.build.action_error, None);

    pages.build.action_error = Some("Choose a folder to work in first.".to_owned());
    pages.research.action_error = Some("failed".to_owned());
    pages.space_turned_on();
    assert_eq!(pages.build.action_error, None);
    assert_eq!(pages.research.action_error, None);
}

#[test]
fn the_folder_filter_matches_names_ignoring_case() {
    let browse: FolderBrowseResult = serde_json::from_value(json!({
        "currentPath": "/Users/op", "homePath": "/Users/op", "parentPath": "/Users",
        "entries": [
            { "name": "RushDino", "path": "/Users/op/RushDino", "isGitRepo": true, "selectable": true },
            { "name": "research", "path": "/Users/op/research", "selectable": true },
            { "name": "Downloads", "path": "/Users/op/Downloads", "selectable": true }
        ]
    }))
    .unwrap();
    assert_eq!(browse.home_path.as_deref(), Some("/Users/op"));
    let names = |term: &str| filter_folders(&browse.entries, term).into_iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(names("  "), ["RushDino", "research", "Downloads"]);
    assert_eq!(names("RES"), ["research"]);
    assert_eq!(names("dino"), ["RushDino"]);
    assert!(names("zzz").is_empty());
}

fn sample_overview() -> BuildOverview {
    serde_json::from_value(json!({
        "running": [
            { "id": "t1", "title": "Disable send while an upload is pending", "status": "in_progress", "assignedAgent": "build-engineer", "threadId": "a" },
            { "id": "t5", "title": "Review the IME guard", "status": "review", "assignedAgent": "build-reviewer", "threadId": "b" }
        ],
        "progress": { "done": 5, "total": 9, "review": 1, "blocked": 0, "threadsOpen": 3 },
        "threads": [
            { "id": "a", "name": "Upload state", "description": "Keep send disabled.", "position": 0, "state": "moving", "done": 1, "total": 3,
              "tasks": [{ "id": "t1", "title": "Disable send", "status": "in_progress", "assignedAgent": "build-engineer" }] },
            { "id": "c", "name": "Ship", "description": "", "position": 2, "state": "not_started", "done": 0, "total": 0, "tasks": [] }
        ],
        "other": { "state": "done", "done": 2, "total": 2, "tasks": [] }
    }))
    .unwrap()
}

#[test]
fn reads_the_overview_route_shape() {
    let o = sample_overview();
    assert_eq!(o.running.len(), 2);
    assert_eq!(o.running[1].status, "review");
    assert_eq!(o.running[0].assigned_agent.as_deref(), Some("build-engineer"));
    assert_eq!(o.progress.threads_open, 3);
    assert_eq!(o.threads[0].group.tasks[0].title, "Disable send");
    assert_eq!(o.other.as_ref().map(|g| g.total), Some(2));
    let empty: BuildOverview = serde_json::from_value(json!({ "running": [], "progress": { "done": 0, "total": 0 }, "threads": [], "other": null })).unwrap();
    assert!(empty.other.is_none());
}

#[test]
fn the_progress_line_names_only_what_is_there() {
    let mut p = sample_overview().progress;
    assert_eq!(progress_line(&p), "1 in review · 3 threads open");
    p.review = 0;
    p.blocked = 2;
    p.threads_open = 1;
    assert_eq!(progress_line(&p), "2 blocked · 1 thread open");
    p = BuildProgress::default();
    assert_eq!(progress_line(&p), "");
}

#[test]
fn a_thread_bar_is_its_done_share_and_empty_threads_show_none() {
    let o = sample_overview();
    assert!((thread_fraction(o.threads[0].group.done, o.threads[0].group.total) - 1.0 / 3.0).abs() < 1e-6);
    assert_eq!(thread_fraction(0, 0), 0.0);
    assert_eq!(thread_state_label("moving"), "Moving");
    assert_eq!(thread_state_label("not_started"), "Not started");
    assert_eq!(thread_state_label("blocked"), "Blocked");
    assert_eq!(thread_state_label("done"), "Done");
}

#[test]
fn overview_blocks_show_only_with_session_tasks_or_threads() {
    let o = sample_overview();
    assert!(o.has_work());
    let empty: BuildOverview = serde_json::from_value(json!({ "running": [], "progress": { "done": 0, "total": 0 }, "threads": [], "other": null })).unwrap();
    assert!(!empty.has_work());
}

/// Regression: a failed send cleared the composer, because the view emptied it when the send
/// started (docs/features/desktop-app.md: a failed send keeps its text).
#[test]
fn a_failed_send_keeps_the_composer_text_and_an_accepted_one_clears_it() {
    use crate::models::space_pages::{SentCount, SpacePages};
    let mut pages = SpacePages::default();
    let mut seen = SentCount::default();

    pages.build.busy = true;
    pages.build.send_finished(Some("The provider is not connected.".to_owned()));
    assert!(!pages.build.busy);
    assert_eq!(pages.build.action_error.as_deref(), Some("The provider is not connected."));
    assert!(!pages.build.sent.clear_composer(&mut seen), "a failed send keeps the text");

    pages.build.send_finished(None);
    assert!(pages.build.sent.clear_composer(&mut seen), "an accepted send clears the text");
    assert!(!pages.build.sent.clear_composer(&mut seen), "and clears it once");

    let mut seen = SentCount::default();
    pages.research.send_finished(Some("failed".to_owned()));
    assert!(!pages.research.sent.clear_composer(&mut seen));
    pages.research.send_finished(None);
    assert!(pages.research.sent.clear_composer(&mut seen));

    let mut seen = SentCount::default();
    pages.office.send_finished(Some("failed".to_owned()));
    assert!(!pages.office.sent.clear_composer(&mut seen));
    // Regression: Dino's error showed twice, in its panel and above the page title.
    assert_eq!(pages.office.ask_error.as_deref(), Some("failed"));
    assert_eq!(pages.office.action_error, None, "a question's error stays in Dino's panel");
    pages.office.send_finished(None);
    assert!(pages.office.sent.clear_composer(&mut seen));
}
