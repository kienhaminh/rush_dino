//! A deck in the app: which slide the board is told of, and what becomes of the list of them.
use gpui::{TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::live_tests::Canvas;
use crate::models::canvas::board::Command;
use crate::models::spaces::file_name;

const SLIDE: &str = "<body><h1>Hello</h1></body>\n";
const LIST: &str = r#"{"title": "Talk", "slides": [
    {"file": "Intro.html", "notes": "Hi all"}, {"file": "Plan.html"}, {"file": "End.html"}
]}"#;

struct Deck(Canvas);

impl Deck {
    fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Self, &'a mut VisualTestContext) {
        let files = [
            ("End.html", SLIDE),
            ("Intro.html", SLIDE),
            ("Plan.html", SLIDE),
            ("parts/card.html", SLIDE),
            ("slides.json", LIST),
        ];
        let (canvas, cx) = Canvas::open_file(cx, &format!("{name}.slides"), &files, 3);
        (Self(canvas), cx)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.folder.join(file), text).unwrap();
    }

    /// The slides in the list, the shown one with a star.
    fn list(&self, cx: &VisualTestContext) -> String {
        self.0.page.read_with(cx, |page, _| {
            let shown = page.canvas.slide.as_deref();
            let slides = page.canvas.slides().iter().map(|slide| {
                let star = if shown == Some(slide.path.as_str()) {
                    "*"
                } else {
                    ""
                };
                format!("{star}{}", slide.name)
            });
            slides.collect::<Vec<_>>().join(", ")
        })
    }

    fn turn(&self, cx: &mut VisualTestContext, to: Command) {
        self.0.page.update(cx, |page, cx| page.turn_slide(to, cx));
    }

    /// Waits until there are this many slides, all read.
    fn has(&self, cx: &mut VisualTestContext, what: &str, count: usize) {
        self.0.wait(cx, what, |page| {
            let placed = page.canvas.placed();
            placed.len() == count && placed.iter().all(|placed| page.is_frame_read(placed))
        });
    }

    /// What the file holds, as names with their notes.
    fn saved(&self, cx: &mut VisualTestContext) -> String {
        self.0.saved(cx);
        let list: Value = serde_json::from_str(&self.0.file("slides.json")).unwrap();
        assert_eq!(list["title"], "Talk");
        let slides = list["slides"].as_array().unwrap().iter().map(|slide| {
            let skip = if slide["skip"] == true { "-" } else { "" };
            let notes = slide["notes"].as_str().map(|notes| format!(" ({notes})"));
            let file = slide["file"].as_str().unwrap();
            format!(
                "{skip}{}{}",
                file.trim_end_matches(".html"),
                notes.unwrap_or_default()
            )
        });
        slides.collect::<Vec<_>>().join(", ")
    }

    fn notes(&self, cx: &mut VisualTestContext, text: &str) {
        self.0.page.update_in(cx, |page, window, cx| {
            let field = page.fields.notes.as_ref().unwrap().field();
            field.update(cx, |field, cx| {
                field.set_value("", window, cx);
                field.insert(text.to_owned(), window, cx);
            });
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
    }
}

// Failure cases: all slides lie over each other on the board; a click on the slide before, heard
// late, turns the deck back to it.
#[gpui::test]
fn deck_stage_renders_active_slide_and_ignores_stale_selection(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "Stage");
    assert_eq!(deck.list(cx), "*Intro, Plan, End");
    let stage = |cx: &mut VisualTestContext| {
        let told = deck.0.told(cx);
        let syncs = || {
            told.iter()
                .filter(|(what, _)| what == "sync")
                .map(|(_, sync)| sync)
        };
        let sync = syncs().next_back().unwrap();
        assert_eq!(sync["as"], "stage");
        let [frame] = sync["frames"].as_array().unwrap().as_slice() else {
            panic!("one slide: {sync}");
        };
        assert_eq!((&frame["w"], &frame["h"]), (&json!(1920.0), &json!(1080.0)));
        let fit = syncs().any(|sync| sync["fit"] == true);
        (file_name(frame["path"].as_str().unwrap()).to_owned(), fit)
    };
    assert_eq!(stage(cx), ("Intro.html".into(), true));
    deck.0
        .says(cx, json!({ "said": "command", "name": "next" }));
    assert_eq!(stage(cx), ("Plan.html".into(), false));
    deck.0.says(
        cx,
        json!({ "said": "select", "frames": [deck.0.path("Intro.html")], "path": null, "info": null }),
    );
    assert_eq!(deck.list(cx), "Intro, *Plan, End");
    deck.turn(cx, Command::Last);
    deck.turn(cx, Command::Next);
    assert_eq!(deck.list(cx), "Intro, Plan, *End");
    deck.turn(cx, Command::First);
    deck.turn(cx, Command::Previous);
    assert_eq!(deck.list(cx), "*Intro, Plan, End");
}

