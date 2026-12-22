use super::*;
use crate::models::canvas::{CanvasFrame, FrameKind, find_layer, parse_frame};

const BEFORE: &str = r#"<svg width="400" height="300"><g id="Card"><rect id="Button" x="10" y="20" width="100" height="40"/><text id="Title" x="10" y="100">Get started</text></g></svg>"#;

fn change(old: &str, new: &str) -> FrameChange {
    describe_change(old, new, &parse_frame(new, FrameKind::Svg)).expect("a change")
}

fn step(seq: u64, action: CursorAction, path: Option<&str>, running: bool) -> CursorStep {
    CursorStep {
        seq,
        action,
        tool: "edit".into(),
        path: path.map(str::to_owned),
        to: None,
        running,
        failed: false,
    }
}

fn cursor(
    bot: &str,
    active: bool,
    doing: Option<CursorStep>,
    at: Option<CursorStep>,
) -> FileCursor {
    FileCursor {
        bot_id: bot.into(),
        active,
        doing,
        at,
    }
}

#[test]
fn a_changed_text_is_typing_on_its_layer() {
    let after = BEFORE.replace("Get started", "Start free");
    assert_eq!(
        change(BEFORE, &after),
        FrameChange {
            layer: Some("0.1".into()),
            verb: ChangeVerb::Typing
        }
    );
}

