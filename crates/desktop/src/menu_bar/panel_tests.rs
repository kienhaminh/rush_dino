use super::*;
use crate::menu_bar::shape::SHEET_RADIUS;
use crate::theme::RADIUS_CAPSULE;

#[test]
fn the_sheet_turns_in_step_with_the_chat_box() {
    assert_eq!(SHEET_RADIUS, RADIUS_CAPSULE + ROW_SIDE);
}

/// The panel in motion, on the test's clock.
#[cfg(feature = "visual-snapshot")]
mod moves {
    use gpui::{TestAppContext, VisualTestContext};
    use serde_json::json;

    use super::*;

    fn waiting_requests(count: usize) -> Vec<crate::models::InputRequest> {
        (0..count)
            .map(|i| {
                serde_json::from_value(json!({
                    "requestId": format!("r{i}"),
                    "agentId": "main",
                    "payload": { "spec": { "kind": "question", "version": 1, "title": "Check the draft", "fields": [] } },
                }))
                .unwrap()
            })
            .collect()
    }

    /// The panel with nothing to tell, in its window and not shown yet.
    fn panel(
        cx: &mut TestAppContext,
    ) -> (Entity<AppState>, Entity<PanelView>, &mut VisualTestContext) {
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| {
                let mut state = AppState::new_idle();
                let ready = json!({"status": "ok", "apiLevel": u32::MAX, "version": "9.9.9"});
                state.server_status = ServerStatus::Ready(serde_json::from_value(ready).unwrap());
                let dino = json!({"id": "main", "name": "Dino"});
                state.agents = vec![serde_json::from_value(dino).unwrap()];
                state.agents_loaded = true;
                state
            })
        });
        let shown = state.clone();
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| PanelView::new(shown, false, window, cx));
            made = Some(panel.clone());
            gpui_component::Root::new(panel, window, cx)
        });
        draw(cx);
        (state, made.unwrap(), cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        for _ in 0..2 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    }

    /// The panel's outline and its window's height, frame after frame for this long.
    fn frames(
        view: &Entity<PanelView>,
        ms: u64,
        cx: &mut VisualTestContext,
    ) -> Vec<(Outline, Pixels)> {
        (0..ms / 16)
            .map(|_| {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                draw(cx);
                cx.read(|cx| (view.read(cx).outline(), view.read(cx).fits()))
            })
            .collect()
    }

    fn widths(frames: &[(Outline, Pixels)]) -> Vec<f32> {
        let width = |(outline, _): &(Outline, Pixels)| f32::from(outline.sheet.size.width);
        frames.iter().map(width).collect()
    }

    fn grows(steps: &[f32]) -> bool {
        steps.windows(2).all(|pair| pair[0] <= pair[1])
    }

    // Failure cases: the panel is there at once, it jumps when it is pressed again on its way, or it
    // stops short of the whole sheet.
    #[gpui::test]
    fn it_unfolds_from_the_icon_and_turns_round_where_it_is(cx: &mut TestAppContext) {
        let (_, view, cx) = panel(cx);
        let folded = cx.read(|cx| view.read(cx).outline());
        assert_eq!(folded.solid, 0.0);

        view.update(cx, |view, cx| view.unfold(cx));
        draw(cx);
        let out = widths(&frames(&view, 96, cx));
        assert!(grows(&out), "{out:?}");
        let far = *out.last().unwrap();
        assert!(far > 100.0 && far < f32::from(PANEL_WIDTH), "{out:?}");

        view.update(cx, |view, cx| view.closes(cx));
        draw(cx);
        let mut back = widths(&frames(&view, 48, cx));
        assert!(back[0] <= far && far - back[0] < 80.0, "{far} {back:?}");
        back.reverse();
        assert!(grows(&back), "{back:?}");

        view.update(cx, |view, cx| view.unfold(cx));
        draw(cx);
        let out = frames(&view, 400, cx);
        assert!(grows(&widths(&out)));
        let whole = out.last().unwrap().0;
        assert_eq!(whole.sheet.size.width, PANEL_WIDTH);
        assert_eq!((whole.solid, whole.content), (1.0, 1.0));
    }

    // Failure cases: an empty sheet stands there before its text comes, or the sheet closes over
    // text that can still be read.
    #[gpui::test]
    fn its_text_comes_early_and_goes_first(cx: &mut TestAppContext) {
        let (_, view, cx) = panel(cx);
        view.update(cx, |view, cx| view.unfold(cx));
        draw(cx);
        let out = frames(&view, 400, cx);
        assert!(out[5].0.content > 0.3, "{out:?}");

        view.update(cx, |view, cx| view.closes(cx));
        draw(cx);
        let whole = out.last().unwrap().0.sheet.size.height;
        let back = frames(&view, 260, cx);
        for (outline, _) in &back {
            assert!(
                outline.content < 0.1 || outline.sheet.size.height > whole * 0.8,
                "{back:?}"
            );
        }
        assert_eq!(back.last().unwrap().0.solid, 0.0);
    }

    // Failure case: someone who asked macOS for less motion still sees the panel move.
    #[gpui::test]
    fn with_less_motion_it_is_simply_there(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (state, view, cx) = panel(cx);
        view.update(cx, |view, cx| view.unfold(cx));
        draw(cx);
        let whole = cx.read(|cx| view.read(cx).outline());
        assert_eq!((whole.solid, whole.content), (1.0, 1.0));

        state.update(cx, |state, cx| {
            state.needs_you = waiting_requests(3);
            cx.notify();
        });
        draw(cx);
        let (outline, window) = cx.read(|cx| (view.read(cx).outline(), view.read(cx).fits()));
        assert!(window > whole.sheet.size.height);
        assert_eq!(outline.sheet.size.height, window);
    }

    // Failure cases: a new line makes the panel jump, or the window cuts the sheet on its way.
    #[gpui::test]
    fn it_grows_and_shrinks_with_its_lines_inside_its_window(cx: &mut TestAppContext) {
        let (state, view, cx) = panel(cx);
        view.update(cx, |view, cx| view.unfold(cx));
        draw(cx);
        let small = frames(&view, 400, cx).last().unwrap().0.sheet.size.height;

        let mut heights = vec![small];
        for count in [3, 0] {
            state.update(cx, |state, cx| {
                state.needs_you = waiting_requests(count);
                cx.notify();
            });
            draw(cx);
            let steps = frames(&view, 320, cx);
            for (outline, window) in &steps {
                assert!(outline.sheet.size.height <= *window, "{steps:?}");
            }
            let (end, window) = *steps.last().unwrap();
            let end = end.sheet.size.height;
            assert_eq!(end, window);
            let start = *heights.last().unwrap();
            let between = |height: Pixels| height > start.min(end) && height < start.max(end);
            assert!(
                steps
                    .iter()
                    .any(|(outline, _)| between(outline.sheet.size.height)),
                "{steps:?}"
            );
            heights.push(end);
        }
        assert!(heights[1] > small + LINE_HEIGHT * 3.0, "{heights:?}");
        assert_eq!(heights[2], small);
    }
}
