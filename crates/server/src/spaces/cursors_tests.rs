use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{DateTime, Utc};
use rushdino_agent::tool_activity::ToolActivity;

use super::*;

const FOLDER: &str = "/work/site";
const CANVAS: &str = "App.canvas";

fn call(
    seq: u64,
    tool: &str,
    args: &[(&str, &str)],
    at: DateTime<Utc>,
    done: bool,
) -> ToolActivity {
    ToolActivity {
        seq,
        tool_call_id: format!("c{seq}"),
        tool: tool.to_owned(),
        args: args
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
        started_at: at,
        finished_at: done.then_some(at),
        failed: false,
    }
}

fn cursors(
    calls: Vec<(&str, Vec<ToolActivity>)>,
    working: &[&str],
    now: DateTime<Utc>,
) -> Vec<FileCursor> {
    let calls: HashMap<String, Vec<ToolActivity>> = calls
        .into_iter()
        .map(|(bot, calls)| (bot.to_owned(), calls))
        .collect();
    let working: Vec<String> = working.iter().map(|b| (*b).to_owned()).collect();
    file_cursors(
        Path::new(FOLDER),
        "space-1",
        CANVAS,
        calls,
        &working,
        &HashMap::from([("pixel".to_owned(), "hero".to_owned())]),
        now,
    )
}

#[test]
fn a_bot_rests_on_the_last_frame_it_touched_while_doing_something_else() {
    let now = Utc::now();
    let calls = vec![
        call(1, "read", &[("path", "App.canvas/Home.svg")], now, true),
        call(
            2,
            "edit",
            &[("path", "/work/site/App.canvas/Home.svg")],
            now,
            true,
        ),
        call(3, "message_bot", &[("to", "pixel")], now, false),
    ];
    let list = cursors(vec![("main", calls)], &["main"], now);
    assert_eq!(list.len(), 1);
    let cursor = &list[0];
    assert!(cursor.active);
    let at = cursor.at.as_ref().expect("rests on the frame");
    assert_eq!(
        (at.seq, at.action, at.path.as_deref()),
        (2, CursorAction::Edit, Some("App.canvas/Home.svg"))
    );
    let doing = cursor.doing.as_ref().unwrap();
    assert_eq!(
        (doing.action, doing.to.as_deref(), doing.running),
        (CursorAction::Message, Some("pixel"), true)
    );
}

#[test]
fn space_tool_calls_count_only_for_this_space_and_creates_get_their_extension() {
    let now = Utc::now();
    let here = call(
        1,
        "space",
        &[
            ("action", "create_file"),
            ("space_id", "space-1"),
            ("parent", "App.canvas/"),
            ("name", "Pricing"),
            ("kind", "doc"),
        ],
        now,
        true,
    );
    let step_here = step(&here, Path::new(FOLDER), "space-1");
    assert_eq!(
        (step_here.action, step_here.path.as_deref()),
        (CursorAction::Create, Some("App.canvas/Pricing.md"))
    );

    let page = call(
        2,
        "space",
        &[
            ("action", "create_folder"),
            ("space_id", "space-1"),
            ("parent", "App.canvas"),
            ("name", "Mobile"),
        ],
        now,
        true,
    );
    assert_eq!(
        step(&page, Path::new(FOLDER), "space-1").path.as_deref(),
        Some("App.canvas/Mobile")
    );

    let elsewhere = call(
        3,
        "space",
        &[
            ("action", "write_file"),
            ("space_id", "space-2"),
            ("path", "App.canvas/Home.svg"),
        ],
        now,
        true,
    );
    let step_elsewhere = step(&elsewhere, Path::new(FOLDER), "space-1");
    assert_eq!(
        (step_elsewhere.action, step_elsewhere.path),
        (CursorAction::Edit, None)
    );
}

#[test]
fn paths_outside_the_folder_or_with_parent_steps_are_dropped() {
    let folder = Path::new(FOLDER);
    assert_eq!(
        relative(folder, "./App.canvas//Home.svg").as_deref(),
        Some("App.canvas/Home.svg")
    );
    assert_eq!(
        relative(folder, "/work/site/App.canvas").as_deref(),
        Some("App.canvas")
    );
    assert_eq!(relative(folder, "/elsewhere/App.canvas"), None);
    assert_eq!(relative(folder, "App.canvas/../../secret"), None);
    assert_eq!(relative(folder, "."), None);
    assert!(inside(CANVAS, "App.canvas/Home.svg"));
    assert!(inside(CANVAS, "App.canvas"));
    assert!(!inside(CANVAS, "App.canvas.bak/Home.svg"));
}

#[test]
fn a_bot_that_stopped_lingers_briefly_and_a_working_bot_without_calls_is_listed() {
    let now = Utc::now();
    let recent = vec![call(
        1,
        "write",
        &[("path", "App.canvas/Home.svg")],
        now - chrono::Duration::seconds(5),
        true,
    )];
    let old = vec![call(
        2,
        "write",
        &[("path", "App.canvas/Home.svg")],
        now - LINGER - chrono::Duration::seconds(1),
        true,
    )];
    let list = cursors(vec![("pixel", recent), ("sketch", old)], &["main"], now);
    let ids: Vec<(&str, bool)> = list.iter().map(|c| (c.bot_id.as_str(), c.active)).collect();
    assert_eq!(ids, vec![("main", true), ("pixel", false)]);
    assert!(list[0].doing.is_none() && list[0].at.is_none());
    assert_eq!(
        (list[0].area.as_deref(), list[1].area.as_deref()),
        (None, Some("hero"))
    );
}

#[test]
fn a_call_still_running_keeps_its_bot_active() {
    let now = Utc::now() - chrono::Duration::minutes(5);
    let list = cursors(
        vec![(
            "pixel",
            vec![call(
                1,
                "video",
                &[("action", "render"), ("path", "Film.rdvideo")],
                now,
                false,
            )],
        )],
        &[],
        Utc::now(),
    );
    assert_eq!(list.len(), 1);
    assert!(list[0].active);
    assert_eq!(list[0].doing.as_ref().unwrap().action, CursorAction::Run);
    assert!(list[0].at.is_none());
}

#[test]
fn blank_space_id_defaults_and_empty_folder_skips_server_paths() {
    let now = Utc::now();
    let blank = call(
        1,
        "space",
        &[
            ("action", "read_file"),
            ("space_id", "   "),
            ("path", "notes.md"),
        ],
        now,
        true,
    );
    assert_eq!(
        step(&blank, Path::new(""), "space-1").path.as_deref(),
        Some("notes.md")
    );
    let server_read = call(2, "read", &[("path", "notes.md")], now, true);
    assert_eq!(step(&server_read, Path::new(""), "space-1").path, None);
    let server_glob = call(3, "glob", &[("path", "src")], now, true);
    assert_eq!(step(&server_glob, Path::new(""), "space-1").path, None);
}

#[test]
fn a_bot_on_a_video_rests_on_the_file_it_works_on() {
    let now = Utc::now();
    for (action, does) in [
        ("look", CursorAction::View),
        ("transcribe", CursorAction::View),
        ("extract_audio", CursorAction::Run),
        ("render", CursorAction::Run),
        ("retouch", CursorAction::Edit),
        ("cut", CursorAction::Edit),
        ("verify", CursorAction::View),
    ] {
        let args = [("action", action), ("path", "Clips/cut.rdvideo")];
        // My Space is on the desktop: the server has no folder for it.
        let step = step(&call(1, "video", &args, now, true), Path::new(""), "s");
        assert_eq!(
            (step.action, step.path.as_deref()),
            (does, Some("Clips/cut.rdvideo"))
        );
    }
}