#[test]
fn changed_position_attributes_are_moving_and_others_are_editing() {
    let moved = BEFORE.replace(r#"x="10" y="20""#, r#"x="40" y="25""#);
    assert_eq!(
        change(BEFORE, &moved),
        FrameChange {
            layer: Some("0.0".into()),
            verb: ChangeVerb::Moving
        }
    );
    let recolored = BEFORE.replace(r#"id="Button" x="10""#, r#"id="Button" fill="red" x="10""#);
    assert_eq!(
        change(BEFORE, &recolored),
        FrameChange {
            layer: Some("0.0".into()),
            verb: ChangeVerb::Editing
        }
    );
}

#[test]
fn an_inserted_element_is_adding_that_element() {
    let after = BEFORE.replace(
        "</g>",
        r#"<rect id="Badge" x="1" y="1" width="5" height="5"/></g>"#,
    );
    assert_eq!(
        change(BEFORE, &after),
        FrameChange {
            layer: Some("0.2".into()),
            verb: ChangeVerb::Adding
        }
    );
    // The new element starts like the one before it: still found from its own `<`.
    let twin = BEFORE.replace(
        r#"<text id="Title""#,
        r#"<rect id="Button2" x="10" y="70" width="100" height="40"/><text id="Title""#,
    );
    let found = change(BEFORE, &twin);
    assert_eq!(found.verb, ChangeVerb::Adding);
    let layers = parse_frame(&twin, FrameKind::Svg).layers;
    assert_eq!(
        find_layer(&layers, found.layer.as_deref().unwrap())
            .unwrap()
            .name,
        "Button2"
    );
}

#[test]
fn the_same_markup_is_no_change_and_a_change_outside_layers_names_none() {
    assert!(describe_change(BEFORE, BEFORE, &parse_frame(BEFORE, FrameKind::Svg)).is_none());
    let after = BEFORE.replace(r#"width="400""#, r#"width="420""#);
    assert_eq!(
        change(BEFORE, &after),
        FrameChange {
            layer: None,
            verb: ChangeVerb::Editing
        }
    );
    // Multi-byte text is cut on character boundaries.
    let old = BEFORE.replace("Get started", "Bắt đầu");
    let new = BEFORE.replace("Get started", "Bắt đầu ngay");
    assert_eq!(change(&old, &new).verb, ChangeVerb::Typing);
}

#[test]
fn labels_name_what_the_bot_does_and_where() {
    let edit = step(1, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    assert_eq!(step_label(&edit, Some("Home"), None, None), "Editing Home");
    assert_eq!(
        step_label(
            &edit,
            Some("Home"),
            Some((ChangeVerb::Typing, Some("“Start free”"))),
            None
        ),
        "Typing in “Start free”"
    );
    assert_eq!(
        step_label(&edit, Some("Home"), Some((ChangeVerb::Moving, None)), None),
        "Moving Home"
    );
    assert_eq!(
        step_label(
            &edit,
            Some("Pricing"),
            Some((ChangeVerb::Drawing, None)),
            None
        ),
        "Drawing Pricing"
    );
    let view = step(2, CursorAction::View, None, true);
    assert_eq!(
        step_label(&view, Some("the canvas"), None, None),
        "Looking at the canvas"
    );
    let message = step(3, CursorAction::Message, None, true);
    assert_eq!(
        step_label(&message, None, None, Some("Pixel")),
        "Talking to Pixel"
    );
    assert_eq!(
        step_label(&step(4, CursorAction::Run, None, true), None, None, None),
        "Rendering video"
    );
}

#[test]
fn targets_are_named_as_the_canvas_shows_them() {
    let frame = CanvasFrame {
        path: "A.canvas/Mobile/Home.svg".into(),
        name: "Home".into(),
        ..Default::default()
    };
    let pages = vec![CanvasPage {
        folder: "Mobile".into(),
        name: "Mobile".into(),
        frames: vec![frame],
    }];
    assert_eq!(target_name("A.canvas", "A.canvas", &pages), "the canvas");
    assert_eq!(
        target_name("A.canvas/Mobile/Home.svg", "A.canvas", &pages),
        "Home"
    );
    assert_eq!(
        target_name("A.canvas/Mobile", "A.canvas", &pages),
        "the Mobile page"
    );
    assert_eq!(target_name("notes/plan.md", "A.canvas", &pages), "plan");
}

#[test]
fn a_cursor_points_at_the_changed_box_or_inside_its_frame() {
    let size = FrameSize {
        width: 400.0,
        height: 300.0,
    };
    let button = LayerProps {
        x: Some(10.0),
        y: Some(20.0),
        width: Some(100.0),
        height: Some(40.0),
    };
    let spot = frame_spot((60.0, 80.0), size, Some(&button), 0.5, 0, true);
    assert_eq!((spot.x, spot.y), (60.0 + 30.0, 80.0 + 20.0));
    assert_eq!(spot.outline, Some((65.0, 90.0, 50.0, 20.0)));
    let point = LayerProps {
        x: Some(10.0),
        y: Some(100.0),
        ..Default::default()
    };
    let spot = frame_spot((0.0, 0.0), size, Some(&point), 1.0, 0, true);
    assert_eq!((spot.x, spot.y, spot.outline), (10.0, 100.0, None));
    let first = frame_spot((0.0, 0.0), size, None, 1.0, 0, false);
    let second = frame_spot((0.0, 0.0), size, None, 1.0, 1, false);
    assert!(
        second.x > first.x && second.y >= first.y + 36.0,
        "the next cursor on a frame clears the tag of the one before"
    );
    assert!(first.outline.is_none());
    let tiny = frame_spot(
        (0.0, 0.0),
        FrameSize {
            width: 10.0,
            height: 10.0,
        },
        None,
        1.0,
        3,
        true,
    );
    assert_eq!((tiny.x, tiny.y), (5.0, 5.0));
}

#[test]
fn a_glide_eases_to_its_target_and_can_be_redirected() {
    let start = Instant::now();
    let mut glide = Glide::at((0.0, 0.0), start);
    glide.aim((100.0, 0.0), start, false);
    let half = glide.position(start + GLIDE / 2);
    assert!(
        half.0 > 50.0 && half.0 < 100.0,
        "eased out: past halfway at half time ({half:?})"
    );
    assert_eq!(glide.position(start + GLIDE), (100.0, 0.0));
    assert!(glide.moving(start + GLIDE / 2) && !glide.moving(start + GLIDE));
    // Redirected mid-way, it starts from where it is.
    glide.aim((100.0, 100.0), start + GLIDE / 2, false);
    assert_eq!(glide.position(start + GLIDE / 2), half);
    glide.aim((5.0, 5.0), start, true);
    assert_eq!(glide.position(start), (5.0, 5.0));
}

#[test]
fn a_finished_call_is_named_for_a_while_then_the_bot_is_thinking() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    let done = step(1, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    let list = vec![cursor(
        "pixel",
        true,
        Some(done.clone()),
        Some(done.clone()),
    )];
    assert!(
        board.apply(list.clone(), now),
        "a finished edit asks for a reread"
    );
    assert!(!board.apply(list.clone(), now), "only once");
    let shown = &board.cursors[0];
    assert_eq!(
        board.status(shown, now + STEP_HOLD / 2),
        CursorStatus::Step(&done)
    );
    assert_eq!(board.status(shown, now + STEP_HOLD), CursorStatus::Thinking);
    let idle = cursor("main", true, None, None);
    assert_eq!(board.status(&idle, now), CursorStatus::Thinking);
    let running = step(2, CursorAction::Run, None, true);
    board.apply(
        vec![cursor("pixel", true, Some(running.clone()), Some(done))],
        now + STEP_HOLD * 2,
    );
    assert_eq!(
        board.status(&board.cursors[0], now + STEP_HOLD * 3),
        CursorStatus::Step(&running)
    );
}

#[test]
fn a_bot_that_stops_shows_done_then_fades_and_is_dropped() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    board.apply(vec![cursor("pixel", true, None, None)], now);
    assert_eq!(board.opacity("pixel", now, false), 1.0);
    // The server stops listing it.
    board.apply(Vec::new(), now);
    assert_eq!(board.cursors.len(), 1, "kept while it fades");
    assert_eq!(board.status(&board.cursors[0], now), CursorStatus::Done);
    assert_eq!(board.opacity("pixel", now + DONE_HOLD / 2, false), 1.0);
    let mid = board.opacity("pixel", now + DONE_HOLD + FADE / 2, false);
    assert!(mid > 0.0 && mid < 1.0);
    assert!(board.animating(now + DONE_HOLD + FADE / 2));
    assert_eq!(
        board.opacity("pixel", now + DONE_HOLD, true),
        0.0,
        "reduced motion skips the fade"
    );
    board.apply(Vec::new(), now + DONE_HOLD + FADE);
    assert!(board.cursors.is_empty() && board.shown.is_empty());
    // Coming back to work brings it back at full strength.
    board.apply(vec![cursor("pixel", true, None, None)], now + DONE_HOLD * 3);
    assert_eq!(board.opacity("pixel", now + DONE_HOLD * 3, false), 1.0);
}

#[test]
fn a_frame_change_belongs_to_the_edit_seen_around_the_same_time() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    let edit = step(5, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    let pixel = cursor("pixel", true, Some(edit.clone()), Some(edit));
    board.apply(vec![pixel.clone()], now);
    let typed = FrameChange {
        layer: Some("0.1".into()),
        verb: ChangeVerb::Typing,
    };
    board.note_change(
        "A.canvas/Home.svg",
        typed.clone(),
        now + Duration::from_secs(1),
    );
    assert_eq!(board.change_for(&pixel), Some(&typed));
    // A change long after the edit is someone else's.
    board.note_change("A.canvas/Home.svg", typed, now + SAME_EDIT * 2);
    assert_eq!(board.change_for(&pixel), None);
    // A bot that only looked has no change.
    let look = step(6, CursorAction::View, Some("A.canvas/Home.svg"), false);
    assert_eq!(
        board.change_for(&cursor("sketch", true, None, Some(look))),
        None
    );
}

#[test]
fn the_server_list_reads_with_missing_fields_and_unknown_actions() {
    let json = r#"[{"botId":"pixel","active":true,"doing":{"seq":3,"action":"dance","tool":"x","running":true},"at":null},{"botId":"main"}]"#;
    let list: Vec<FileCursor> = serde_json::from_str(json).unwrap();
    assert_eq!(list[0].doing.as_ref().unwrap().action, CursorAction::Other);
    assert!(!list[1].active && list[1].doing.is_none());
}

#[test]
fn text_layers_are_named_by_their_words() {
    let parsed = parse_frame(BEFORE, FrameKind::Svg);
    let title = find_layer(&parsed.layers, "0.1").unwrap();
    assert_eq!(layer_label(title), "Title");
    let plain = parse_frame("<svg><text>Hello</text></svg>", FrameKind::Svg);
    assert_eq!(layer_label(&plain.layers[0]), "“Hello”");
}

#[test]
fn failed_steps_do_not_trigger_reload_and_restart_resets_reread_seq() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    let mut failed_edit = step(10, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    failed_edit.failed = true;
    assert!(!board.apply(
        vec![cursor(
            "pixel",
            true,
            Some(failed_edit.clone()),
            Some(failed_edit.clone())
        )],
        now,
    ));
    let ok_edit = step(10, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    assert!(board.apply(
        vec![cursor("pixel", true, Some(ok_edit.clone()), Some(ok_edit))],
        now,
    ));
    // Simulate server restart: incoming seq drops to 1 while a fading old bot still had seq 10.
    let restarted = step(1, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    assert!(board.apply(
        vec![cursor(
            "sketch",
            true,
            Some(restarted.clone()),
            Some(restarted.clone()),
        )],
        now,
    ));
    // Pre-restart fading cursor is dropped and subsequent polls at seq 1 do not reload again.
    assert_eq!(board.cursors.len(), 1);
    assert_eq!(board.cursors[0].bot_id, "sketch");
    assert!(!board.apply(
        vec![cursor(
            "sketch",
            true,
            Some(restarted.clone()),
            Some(restarted),
        )],
        now,
    ));
    // Deserializing `failed` defaults to false when omitted.
    let parsed: CursorStep = serde_json::from_str(r#"{"seq":1,"action":"edit"}"#).unwrap();
    assert!(!parsed.failed);
}

#[test]
fn highest_seq_bot_aging_out_of_linger_does_not_reset_reread_seq() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    let pixel_edit = step(10, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    let sketch_edit = step(2, CursorAction::Edit, Some("A.canvas/Card.svg"), false);
    assert!(board.apply(
        vec![
            cursor("pixel", false, Some(pixel_edit.clone()), Some(pixel_edit)),
            cursor(
                "sketch",
                true,
                Some(sketch_edit.clone()),
                Some(sketch_edit.clone())
            ),
        ],
        now,
    ));
    // `pixel` ages out of server LINGER while `sketch` remains at seq 2.
    assert!(!board.apply(
        vec![cursor(
            "sketch",
            true,
            Some(sketch_edit.clone()),
            Some(sketch_edit)
        )],
        now + Duration::from_secs(1),
    ));
    // Even a new post-linger edit below 10 (e.g. from before pixel finished) must not reset.
    let late_edit = step(5, CursorAction::Edit, Some("A.canvas/Card.svg"), false);
    assert!(!board.apply(
        vec![cursor(
            "sketch",
            true,
            Some(late_edit.clone()),
            Some(late_edit)
        )],
        now + Duration::from_secs(2),
    ));
}