#[gpui::test]
fn deck_create_duplicate_and_undo_redo_preserve_slide_order_and_notes(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "New slide");
    deck.0
        .page
        .update(cx, |page, cx| page.create_canvas_frame(cx));
    deck.has(cx, "the new slide", 4);
    assert_eq!(deck.list(cx), "Intro, *Slide 1, Plan, End");
    assert_eq!(deck.saved(cx), "Intro (Hi all), Slide 1, Plan, End");
    assert!(deck.0.file("Slide 1.html").contains("width: 1920px"));

    deck.0.undo(cx);
    deck.0.saved(cx);
    deck.has(cx, "the slide to go", 3);
    assert_eq!(deck.list(cx), "Intro, *Plan, End");
    assert_eq!(deck.saved(cx), "Intro (Hi all), Plan, End");
    deck.0
        .page
        .update(cx, |page, cx| page.canvas_undo(true, cx));
    deck.has(cx, "the slide again", 4);
    assert_eq!(deck.list(cx), "Intro, *Slide 1, Plan, End");
    assert_eq!(deck.saved(cx), "Intro (Hi all), Slide 1, Plan, End");

    // A copy has the notes too.
    deck.turn(cx, Command::First);
    deck.0.page.update(cx, |page, cx| page.duplicate_picked(cx));
    deck.has(cx, "the copy", 5);
    assert_eq!(deck.list(cx), "Intro, *Intro 2, Slide 1, Plan, End");
    assert_eq!(
        deck.saved(cx),
        "Intro (Hi all), Intro 2 (Hi all), Slide 1, Plan, End"
    );
}

// Failure case: undo brings the slide back at the end, without its notes.
#[gpui::test]
fn deck_undo_restores_deleted_slide_at_original_index_with_notes(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "Delete slide");
    deck.0.page.update(cx, |page, cx| page.delete_picked(cx));
    assert_eq!(deck.list(cx), "*Plan, End");
    assert_eq!(deck.saved(cx), "Plan, End");
    assert!(!deck.0.folder.join("Intro.html").exists());
    deck.0.undo(cx);
    deck.has(cx, "the slide again", 3);
    assert_eq!(deck.list(cx), "*Intro, Plan, End");
    assert_eq!(deck.saved(cx), "Intro (Hi all), Plan, End");
    assert_eq!(deck.0.file("Intro.html"), SLIDE);
}

#[gpui::test]
fn deck_reorder_skip_and_undo_preserve_external_notes_edit(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "Order");
    let end = deck.0.path("End.html");
    deck.0
        .page
        .update(cx, |page, cx| page.move_slide(&end, 0, cx));
    assert_eq!(deck.list(cx), "*End, Intro, Plan");
    deck.0.page.update(cx, |page, cx| page.skip_slide(&end, cx));
    assert_eq!(deck.saved(cx), "-End, Intro (Hi all), Plan");
    let shown = deck.0.page.read_with(cx, |page, _| page.slides_shown());
    assert_eq!(
        shown,
        [
            (1, deck.0.path("Intro.html")),
            (2, deck.0.path("Plan.html"))
        ]
    );
    // A bot changes it meanwhile, which undo leaves alone.
    let list = deck.0.file("slides.json").replace("Hi all", "Welcome");
    deck.write("slides.json", &list);
    deck.0.reread(cx);
    deck.0.wait(cx, "the bot's notes", |page| {
        page.canvas
            .deck()
            .unwrap()
            .slide("Intro.html")
            .unwrap()
            .notes
            == "Welcome"
    });
    deck.0.undo(cx);
    deck.0.undo(cx);
    assert_eq!(deck.list(cx), "Intro, Plan, *End");
    assert_eq!(deck.saved(cx), "Intro (Welcome), Plan, End");
}

// Failure case: the notes a user types are gone when the list cannot be written just then.
#[gpui::test]
fn deck_notes_merge_with_external_edits_and_recover_after_corrupt_json(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "Notes");
    deck.turn(cx, Command::Next);
    cx.run_until_parked();
    deck.write("slides.json", &LIST.replace("Hi all", "Welcome"));
    deck.notes(cx, "Say why");
    assert_eq!(deck.saved(cx), "Intro (Welcome), Plan (Say why), End");

    deck.write("slides.json", "{oops");
    deck.notes(cx, "Say how");
    deck.0
        .wait(cx, "the failure", |page| page.canvas_editor.error.is_some());
    assert_eq!(deck.0.file("slides.json"), "{oops");
    deck.write("slides.json", LIST);
    deck.0.page.update(cx, |page, cx| page.load_canvas(cx));
    assert_eq!(deck.saved(cx), "Intro (Hi all), Plan (Say how), End");
    deck.0
        .page
        .read_with(cx, |page, _| assert_eq!(page.canvas_editor.error, None));
}

#[gpui::test]
fn deck_external_slide_deletion_selects_neighbor_or_clears_when_empty(cx: &mut TestAppContext) {
    let (deck, cx) = Deck::open(cx, "Gone");
    deck.turn(cx, Command::Last);
    std::fs::remove_file(deck.0.folder.join("End.html")).unwrap();
    deck.write("New.html", SLIDE);
    deck.0.reread(cx);
    deck.0.wait(cx, "the new list", |page| {
        page.canvas.slides().iter().any(|slide| slide.name == "New")
    });
    assert_eq!(
        deck.list(cx),
        "Intro, Plan, *New",
        "it lies where the other did"
    );
    deck.0.told(cx);
    for file in ["New.html", "Plan.html", "Intro.html"] {
        std::fs::remove_file(deck.0.folder.join(file)).unwrap();
    }
    deck.0.reread(cx);
    deck.0
        .wait(cx, "an empty deck", |page| page.canvas.slides().is_empty());
    deck.0.page.read_with(cx, |page, _| {
        assert_eq!(
            (&page.canvas.slide, &page.canvas.selected_frame),
            (&None, &None)
        );
    });
}
