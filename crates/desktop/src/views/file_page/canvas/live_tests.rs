//! The running canvas from the board's side: what it is told, and what its words do to the files.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::super::FilePage;
use crate::client::ApiClient;
use crate::models::cursors::ChangeVerb;
use crate::models::spaces::FileKind;
use crate::state::AppState;
use crate::theme::ActiveRushTheme as _;

const LOGIN: &str = "<main>\n  <h1>Hello</h1>\n  <p>Sign in</p>\n</main>\n";
/// What the frames of a designed canvas share, and those frames.
const LOOK: &str = ":root {\n  --accent: #4f46e5; /* one blue */\n  --gap: 12px;\n}\n\n\
.button { background: var(--accent); border-radius: 8px }\n.title { font: 700 28px/1.2 sans-serif }\n";
const PARTS: &str = "customElements.define(\"app-nav\", class extends HTMLElement {\n\
  connectedCallback() { this.innerHTML = `<nav><a>Home</a></nav>`; }\n});\n";
const HOME: &str = "<!doctype html>\n<html>\n<head>\n\
<link rel=\"stylesheet\" href=\"../design/look.css\">\n\
<script src=\"../design/parts.js\" defer></script>\n</head>\n<body>\n\
<app-nav></app-nav>\n<button class=\"button\" style=\"color: red; border-radius: 2px\">Go</button>\n\
</body>\n</html>\n";
const CARD: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">\
<rect width=\"50\" height=\"40\"/></svg>\n";

pub(super) struct Canvas {
    pub(super) page: Entity<FilePage>,
    pub(super) folder: PathBuf,
    name: String,
    _runtime: tokio::runtime::Runtime,
}

