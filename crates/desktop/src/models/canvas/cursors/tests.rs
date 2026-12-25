use super::*;
use crate::models::canvas::{CanvasFrame, FrameKind, find_layer, parse_frame};

const BEFORE: &str = r#"<svg width="400" height="300"><g id="Card"><rect id="Button" x="10" y="20" width="100" height="40"/><text id="Title" x="10" y="100">Get started</text></g></svg>"#;

fn change(old: &str, new: &str) -> Change {
    describe_change(old, new, &parse_frame(new, FrameKind::Svg)).expect("a change")
}

fn place(change: Change) -> (ChangeVerb, Vec<String>) {
    (change.verb, change.spots)
}

#[test]
fn a_changed_text_is_typing_on_its_layer() {
    let after = BEFORE.replace("Get started", "Start free");
    assert_eq!(
        place(change(BEFORE, &after)),
        (ChangeVerb::Typing, vec!["0.1".to_owned()])
    );
}

#[test]
fn changed_position_attributes_are_moving_and_others_are_editing() {
    let moved = BEFORE.replace(r#"x="10" y="20""#, r#"x="40" y="25""#);
    assert_eq!(
        place(change(BEFORE, &moved)),
        (ChangeVerb::Moving, vec!["0.0".to_owned()])
    );
    let recolored = BEFORE.replace(r#"id="Button" x="10""#, r#"id="Button" fill="red" x="10""#);
    assert_eq!(
        place(change(BEFORE, &recolored)),
        (ChangeVerb::Editing, vec!["0.0".to_owned()])
    );
}

#[test]
fn an_inserted_element_is_adding_that_element() {
    let after = BEFORE.replace(
        "</g>",
        r#"<rect id="Badge" x="1" y="1" width="5" height="5"/></g>"#,
    );
    assert_eq!(
        place(change(BEFORE, &after)),
        (ChangeVerb::Adding, vec!["0.2".to_owned()])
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
        find_layer(&layers, &found.spots[0]).unwrap().name,
        "Button2"
    );
}

#[test]
fn the_same_markup_is_no_change_and_a_change_outside_layers_names_none() {
    assert!(describe_change(BEFORE, BEFORE, &parse_frame(BEFORE, FrameKind::Svg)).is_none());
    let after = BEFORE.replace(r#"width="400""#, r#"width="420""#);
    assert_eq!(place(change(BEFORE, &after)), (ChangeVerb::Editing, vec![]));
    // Multi-byte text is cut on character boundaries.
    let old = BEFORE.replace("Get started", "Bắt đầu");
    let new = BEFORE.replace("Get started", "Bắt đầu ngay");
    assert_eq!(change(&old, &new).verb, ChangeVerb::Typing);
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
fn text_layers_are_named_by_their_words() {
    let parsed = parse_frame(BEFORE, FrameKind::Svg);
    let title = find_layer(&parsed.layers, "0.1").unwrap();
    assert_eq!(layer_label(title), "Title");
    let plain = parse_frame("<svg><text>Hello</text></svg>", FrameKind::Svg);
    assert_eq!(layer_label(&plain.layers[0]), "“Hello”");
}
