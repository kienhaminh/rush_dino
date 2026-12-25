//! A chat whose bots split one message: beside a song, and on its own in Groups.
use std::path::Path;

use gpui::{AppContext as _, Entity, VisualTestAppContext, px, size};
use rushdino_desktop::{
    models::{
        song::{Song, changes::changes},
        spaces::FolderSpace,
    },
    state::AppState,
    theme::AppearancePreference,
    views::{
        file_page::snapshot::{self, Contents},
        groups::feed::GroupFeed,
    },
};
use serde_json::{Value, json};

use super::{apply_base_fixture, click, file_page, settle};

pub const SCENE: &str = "team_chat";
const SPACE: &str = "space-1";
const PATH: &str = "Rain.song";

/// How far the bots are with the message.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Quiet,
    Choosing,
    Working,
    Done,
}

pub fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
) -> Vec<String> {
    let mut files = Vec::new();
    for (stage, name) in [
        (Stage::Quiet, "quiet"),
        (Stage::Choosing, "choosing"),
        (Stage::Working, "working"),
        (Stage::Done, "done"),
    ] {
        cx.update(|app| {
            app.set_reduce_motion(true);
            app_state.update(app, |state, cx| {
                apply_base_fixture(state);
                state.api = None;
                state.spaces.list = vec![FolderSpace {
                    id: SPACE.into(),
                    name: "My Space".into(),
                    path: "/tmp/space".into(),
                    managed: true,
                    created_at: String::new(),
                    updated_at: String::new(),
                }];
                state.file_panel = true;
                state.set_appearance(pref, None, cx);
                cx.notify();
            });
        });
        let detail = serde_json::from_value(json!({"file": {
            "id": "song", "spaceId": SPACE, "path": PATH, "kind": "song",
            "conversationId": "song-chat", "groupId": "song-group"
        }}))
        .expect("file fixture");
        let (window, page) = file_page::open(
            cx,
            app_state,
            (SPACE, PATH),
            (1280.0, 820.0),
            Some(detail),
            Contents::Song(Box::new(song())),
        );
        cx.update(|app| {
            app_state.update(app, |state, cx| {
                state.file_panel = true;
                cx.notify();
            });
            snapshot::chat(&page, chat(stage), app);
            if stage == Stage::Working {
                let new = song();
                let mut old = new.clone();
                old.notes[1].syllable = None;
                let bots = [("linh-nguyen", "lyrics"), ("reviewer", "chords")];
                let cursors = file_page::at_work(PATH, &bots, changes(&old, &new));
                snapshot::cursors(&page, cursors, app);
            }
        });
        settle(cx);
        cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
            .expect("next frame");
        settle(cx);
        if stage == Stage::Done {
            // The chorus, picked in the arrangement, shows in the chat box.
            click(cx, window, 700.0, 131.0);
        }
        let file = format!("{SCENE}_file_{name}_{mode}.png");
        cx.capture_screenshot(window)
            .expect("capture the file's chat")
            .save(dir.join(&file))
            .expect("save the file's chat");
        files.push(file);
        file_page::close(cx, app_state, window);
    }
    let window = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |window, app| {
            let feed = app.new(|cx| {
                let mut feed = GroupFeed::new(app_state.clone(), "launch-group".into(), window, cx);
                feed.fill(chat(Stage::Working), cx);
                feed
            });
            app.new(|cx| gpui_component::Root::new(feed, window, cx))
        })
        .expect("open the group");
    settle(cx);
    let file = format!("{SCENE}_group_{mode}.png");
    cx.capture_screenshot(window.into())
        .expect("capture the group")
        .save(dir.join(&file))
        .expect("save the group");
    files.push(file);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .expect("close the group");
    files
}

/// The Groups page with one group open and another beside it, for the scenes of the app window.
pub fn page(details: bool) -> Value {
    let group = |id: &str, title: &str, members: &[&str]| {
        let members: Vec<_> = members.iter().map(|id| json!({"id": id})).collect();
        json!({"id": id, "title": title, "lead": "main", "members": members})
    };
    json!({
        "groups": [
            group("rain", "Bài nhạc mưa", &["main", "linh-nguyen", "builder", "reviewer"]),
            group("launch", "Launch week", &["architect", "builder"]),
        ],
        "chat": chat(Stage::Working),
        "details": details,
    })
}