impl Canvas {
    /// Opens a canvas of two frames, whose board is told everything but shows nothing.
    fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Self, &'a mut VisualTestContext) {
        Self::open_with(
            cx,
            name,
            &[("Home/Login.html", LOGIN), ("Home/Card.svg", CARD)],
        )
    }

    /// Opens a canvas of two frames that share a stylesheet and a script, beside one with
    /// neither.
    fn designed<'a>(cx: &'a mut TestAppContext, name: &str) -> (Self, &'a mut VisualTestContext) {
        let files = [
            ("Home/A.html", HOME),
            ("Home/B.html", HOME),
            ("Home/Card.svg", CARD),
            ("design/look.css", LOOK),
            ("design/parts.js", PARTS),
        ];
        let (canvas, cx) = Self::open_with(cx, name, &files);
        canvas.wait(cx, "what they share", |page| {
            page.shown_sheets().len() == 1
                && page
                    .canvas_editor
                    .shared
                    .text(&canvas.path("design/parts.js"))
                    == Some(PARTS)
        });
        canvas.told(cx);
        (canvas, cx)
    }

    fn open_with<'a>(
        cx: &'a mut TestAppContext,
        name: &str,
        files: &[(&str, &str)],
    ) -> (Self, &'a mut VisualTestContext) {
        let frames = files
            .iter()
            .filter(|(file, _)| file.starts_with("Home/"))
            .count();
        let (canvas, cx) = Self::open_file(cx, &format!("{name}.canvas"), files, frames);
        canvas.page.read_with(cx, |page, _| {
            assert_eq!(page.canvas.selected_frame, None, "nobody picked one");
        });
        (canvas, cx)
    }

    /// Opens a canvas or a deck with this many frames among its files.
    pub(super) fn open_file<'a>(
        cx: &'a mut TestAppContext,
        name: &str,
        files: &[(&str, &str)],
        frames: usize,
    ) -> (Self, &'a mut VisualTestContext) {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"55".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let name = name.to_owned();
        let space = runtime.block_on(async { api.personal_space().await.unwrap().id });
        let folder = api.local_space_path(&space, "").unwrap().join(&name);
        let _ = std::fs::remove_dir_all(&folder);
        for (file, text) in files {
            let file = folder.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        cx.executor().allow_parking();
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| {
                let mut state = AppState::new_idle();
                state.api = Some(std::sync::Arc::new(api));
                state
            })
        });
        let path = name.clone();
        let (page, cx) = cx.add_window_view(|window, cx| {
            let kind = FileKind::from_name(&path);
            let mut page = FilePage::new(state, space, path, kind, window, cx);
            page.live.stand_in = Some(Vec::new());
            page
        });
        let canvas = Self {
            page,
            folder,
            name,
            _runtime: runtime,
        };
        canvas.wait(cx, "the frames", |page| {
            let placed = page.canvas.placed();
            placed.len() == frames && placed.iter().all(|placed| page.is_frame_read(placed))
        });
        canvas.says(cx, json!({ "said": "ready" }));
        (canvas, cx)
    }

    /// Runs the page until `ready`: its reads and saves happen on the app's own threads.
    pub(super) fn wait(
        &self,
        cx: &mut VisualTestContext,
        what: &str,
        ready: impl Fn(&FilePage) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if self.page.read_with(cx, |page, _| ready(page)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Reads the folder again. A read that is still under way would take the place of this one.
    pub(super) fn reread(&self, cx: &mut VisualTestContext) {
        self.wait(cx, "the earlier read", |page| !page.canvas_editor.reading);
        self.page.update(cx, |page, cx| page.load_canvas(cx));
    }

    pub(super) fn saved(&self, cx: &mut VisualTestContext) {
        self.wait(cx, "the save", |page| {
            !page.canvas_editor.dirty() && !page.canvas_editor.creating
        });
    }

    pub(super) fn says(&self, cx: &mut VisualTestContext, said: Value) {
        let said = serde_json::from_value(said).unwrap();
        self.page.update(cx, |page, cx| page.board_said(said, cx));
        cx.run_until_parked();
    }

    /// What the board was told since it was last asked, as (what, with).
    pub(super) fn told(&self, cx: &mut VisualTestContext) -> Vec<(String, Value)> {
        cx.run_until_parked();
        let told = self.page.update(cx, |page, _| {
            page.live.stand_in.replace(Vec::new()).unwrap()
        });
        told.iter()
            .map(|script| {
                let call = script.strip_prefix("board.").unwrap();
                let (what, with) = call.split_once('(').unwrap();
                let with = with.strip_suffix(')').unwrap();
                (what.to_owned(), serde_json::from_str(with).unwrap())
            })
            .collect()
    }

    /// The frames the board was last told of.
    fn frames(&self, cx: &mut VisualTestContext) -> Vec<Value> {
        let told = self.told(cx);
        let sync = told.iter().rev().find(|(what, _)| what == "sync");
        sync.expect("the board was told of its frames").1["frames"]
            .as_array()
            .unwrap()
            .clone()
    }

    pub(super) fn path(&self, frame: &str) -> String {
        format!("{}/{frame}", self.name)
    }

    pub(super) fn file(&self, frame: &str) -> String {
        std::fs::read_to_string(self.folder.join(frame)).unwrap()
    }

    /// Picks the heading of the login frame, as a click on it does.
    fn pick_heading(&self, cx: &mut VisualTestContext) {
        let path = self.path("Home/Login.html");
        self.says(
            cx,
            json!({ "said": "select", "frames": [path], "path": path, "info": {
                "node": 1, "chain": [1, 0], "tag": "h1", "box": [8, 20, 300, 40],
                "text": "Hello", "way": "flow", "sizable": true,
                "style": { "display": "block", "color": "rgb(0, 0, 0)", "font-size": "32px",
                    "background-color": "rgba(0, 0, 0, 0)", "opacity": "1", "font-weight": "700",
                    "padding-top": "0px", "border-top-left-radius": "0px" },
            }}),
        );
    }
}

// Failure cases: an edit made on the board reloads the frame it was made in, losing where the
// user was; undo changes the file but the board goes on showing the edit.
#[gpui::test]
fn canvas_edit_persists_undoes_and_rejects_stale_revision(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Edits");
    let told = canvas.told(cx);
    let sync = &told.iter().find(|(what, _)| what == "sync").unwrap().1;
    assert_eq!(sync["fit"], true);
    let names: Vec<_> = sync["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|frame| (frame["path"].as_str().unwrap(), frame["rev"].as_u64()))
        .collect();
    assert_eq!(
        names,
        [
            ("Edits.canvas/Home/Card.svg", Some(1)),
            ("Edits.canvas/Home/Login.html", Some(1))
        ]
    );

    canvas.pick_heading(cx);
    let picked = canvas.page.read_with(cx, |page, _| page.selection());
    let picked = picked.unwrap();
    assert_eq!(picked.label, "Hello");
    assert_eq!(
        picked.place.as_deref(),
        Some("<h1> in Edits.canvas/Home/Login.html, line 2")
    );
    canvas.told(cx);
    let path = canvas.path("Home/Login.html");
    let change = |rev: u64, color: &str| {
        json!({ "said": "edit", "path": path, "rev": rev, "changes": [
            { "node": 1, "style": { "color": color } },
        ]})
    };
    canvas.says(cx, change(1, "red"));
    canvas.saved(cx);
    assert_eq!(
        canvas.file("Home/Login.html"),
        LOGIN.replace("<h1>", "<h1 style=\"color: red\">")
    );
    let login = canvas.frames(cx).remove(1);
    assert_eq!(login["rev"], 1, "the frame that made the edit goes on");
    assert_eq!(login["look"], 2, "but a picture of it is out of date");

    canvas.says(cx, json!({ "said": "command", "name": "undo" }));
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), LOGIN);
    assert_eq!(canvas.frames(cx)[1]["rev"], 2, "the board shows the undo");

    // The frame has loaded again, so what is counted in the old one is of no use.
    canvas.says(cx, change(1, "blue"));
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), LOGIN);
    let error = canvas
        .page
        .read_with(cx, |page, _| page.canvas_editor.error.clone());
    assert_eq!(
        error.as_deref(),
        Some("This frame changed meanwhile. Try again.")
    );
}

