use gpui::{Bounds, point, px, size};
#[cfg(feature = "visual-snapshot")]
use gpui::{IntoElement, ParentElement as _, Styled as _, Window, div};

#[cfg(feature = "visual-snapshot")]
use crate::theme::RushTheme;

use super::layout::build_layout;
#[cfg(feature = "visual-snapshot")]
use super::paint::NativeDiagram;
use super::paint::{Curve, LEAST_FIT, ZOOM_STEP, beside_label, part_of, zoom_step, zoom_to_fit};
use super::types::{DiagramLayout, LaidOutSeqRow, SELF_CALL_REACH, estimate_text_width};
use serde_json::json;

#[test]
fn lays_out_flowchart_with_subgraph_cycle_labels_and_tones_without_nans() {
    let src = r#"
    flowchart LR
      subgraph Core [RushDino Core]
        A[User Input] -->|submit| B{Router}:::accent
        B -->|fast| C([Reply]):::success
        B -.->|tool| D[(SQLite)]:::attention
        D -->|retry| B
      end
    "#;
    let layout = build_layout(src, None).unwrap();
    let DiagramLayout::Flow {
        width,
        height,
        groups,
        nodes,
        edges,
    } = layout
    else {
        panic!("expected Flow layout");
    };
    assert!(width.is_finite() && width > 240.0);
    assert!(height.is_finite() && height > 100.0);
    assert_eq!(groups.len(), 1);
    assert_eq!(nodes.len(), 4);
    assert_eq!(edges.len(), 4);
    assert!(
        nodes
            .iter()
            .all(|n| n.x.is_finite() && n.y.is_finite() && n.x >= 0.0 && n.y >= 0.0)
    );
    assert!(edges.iter().all(|e| e.sx.is_finite() && e.ex.is_finite()));
}

#[test]
fn lays_out_sequence_state_er_timeline_and_json_graphs() {
    let seq = r#"
    sequenceDiagram
      participant U as User
      participant A as Agent
      U->>A: Run audit
      alt cached
        A-->>U: Instant summary
      else fresh
        Note right of A: Query DB
        A->>A: Format
        A-->>U: Final widget
      end
    "#;
    let DiagramLayout::Sequence {
        participants,
        rows,
        blocks,
        ..
    } = build_layout(seq, None).unwrap()
    else {
        panic!("expected Sequence layout");
    };
    assert_eq!(participants.len(), 2);
    assert_eq!(rows.len(), 5);
    assert_eq!(blocks.len(), 1);

    let state = "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> [*]";
    assert!(matches!(
        build_layout(state, None).unwrap(),
        DiagramLayout::Flow { edges, .. } if edges.len() == 3
    ));

    let er = "erDiagram\nBOT ||--o{ MESSAGE : sends\nBOT {\n  text id PK\n  text slug\n}";
    assert!(matches!(
        build_layout(er, None).unwrap(),
        DiagramLayout::Flow { nodes, .. } if nodes.len() == 2
    ));

    let tl = "timeline\ntitle Launch\nQ1 : Design : Audit prompts\nQ2 : Ship : Native GPUI";
    assert!(matches!(
        build_layout(tl, None).unwrap(),
        DiagramLayout::Timeline { .. }
    ));

    let json_graph = json!({
        "type": "flowchart",
        "direction": "TD",
        "groups": [{ "id": "g1", "title": "Edge", "nodes": ["gw"] }],
        "nodes": [
            { "id": "gw", "label": "API Gateway", "subtitle": "TLS", "tone": "accent" },
            { "id": "wk", "label": "Worker", "detail": "Async queue" }
        ],
        "edges": [{ "from": "gw", "to": "wk", "label": "dispatch" }]
    });
    let DiagramLayout::Flow { nodes, edges, .. } =
        build_layout(&json_graph.to_string(), None).unwrap()
    else {
        panic!("expected JSON Flow layout");
    };
    assert_eq!(nodes.len(), 2);
    assert_eq!(edges.len(), 1);
    assert_eq!(nodes[1].detail.as_deref(), Some("Async queue"));
}

// Failure cases: a line runs through its own label, stops far from it, or goes missing
// because it has none.
#[test]
fn beside_label_splits_edge_curve_around_label_bounds() {
    let line: Curve = [(0.0, 50.0), (60.0, 50.0), (120.0, 50.0), (180.0, 50.0)];
    assert_eq!(beside_label(line, None), [(0.0, 1.0)]);
    let label = Bounds::new(point(px(70.0), px(40.0)), size(px(40.0), px(20.0)));
    let parts = beside_label(line, Some(label));
    let [before, after] = parts[..] else {
        panic!("{parts:?}");
    };
    let before = part_of(line, before.0, before.1);
    let after = part_of(line, after.0, after.1);
    assert_eq!((before[0], after[3]), (line[0], line[3]));
    assert!((before[3].0 - 70.0).abs() < 4.0, "{before:?}");
    assert!((after[0].0 - 110.0).abs() < 4.0, "{after:?}");
    let elsewhere = Bounds::new(point(px(70.0), px(0.0)), size(px(40.0), px(20.0)));
    assert_eq!(beside_label(line, Some(elsewhere)), [(0.0, 1.0)]);
}

