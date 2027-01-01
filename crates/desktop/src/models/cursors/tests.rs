use super::*;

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
        area: None,
    }
}

fn change(verb: ChangeVerb, what: &str, about: &str) -> Change {
    Change {
        what: Some(what.into()),
        about: about.into(),
        ..bare(verb)
    }
}

fn bare(verb: ChangeVerb) -> Change {
    Change {
        verb,
        what: None,
        about: String::new(),
        spots: Vec::new(),
    }
}

#[test]
fn labels_name_what_the_bot_does_and_where() {
    let edit = step(1, CursorAction::Edit, Some("A.canvas/Home.svg"), false);
    assert_eq!(step_label(&edit, Some("Home"), None, None), "Editing Home");
    assert_eq!(
        step_label(
            &edit,
            Some("Home"),
            Some(&change(ChangeVerb::Typing, "“Start free”", "")),
            None
        ),
        "Typing in “Start free”"
    );
    assert_eq!(
        step_label(&edit, Some("Home"), Some(&bare(ChangeVerb::Moving)), None),
        "Moving Home"
    );
    assert_eq!(
        step_label(
            &edit,
            Some("Pricing"),
            Some(&bare(ChangeVerb::Drawing)),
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
    let typed = change(ChangeVerb::Typing, "Title", "");
    board.note_changes(
        "A.canvas/Home.svg",
        vec![typed.clone()],
        now + Duration::from_secs(1),
    );
    assert_eq!(board.change_for(&pixel), Some(&typed));
    // A change long after the edit is someone else's.
    let mut later = CursorBoard::default();
    later.apply(vec![pixel.clone()], now);
    later.note_changes(
        "A.canvas/Home.svg",
        vec![typed.clone()],
        now + SAME_EDIT * 2,
    );
    assert_eq!(later.change_for(&pixel), None);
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

// Failure cases: two bots that saved a file at nearly the same time both point at one bot's
// change, or a cursor leaves its place while the bot reads before its next edit.
#[test]
fn cursor_board_assigns_concurrent_changes_to_matching_bot_area() {
    let now = Instant::now();
    let mut board = CursorBoard::default();
    let edit = |seq| Some(step(seq, CursorAction::Edit, Some("Rain.song"), false));
    let at_work = |bot: &str, seq, area: &str| FileCursor {
        area: Some(area.into()),
        ..cursor(bot, true, edit(seq), edit(seq))
    };
    let list = vec![
        at_work("drums", 1, "drums"),
        at_work("lyrics", 2, "the words of the verse"),
    ];
    board.apply(list.clone(), now);
    let beat = change(ChangeVerb::Editing, "the Drums beat", "Drums beat");
    let words = change(ChangeVerb::Typing, "“Rain”", "lyrics words Verse");
    board.note_changes("Rain.song", vec![beat.clone(), words.clone()], now);
    assert_eq!(board.change_for(&list[0]), Some(&beat));
    assert_eq!(board.change_for(&list[1]), Some(&words));
    let look = step(3, CursorAction::View, Some("Rain.song"), true);
    let reading = cursor("drums", true, Some(look.clone()), Some(look));
    board.apply(vec![reading.clone(), list[1].clone()], now);
    assert_eq!(board.change_for(&reading), None);
    assert_eq!(board.last_change(&reading), Some(&beat));
}

#[test]
fn find_area_matches_label_with_highest_word_overlap() {
    let names = ["Verse", "Verse 2", "Drums", "Drums, Verse 2", ""];
    let find = |area| find_area(area, names).map(|ix| names[ix]);
    assert_eq!(find("drums"), Some("Drums"));
    assert_eq!(find("the drum part"), Some("Drums"));
    assert_eq!(find("verse 2"), Some("Verse 2"));
    assert_eq!(find("Drums in verse 2"), Some("Drums, Verse 2"));
    assert_eq!(find("everything"), None);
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