// Failure case: a bot saves the frame while the user writes in it, and their words are gone.
#[gpui::test]
fn canvas_text_edit_merges_with_concurrent_external_edit(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Both");
    let path = canvas.path("Home/Login.html");
    let bots = |cx: &mut VisualTestContext, text: &str| {
        std::fs::write(canvas.folder.join("Home/Login.html"), text).unwrap();
        canvas.reread(cx);
        canvas.wait(cx, "the bot's text", |page| {
            page.live.text_of(&path) == Some(text)
        });
    };
    let words = |rev: u64, was: &str, now: &str| {
        json!({ "said": "edit", "path": path, "rev": rev, "changes": [
            { "node": 2, "text": { "run": 0, "was": was, "now": now } },
        ]})
    };
    let welcome = LOGIN.replace("Hello", "Welcome");
    bots(cx, &welcome);
    canvas.says(cx, words(1, "Sign in", "Log in"));
    canvas.saved(cx);
    let both = welcome.replace("Sign in", "Log in");
    assert_eq!(canvas.file("Home/Login.html"), both);
    assert_eq!(canvas.frames(cx)[1]["rev"], 3, "the board shows both");

    // With an element more, the place of the words is not known.
    let more = both.replace("<h1>", "<p>New</p><h1>");
    bots(cx, &more);
    canvas.says(cx, words(3, "Log in", "Enter"));
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), more);
}

#[gpui::test]
fn canvas_external_edit_syncs_to_board_and_clears_undo_history(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Shared");
    let path = canvas.path("Home/Login.html");
    canvas.says(
        cx,
        json!({ "said": "edit", "path": path, "rev": 1, "changes": [
            { "node": 2, "text": { "run": 0, "was": "Sign in", "now": "Log in" } },
        ]}),
    );
    canvas.saved(cx);
    assert_eq!(
        canvas.file("Home/Login.html"),
        LOGIN.replace("Sign in", "Log in")
    );
    canvas.told(cx);

    let theirs = LOGIN.replace("Hello", "Welcome back, everyone");
    std::fs::write(canvas.folder.join("Home/Login.html"), &theirs).unwrap();
    canvas.reread(cx);
    canvas.wait(cx, "the bot's text", |page| {
        page.live.text_of(&path) == Some(&theirs)
    });
    assert_eq!(canvas.frames(cx)[1]["rev"], 2);
    let undo = canvas
        .page
        .read_with(cx, |page, _| page.canvas_can_undo(false));
    assert!(!undo, "undo would take the bot's work back too");
}