/// The group's detail as the server answers it.
fn chat(stage: Stage) -> Value {
    let at = |minute: u32| {
        chrono::Local::now()
            .date_naive()
            .and_hms_opt(9, minute, 0)
            .and_then(|at| at.and_local_timezone(chrono::Local).single())
            .expect("a time today")
            .to_rfc3339()
    };
    let post = |seq: u32, author: &str, body: &str| {
        json!({"id": format!("m{seq}"), "seq": seq, "author": author, "body": body,
            "parentId": null, "createdAt": at(seq * 3), "silent": false, "deliveries": []})
    };
    let mut messages = vec![
        post(
            1,
            "operator",
            "Viết giúp mình bài nhạc mưa: lời cho verse và chorus, rồi thêm trống cho hợp.",
        ),
        post(
            2,
            "linh-nguyen",
            "Mình nhận phần lời: verse 8 câu, chorus 4 câu.",
        ),
        post(
            3,
            "builder",
            "Mình nhận phần trống. Mình làm sau khi có lời để nhịp khớp với câu hát.",
        ),
    ];
    let part = |id: &str, title: &str, status: &str, owner: &str, after: &[&str]| json!({"id": id, "title": title, "status": status, "owner": owner, "after": after});
    let round = match stage {
        Stage::Quiet => {
            messages.clear();
            Value::Null
        }
        Stage::Choosing => {
            messages.truncate(1);
            json!({"id": "m1", "state": "open", "listening": true, "parts": [], "working": []})
        }
        Stage::Working => json!({
            "id": "m1", "state": "open", "listening": false,
            "parts": [
                part("p1", "Lời cho verse và chorus", "in_progress", "linh-nguyen", &[]),
                part("p3", "Hợp âm", "in_progress", "reviewer", &[]),
                part("p2", "Trống", "todo", "builder", &["Lời cho verse và chorus"]),
            ],
            "working": [
                {"botId": "linh-nguyen", "state": "processing"},
                {"botId": "reviewer", "state": "retrying"}
            ]
        }),
        Stage::Done => {
            messages.extend([
                post(4, "linh-nguyen", "Lời đã xong. @builder câu 3 của chorus dài hơn một nhịp."),
                post(5, "builder", "Trống đã xong, mình thêm một nhịp nghỉ ở câu 3."),
                post(
                    6,
                    "main",
                    "Bài đã đủ lời và trống. Mình nghe lại cả bài: verse và chorus khớp nhịp, chưa có phần kết.",
                ),
            ]);
            json!({"id": "m1", "state": "done", "listening": false, "parts": [
                part("p1", "Lời cho verse và chorus", "completed", "linh-nguyen", &[]),
                part("p2", "Trống", "completed", "builder", &[]),
            ], "working": []})
        }
    };
    let member = |id: &str, name: &str| json!({"id": id, "slug": id, "displayName": name});
    json!({
        "group": {"id": "song-group", "title": PATH, "lead": "main", "members": [
            member("main", "Dino"),
            member("linh-nguyen", "Linh Nguyễn"),
            member("builder", "Builder"),
            member("reviewer", "Reviewer"),
        ]},
        "messages": messages, "hasMore": false, "tasks": [], "round": round
    })
}

fn song() -> Song {
    serde_json::from_value(json!({
        "format": "rushdino.song", "version": 1, "title": "Rain", "key": "Am", "meter": "4/4", "tempo": 84,
        "sections": [{"name":"Verse", "startBar":1, "bars":4}, {"name":"Chorus", "startBar":5, "bars":4}],
        "notes": [
            {"bar":1,"beat":1,"pitch":"A4","duration":1,"syllable":"Mưa"},
            {"bar":1,"beat":2,"pitch":"C5","duration":1,"syllable":"rơi"},
            {"bar":2,"beat":1,"pitch":"D5","duration":2,"syllable":"đêm"},
            {"bar":5,"beat":1,"pitch":"E5","duration":1,"syllable":"Em"},
            {"bar":5,"beat":3,"pitch":"C5","duration":2,"syllable":"về"}
        ],
        "chords": [{"bar":1,"beat":1,"symbol":"Am"},{"bar":2,"beat":1,"symbol":"F"},{"bar":5,"beat":1,"symbol":"C"}],
        "tracks": [
            {"part": "vocal", "instrument": 0, "volume": 0.8, "mute": false, "solo": false},
            {"part": "chords", "instrument": 2, "volume": 0.8, "mute": false, "solo": false},
            {"part": "drums", "instrument": 1, "volume": 0.8, "mute": false, "solo": false}
        ]
    }))
    .expect("song fixture")
}