// Failure cases: what the last participant tells itself is cut off at the drawing's edge.
#[test]
fn sequence_layout_reserves_width_for_self_call_label() {
    let text = "Đọc lại toàn bộ lịch sử trò chuyện";
    let steps = format!("sequenceDiagram\n  A->>B: Gửi\n  B->>B: {text}\n");
    let layout = build_layout(&steps, None).unwrap();
    let DiagramLayout::Sequence { rows, width, .. } = layout else {
        panic!("a sequence");
    };
    let LaidOutSeqRow::Msg { from_x, .. } = &rows[1] else {
        panic!("a message");
    };
    assert!(width >= from_x + SELF_CALL_REACH + estimate_text_width(text, 11.5));
}

#[test]
fn reports_clean_error_on_invalid_syntax() {
    assert!(build_layout("not a diagram", None).is_err());
}

// Failure case: a step whose name is not plain ASCII, or is a phrase, is left out together
// with its arrows and nothing says so.
#[test]
fn diagram_parser_preserves_unicode_and_multi_word_node_labels() {
    let labels = |source: &str| {
        let DiagramLayout::Flow { nodes, edges, .. } = build_layout(source, None).unwrap() else {
            panic!("expected a flow");
        };
        let labels: Vec<String> = nodes.iter().map(|n| n.lines.join(" ")).collect();
        (labels, edges.len())
    };
    let steps = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();

    let states = "stateDiagram-v2\nChờ --> Chạy\nChạy --> Xong: hết việc";
    assert_eq!(labels(states), (steps(&["Chờ", "Chạy", "Xong"]), 2));
    // The same accents as separate marks, the way macOS writes file names.
    let marks = "flowchart LR\nCho\u{31b}\u{300} --> Xong";
    assert_eq!(labels(marks).1, 1);
    let phrases = "flowchart LR\nChờ lượt --> Đang chạy:::accent\nĐang chạy -->|lỗi| \"Thử lại\"";
    assert_eq!(
        labels(phrases),
        (steps(&["Chờ lượt", "Đang chạy", "Thử lại"]), 2)
    );
    let labelled = "flowchart LR\nđẩy[Đẩy lên dev] --> kiểm{Qua hết?}";
    assert_eq!(labels(labelled), (steps(&["Đẩy lên dev", "Qua hết?"]), 1));
    let tables = "erDiagram\nBOT ||--o{ \"Tin nhắn\" : gửi\n\"Tin nhắn\" {\n  text nội_dung\n}";
    assert_eq!(labels(tables), (steps(&["BOT", "Tin nhắn"]), 1));

    // A line that is not a step does not turn into one.
    let notes = "flowchart LR\nA --> B\nclick A callback\naccTitle: Luồng chính";
    assert_eq!(labels(notes), (steps(&["A", "B"]), 1));
}

// Failure cases: a wide diagram is cut off or shrinks until its text cannot be read, a small
// one is blown up, or the zoom buttons skip its real size.
#[test]
fn diagram_layout_and_zoom_fit_within_available_width() {
    let steps = "flowchart LR\nA --> B --> C --> D";
    let width = |room| build_layout(steps, room).unwrap().dimensions().0;
    let roomy = width(None);
    assert_eq!(width(Some(roomy)), roomy);
    assert!(
        width(Some(roomy - 40.0)) < roomy,
        "its steps move closer first"
    );

    assert_eq!(zoom_to_fit(1000.0, 850.0), 0.85);
    assert_eq!(zoom_to_fit(4000.0, 850.0), LEAST_FIT);
    assert_eq!(zoom_to_fit(300.0, 850.0), 1.0);
    assert_eq!(zoom_step(0.9, ZOOM_STEP), 1.0);
    assert_eq!(zoom_step(1.1, 1.0 / ZOOM_STEP), 1.0);
    assert!(zoom_step(1.0, ZOOM_STEP) > 1.1);
    assert!(zoom_step(1.0, 1.0 / ZOOM_STEP) < 0.9);
}

#[cfg(feature = "visual-snapshot")]
struct Chat(f32);

#[cfg(feature = "visual-snapshot")]
impl gpui::Render for Chat {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let steps = "flowchart LR\nĐẩy lên dev --> Kiểm tra --> Dựng image --> Cập nhật";
        let diagram = NativeDiagram::new("d".into(), steps.to_owned(), RushTheme::light());
        div().w(px(self.0)).child(diagram)
    }
}

// Failure case: a diagram a little wider than the chat is cut off at its right.
#[cfg(feature = "visual-snapshot")]
#[gpui::test]
fn native_diagram_shows_overflow_indicator_only_when_narrower_than_min_fit(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::init_theme(cx);
    });
    let (chat, cx) = cx.add_window_view(|_, _| Chat(560.0));
    let mut cut = |width: f32| {
        chat.update(cx, |chat, cx| {
            chat.0 = width;
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
        cx.debug_bounds("more-right").is_some()
    };
    assert!(!cut(560.0), "it shrinks to fit");
    assert!(
        cut(300.0),
        "too narrow to read whole, so it says that it goes on"
    );
    assert!(!cut(900.0), "and it is whole again with room");
}