#[gpui::test]
fn canvas_frame_placement_persists_to_index_and_undoes(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Places");
    let path = canvas.path("Home/Card.svg");
    canvas.told(cx);
    canvas.says(
        cx,
        json!({ "said": "place", "places": [
            { "path": path, "x": 40, "y": -300, "w": 200, "h": 100 },
        ]}),
    );
    canvas.saved(cx);
    let index: Value = serde_json::from_str(&canvas.file("canvas.json")).unwrap();
    assert_eq!(
        index["frames"]["Home/Card.svg"],
        json!({ "x": 40, "y": -300 })
    );
    let frames = canvas.frames(cx);
    assert_eq!(
        (&frames[0]["x"], &frames[0]["y"]),
        (&json!(40.0), &json!(-300.0))
    );

    canvas.says(cx, json!({ "said": "command", "name": "undo" }));
    canvas.saved(cx);
    let index: Value = serde_json::from_str(&canvas.file("canvas.json")).unwrap();
    assert_eq!(index["frames"].get("Home/Card.svg"), None);
}

#[gpui::test]
fn canvas_copy_delete_and_undo_restore_frame_and_position(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Copies");
    let path = canvas.path("Home/Card.svg");
    canvas.says(
        cx,
        json!({ "said": "copy", "places": [
            { "path": path, "x": 900, "y": 10, "w": 200, "h": 100 },
        ]}),
    );
    canvas.wait(cx, "the copy", |page| {
        let placed = page.canvas.placed();
        placed.len() == 3 && placed.iter().all(|placed| page.is_frame_read(placed))
    });
    assert_eq!(canvas.file("Home/Card 2.svg"), CARD);
    let copy = canvas.path("Home/Card 2.svg");
    canvas.page.read_with(cx, |page, _| {
        assert_eq!(page.canvas.selected_frame.as_ref(), Some(&copy));
        let placed = page.canvas.placed();
        let placed = placed.iter().find(|placed| placed.frame.path == copy);
        assert_eq!(
            placed.map(|placed| (placed.x, placed.y)),
            Some((900.0, 10.0))
        );
    });
    let told = canvas.told(cx);
    let picked = told.iter().rev().find(|(what, _)| what == "select");
    assert_eq!(
        picked.map(|(_, with)| with["reveal"].clone()),
        Some(json!(true)),
        "a copy out of sight comes into it"
    );

    canvas.says(cx, json!({ "said": "command", "name": "delete" }));
    canvas.saved(cx);
    assert!(!canvas.folder.join("Home/Card 2.svg").exists());
    canvas.wait(cx, "the list", |page| page.canvas.placed().len() == 2);

    canvas.says(cx, json!({ "said": "command", "name": "undo" }));
    canvas.wait(cx, "the frame's return", |page| {
        page.canvas.placed().len() == 3 && !page.canvas_editor.creating
    });
    assert_eq!(canvas.file("Home/Card 2.svg"), CARD);
    canvas.page.read_with(cx, |page, _| {
        let placed = page.canvas.placed();
        let placed = placed.iter().find(|placed| placed.frame.path == copy);
        assert_eq!(
            placed.map(|placed| (placed.x, placed.y)),
            Some((900.0, 10.0))
        );
    });
}

#[gpui::test]
fn canvas_version_preview_blocks_edits_and_restore_supports_undo(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Versions");
    let path = canvas.path("Home/Login.html");
    canvas.pick_heading(cx);
    canvas.says(
        cx,
        json!({ "said": "edit", "path": path, "rev": 1, "changes": [
            { "node": 1, "style": { "color": "red" } },
        ]}),
    );
    canvas.saved(cx);
    let red = canvas.file("Home/Login.html");
    canvas.wait(cx, "the versions", |page| {
        page.canvas_editor.versions_of_frame.count() == 2
    });
    canvas.told(cx);

    canvas
        .page
        .update(cx, |page, cx| page.look_at_frame_version_number(1, cx));
    canvas.wait(cx, "the first version", |page| {
        page.canvas_editor.versions_of_frame.earlier_text(&path) == Some(LOGIN)
    });
    assert_eq!(canvas.frames(cx)[1]["rev"], 2, "the board shows it");
    assert_eq!(canvas.file("Home/Login.html"), red, "the file stays");
    // An edit to what is only looked at goes nowhere.
    canvas.says(
        cx,
        json!({ "said": "edit", "path": path, "rev": 2, "changes": [
            { "node": 1, "style": { "color": "blue" } },
        ]}),
    );
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), red);

    canvas
        .page
        .update(cx, |page, cx| page.restore_frame_version(cx));
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), LOGIN);
    canvas.says(cx, json!({ "said": "command", "name": "undo" }));
    canvas.saved(cx);
    assert_eq!(canvas.file("Home/Login.html"), red);
}

// Failure case: a bot moves a frame and its cursor waits at the edge, on "canvas".
#[gpui::test]
fn canvas_external_index_move_updates_board_and_cursor_changes(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Arranged");
    canvas.told(cx);
    let index = json!({ "frames": { "Home/Card.svg": { "x": 0, "y": 1200 } } });
    std::fs::write(canvas.folder.join("canvas.json"), index.to_string()).unwrap();
    canvas.reread(cx);
    canvas.wait(cx, "the move", |page| page.canvas.placed()[0].y == 1200.0);
    assert_eq!(canvas.frames(cx)[0]["y"], json!(1200.0));
    let moved = canvas.page.read_with(cx, |page, _| {
        page.cursors.changes_in("Arranged.canvas/canvas.json")
    });
    let card = canvas.path("Home/Card.svg");
    assert_eq!(
        moved,
        [(ChangeVerb::Moving, Some("Card".to_owned()), vec![card])]
    );
}

// Failure case: one frame whose script never ends leaves the whole canvas empty, every time.
#[gpui::test]
fn canvas_stuck_loading_frame_times_out_and_recovers_on_change(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Stuck");
    canvas.told(cx);
    canvas.says(
        cx,
        json!({ "said": "loading", "path": canvas.path("Home/Login.html") }),
    );
    cx.executor().advance_clock(Duration::from_secs(9));
    cx.run_until_parked();
    canvas.says(cx, json!({ "said": "ready" }));
    let frames = canvas.frames(cx);
    assert_eq!(
        (&frames[0]["note"], &frames[0]["rev"]),
        (&Value::Null, &json!(1))
    );
    let note = frames[1]["note"].as_str().unwrap();
    assert!(note.contains("never finishes loading"), "{note}");

    // With another text it gets another chance.
    let theirs = LOGIN.replace("Hello", "Hello again");
    std::fs::write(canvas.folder.join("Home/Login.html"), theirs).unwrap();
    canvas.reread(cx);
    let path = canvas.path("Home/Login.html");
    canvas.wait(cx, "the new text", |page| {
        page.live.text_of(&path).is_some()
    });
    assert_eq!(canvas.frames(cx)[1]["note"], Value::Null);
}

// Failure cases: leaving a field writes what it was filled with; a value the frame cannot take
// goes to it; the field of one element writes to the next one picked.
#[gpui::test]
fn canvas_inspector_field_commits_element_styles_and_frame_dimensions(cx: &mut TestAppContext) {
    use crate::models::canvas::board::Field;
    let (canvas, cx) = Canvas::open(cx, "Fields");
    canvas.pick_heading(cx);
    canvas.told(cx);
    // As the panel does whenever it is drawn.
    let fill = |cx: &mut VisualTestContext| {
        canvas.page.update_in(cx, |page, window, cx| {
            let rush = *cx.rush_theme();
            page.render_fields(rush, window, cx);
        });
    };
    fill(cx);
    let commit = |cx: &mut VisualTestContext, field: Field, written: &str| {
        let written = written.to_owned();
        canvas
            .page
            .update(cx, |page, cx| page.commit_field(field, written, cx));
        let told = canvas.told(cx);
        told.into_iter()
            .filter(|(what, _)| what == "set")
            .map(|(_, with)| with)
            .collect::<Vec<_>>()
    };
    assert_eq!(commit(cx, Field::FontSize, "32"), Vec::<Value>::new());
    let path = canvas.path("Home/Login.html");
    assert_eq!(
        commit(cx, Field::FontSize, "40"),
        [json!({ "path": path, "node": 1, "fields": { "font-size": "40px" } })]
    );
    canvas.says(cx, json!({ "said": "refused", "fields": ["font-size"] }));
    let error = canvas
        .page
        .read_with(cx, |page, _| page.fields.error.clone());
    assert_eq!(error.as_deref(), Some("Size does not take this value."));

    // A frame's own fields are its place and its screen.
    canvas.says(
        cx,
        json!({ "said": "select", "frames": [path], "path": null, "info": null }),
    );
    fill(cx);
    canvas.page.update(cx, |page, cx| {
        page.commit_field(Field::Width, "390".into(), cx)
    });
    canvas.page.read_with(cx, |page, _| {
        assert_eq!(
            (&page.fields.error, &page.canvas_editor.error),
            (&None, &None)
        );
    });
    canvas.saved(cx);
    let index: Value = serde_json::from_str(&canvas.file("canvas.json")).unwrap();
    assert_eq!(index["frames"]["Home/Login.html"]["w"], json!(390));
}

// A new frame is a page here, and takes shapes right away.
#[gpui::test]
fn canvas_new_frame_selects_itself_and_accepts_added_shapes(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Fresh");
    canvas
        .page
        .update(cx, |page, cx| page.create_canvas_frame(cx));
    canvas.wait(cx, "the frame", |page| {
        let placed = page.canvas.placed();
        placed.len() == 3 && placed.iter().all(|placed| page.is_frame_read(placed))
    });
    let made = canvas.path("Home/Frame 1.html");
    canvas.page.read_with(cx, |page, _| {
        assert_eq!(page.canvas.selected_frame.as_deref(), Some(made.as_str()));
    });
    canvas.page.update(cx, |page, cx| {
        page.add_canvas_shape(crate::models::canvas::edit::ShapeKind::Rect, cx);
        assert_eq!(page.canvas_editor.error, None);
        assert!(page.canvas.selected_layer.is_some());
    });
    canvas.saved(cx);
    assert!(
        canvas
            .file("Home/Frame 1.html")
            .contains("position: absolute")
    );
}

// Failure case: a bot's save loads the frame again, and its cursor stays where the element was
// before, or on the frame's middle.
#[gpui::test]
fn canvas_element_bounds_cache_invalidates_after_frame_reload(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::open(cx, "Boxes");
    canvas.told(cx);
    let path = canvas.path("Home/Login.html");
    let bounds = |cx: &mut VisualTestContext| {
        canvas
            .page
            .update(cx, |page, _| page.live.bounds_of(&path, 1))
    };
    let asked = |cx: &mut VisualTestContext| {
        let told = canvas.told(cx);
        told.iter().filter(|(what, _)| what == "boxes").count()
    };
    assert_eq!(bounds(cx), None);
    assert_eq!((bounds(cx), asked(cx)), (None, 1), "asked once");
    let boxes = json!({ "said": "boxes", "path": path, "boxes": [[1, [8, 20, 300, 40]]] });
    canvas.says(cx, boxes);
    assert_eq!(bounds(cx), Some([8.0, 20.0, 300.0, 40.0]));
    canvas.says(cx, json!({ "said": "loading", "path": path }));
    canvas.says(cx, json!({ "said": "loaded", "path": path }));
    canvas.told(cx);
    assert_eq!(bounds(cx), None);
    assert_eq!(asked(cx), 1);
}

impl Canvas {
    /// Fills a field of what the frames share, and waits until it is saved.
    fn commit_shared(&self, cx: &mut VisualTestContext, name: &str, written: &str) {
        self.page.update(cx, |page, cx| {
            page.commit_shared_named(name, written, cx);
        });
        self.saved(cx);
    }

    pub(super) fn undo(&self, cx: &mut VisualTestContext) {
        self.says(cx, json!({ "said": "command", "name": "undo" }));
        self.saved(cx);
    }

    fn errors(&self, cx: &mut VisualTestContext) -> [Option<String>; 2] {
        self.page.read_with(cx, |page, _| {
            [page.canvas_editor.error.clone(), page.fields.error.clone()]
        })
    }

    /// Picks an element of frame A.
    fn pick_in_a(&self, cx: &mut VisualTestContext, node: usize, tag: &str, style: Value) {
        let path = self.path("Home/A.html");
        self.says(
            cx,
            json!({ "said": "select", "frames": [path], "path": path, "info": {
                "node": node, "chain": [node], "tag": tag, "box": [8, 20, 300, 40],
                "text": "Go", "way": "flow", "sizable": true, "style": style,
                "classes": ["button"], "names": { "background-color": "accent" },
            }}),
        );
    }
}

// Failure cases: a change to a shared color reaches the file but not the frames, or loads them
// again; it touches more of the stylesheet than the value; undo leaves the file changed.
#[gpui::test]
fn canvas_shared_token_edit_restyles_linked_frames_and_undoes(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::designed(cx, "Tokens");
    let restyled = |cx: &mut VisualTestContext| {
        let told = canvas.told(cx);
        let last = |name: &str| told.iter().rev().find(|(what, _)| what == name);
        let frames = &last("sync").expect("their pictures are old").1["frames"];
        for (frame, looks) in [(0, true), (1, true), (2, false)] {
            assert_eq!(frames[frame]["rev"], 1, "no frame loads again");
            assert_eq!(frames[frame]["look"].as_u64() > Some(1), looks);
        }
        last("restyle").expect("the frames are told").1.clone()
    };
    let both = [canvas.path("Home/A.html"), canvas.path("Home/B.html")];
    let sheet = canvas.path("design/look.css");
    canvas.commit_shared(cx, "--accent", "#ff0000");
    let red = LOOK.replace("#4f46e5", "#ff0000");
    assert_eq!(canvas.file("design/look.css"), red);
    assert_eq!(
        restyled(cx),
        json!({ "paths": both, "file": sheet, "n": 1 })
    );
    canvas.commit_shared(cx, ".title font-size", "32px");
    assert!(canvas.file("design/look.css").contains("32px"));
    canvas.undo(cx);
    assert_eq!(canvas.file("design/look.css"), red);
    canvas.undo(cx);
    assert_eq!(canvas.file("design/look.css"), LOOK);
    assert_eq!(restyled(cx)["n"], 4);
    assert_eq!(canvas.errors(cx), [None, None]);
}

// Failure case: a bot changed the stylesheet, and the user's change writes over it.
#[gpui::test]
fn canvas_shared_stylesheet_edit_rejects_stale_write_and_reloads_external_change(
    cx: &mut TestAppContext,
) {
    let (canvas, cx) = Canvas::designed(cx, "Bots");
    let file = canvas.folder.join("design/look.css");
    let write = |text: &str| {
        // Files tell their versions apart by the time they were written.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, text).unwrap();
    };
    let green = LOOK.replace("#4f46e5", "#00ff00");
    write(&green);
    canvas.commit_shared(cx, "--accent", "#ff0000");
    assert_eq!(canvas.file("design/look.css"), green);
    let error = "look.css changed meanwhile, so your change was left out.";
    assert_eq!(canvas.errors(cx)[0].as_deref(), Some(error));
    let sheet = canvas.path("design/look.css");
    canvas.wait(cx, "the bot's color", |page| {
        page.canvas_editor.shared.text(&sheet) == Some(green.as_str())
    });

    // Told of the change, the frames show it, and the user goes on from there.
    canvas.told(cx);
    let blue = LOOK.replace("#4f46e5", "#0000ff");
    write(&blue);
    canvas
        .page
        .update(cx, |page, cx| page.canvas_file_changed(&sheet, cx));
    canvas.wait(cx, "the bot's color", |page| {
        page.canvas_editor.shared.text(&sheet) == Some(blue.as_str())
    });
    let told = canvas.told(cx);
    assert!(told.iter().any(|(what, _)| what == "restyle"));
    canvas.commit_shared(cx, "--gap", "16px");
    assert_eq!(canvas.file("design/look.css"), blue.replace("12px", "16px"));
}

// Failure cases: the class changes but the picked element keeps its own value over it; undo takes
// two steps, or puts back only one of the files.
#[gpui::test]
fn canvas_class_scope_edit_updates_stylesheet_clears_inline_override_and_undoes(
    cx: &mut TestAppContext,
) {
    use crate::models::canvas::board::Field;
    let (canvas, cx) = Canvas::designed(cx, "Classes");
    let style = json!({ "display": "block", "border-top-left-radius": "2px",
        "background-color": "rgb(79, 70, 229)" });
    let commit = |cx: &mut VisualTestContext, reach: Option<&str>, written: &str| {
        canvas.pick_in_a(cx, 6, "button", style.clone());
        canvas.told(cx);
        canvas.page.update_in(cx, |page, window, cx| {
            let rush = *cx.rush_theme();
            page.render_fields(rush, window, cx);
            page.reach_for(reach);
            page.commit_field(Field::Radius, written.into(), cx);
        });
    };
    commit(cx, Some("button"), "12");
    canvas.saved(cx);
    assert_eq!(canvas.errors(cx), [None, None]);
    assert_eq!(
        canvas.file("design/look.css"),
        LOOK.replace("radius: 8px", "radius: 12px")
    );
    assert_eq!(
        canvas.file("Home/A.html"),
        HOME.replace("color: red; border-radius: 2px", "color: red")
    );
    assert_eq!(canvas.file("Home/B.html"), HOME);
    let told = canvas.told(cx);
    assert!(told.iter().all(|(what, _)| what != "set"));
    canvas.undo(cx);
    assert_eq!(canvas.file("design/look.css"), LOOK);
    assert_eq!(canvas.file("Home/A.html"), HOME);

    // For itself alone, it goes to the element as before.
    commit(cx, None, "4");
    let told = canvas.told(cx);
    assert!(told.iter().any(|(what, _)| what == "set"));
}

// Failure cases: an element a component draws is looked for in the frame's own file; the other
// frames go on with the old component.
#[gpui::test]
fn canvas_component_element_edit_updates_shared_script_and_reloads_frames(cx: &mut TestAppContext) {
    use crate::models::canvas::parts::APART;
    let (canvas, cx) = Canvas::designed(cx, "Parts");
    canvas.pick_in_a(cx, APART + 1, "a", json!({ "display": "inline" }));
    let picked = canvas.page.read_with(cx, |page, _| page.selection());
    assert_eq!(
        picked.unwrap().place.as_deref(),
        Some("<a> of Parts.canvas/Home/A.html, which Parts.canvas/design/parts.js, line 2 draws")
    );
    let path = canvas.path("Home/A.html");
    let edit = |rev: u64, was: &str, now: &str| {
        json!({ "said": "edit", "path": path, "rev": rev, "changes": [
            { "node": APART + 1, "text": { "run": null, "was": was, "now": now } },
        ]})
    };
    canvas.says(cx, edit(1, "Home", "Start"));
    canvas.saved(cx);
    assert_eq!(canvas.errors(cx), [None, None]);
    assert_eq!(
        canvas.file("design/parts.js"),
        PARTS.replace("Home", "Start")
    );
    assert_eq!(canvas.file("Home/A.html"), HOME);
    let frames = canvas.frames(cx);
    let revs: Vec<_> = frames.iter().map(|frame| frame["rev"].as_u64()).collect();
    assert_eq!(revs, [Some(2), Some(2), Some(1)]);
    canvas.undo(cx);
    assert_eq!(canvas.file("design/parts.js"), PARTS);
    assert_eq!(canvas.frames(cx)[1]["rev"], 3);
}

// Failure case: a new frame knows nothing of the design of those beside it.
#[gpui::test]
fn canvas_new_frame_inherits_sibling_stylesheet_and_script_links(cx: &mut TestAppContext) {
    let (canvas, cx) = Canvas::designed(cx, "Newer");
    canvas
        .page
        .update(cx, |page, cx| page.create_canvas_frame(cx));
    canvas.saved(cx);
    let made = canvas.file("Home/Frame 1.html");
    for tag in [
        "<link rel=\"stylesheet\" href=\"../design/look.css\">",
        "<script src=\"../design/parts.js\" defer></script>",
    ] {
        assert_eq!(made.matches(tag).count(), 1, "{made}");
    }
}
