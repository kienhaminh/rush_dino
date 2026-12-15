//! Native Canvas workspace fixture and interaction checks.
use super::super::{apply_base_fixture, settle};
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px, size,
};
use gpui_component::Root;
use rushdino_desktop::{
    models::{
        canvas::{
            CanvasDetail, CanvasFrame, CanvasPage, CanvasState, FrameContent, FrameDrawing,
            FrameImage, FrameKind, frame_key, parse_frame,
        },
        canvas_cursors::CursorBoard,
        spaces::{FileDetail, FolderSpace},
    },
    state::AppState,
    theme::AppearancePreference,
    views::file_window::{FileWindow, snapshot as file_window_snapshot},
};
use serde_json::json;
use std::{cell::RefCell, path::Path, rc::Rc, sync::Arc};

pub(super) const SCENE: &str = "file_canvas_workspace";
const SPACE: &str = "space-canvas";
const PATH: &str = "Launch.canvas";

// This SVG is loaded through the same renderer as a real canvas frame.
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="800" viewBox="0 0 1280 800">
<defs><clipPath id="artwork-bounds"><rect x="760" y="180" width="452" height="492"/></clipPath></defs>
<rect id="background" data-name="Background" x="0" y="0" width="1280" height="800" fill="#f6f3eb"/>
<text id="wordmark" x="68" y="74" font-family="Georgia,serif" font-size="32" fill="#172923">north / studio</text>
<text id="navigation" x="874" y="70" font-family="Arial,sans-serif" font-size="19" fill="#43544a">WORK     APPROACH     ABOUT</text>
<rect id="rule" x="68" y="104" width="1144" height="2" fill="#a8b2a7"/>
<text id="eyebrow" x="68" y="206" font-family="Arial,sans-serif" font-size="18" fill="#65786b">INDEPENDENT CREATIVE PRACTICE  /  2026</text>
<text id="headline-one" x="68" y="302" font-family="Georgia,serif" font-size="76" fill="#172923">Make space</text>
<text id="headline-two" x="68" y="392" font-family="Georgia,serif" font-size="76" fill="#172923">for good ideas.</text>
<text id="description" x="70" y="463" font-family="Arial,sans-serif" font-size="23" fill="#52665a">Thoughtful identities and digital places</text>
<text id="description-two" x="70" y="498" font-family="Arial,sans-serif" font-size="23" fill="#52665a">for a more considered world.</text>
<rect id="cta" data-name="Get started" x="68" y="555" width="220" height="62" rx="4" fill="#245942"/>
<text id="cta-label" x="99" y="594" font-family="Arial,sans-serif" font-size="19" fill="#ffffff">Start a project  →</text>
<rect id="art-background" data-name="Artwork" x="760" y="180" width="452" height="492" fill="#d9dfcc"/>
<ellipse id="sun" data-name="Sun" cx="986" cy="360" rx="133" ry="133" fill="#d09e67"/>
<rect id="horizon" data-name="Horizon" x="760" y="470" width="452" height="202" fill="#466f5a"/>
<ellipse id="hill" data-name="Hill" clip-path="url(#artwork-bounds)" cx="969" cy="674" rx="210" ry="155" fill="#263f33"/>
<text id="caption" x="762" y="720" font-family="Arial,sans-serif" font-size="16" fill="#52665a">A QUIETER WAY TO STAND OUT  /  01</text>
<path id="detail-curve" d="M 944 340 C 959 315, 1007 315, 1022 340 L 1008 347" fill="none" stroke="#172923" stroke-width="2"/>
<text id="detail-text" x="972" y="348" font-family="Arial,sans-serif" font-size="9" fill="#172923">studio</text>
</svg>"##;

pub(super) fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
) -> Vec<String> {
    let mut files = Vec::new();
    for (width, height, suffix, save) in [
        (860.0, 520.0, "_small", true),
        (1039.0, 620.0, "_1039", false),
        (1040.0, 620.0, "_1040", true),
        (1099.0, 700.0, "_1099", false),
        (1100.0, 700.0, "_1100", true),
        (1280.0, 800.0, "_1280", false),
        (1240.0, 820.0, "", true),
    ] {
        let path = if width == 1040.0 {
            "A very long campaign direction and editorial exploration.canvas"
        } else {
            PATH
        };
        let space_name = if width == 1040.0 {
            "A remarkably long creative workspace name"
        } else {
            "Launch"
        };
        // Keep enough real layers to overflow even at compact row heights.
        let svg = if width == 860.0 {
            SVG.replace(
                "</svg>",
                r##"<path id="divider" d="M 68 744 H 1212" stroke="#a8b2a7"/>
<text id="footer" x="68" y="774" font-family="Arial" font-size="14">Launch Studio</text>
<text id="page-number" x="1180" y="774" font-family="Arial" font-size="14">01</text></svg>"##,
            )
        } else {
            SVG.to_owned()
        };
        let frame = CanvasFrame {
            path: format!("{path}/Home/Hero.svg"),
            page: "Home".into(),
            name: "Hero".into(),
            kind: FrameKind::Svg,
            bytes: svg.len() as u64,
            modified_at: Some("2026-12-07T09:00:00Z".into()),
        };
        let key = frame_key(&frame);
        let mut canvas = CanvasState {
            selected_frame: Some(frame.path.clone()),
            detail: Some(CanvasDetail {
                path: path.into(),
                pages: vec![CanvasPage {
                    folder: "Home".into(),
                    name: "Home".into(),
                    frames: vec![frame],
                }],
            }),
            ..CanvasState::default()
        };
        canvas.frames.insert(
            key.clone(),
            FrameContent::Ready {
                parsed: parse_frame(&svg, FrameKind::Svg),
                content: svg.clone(),
            },
        );
        let detail: FileDetail = serde_json::from_value(json!({"file":{"id":"canvas-1", "spaceId":SPACE, "path":path, "kind":"canvas", "conversationId":"canvas-chat"}, "teamMessages":[{"id":"t1", "from_agent":"main", "to_agent":"builder", "kind":"request", "state":"done", "content":"Please make the call to action stand out.", "created_at":"2026-12-07T09:00:00Z"}]})).expect("canvas fixture");
        cx.update(|app| {
            app.set_reduce_motion(true);
            app_state.update(app, |state, cx| {
                apply_base_fixture(state);
                state.spaces.list = vec![FolderSpace {
                    id: SPACE.into(),
                    name: space_name.into(),
                    path: "/tmp/canvas-fixture".into(),
                    managed: false,
                    created_at: String::new(),
                    updated_at: String::new(),
                }];
                state.set_appearance(pref, None, cx);
                cx.notify();
            });
        });
        let saved_view: Rc<RefCell<Option<Entity<FileWindow>>>> = Rc::new(RefCell::new(None));
        let handle = saved_view.clone();
        let window: AnyWindowHandle = cx
            .open_offscreen_window(size(px(width), px(height)), |window, app| {
                let view = file_window_snapshot::canvas_window(
                    app_state.clone(),
                    (SPACE, path),
                    detail,
                    canvas,
                    CursorBoard::default(),
                    window,
                    app,
                );
                *handle.borrow_mut() = Some(view.clone());
                app.new(|cx| Root::new(view, window, cx))
            })
            .expect("open canvas window")
            .into();
        cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
            .expect("initial canvas frame");
        settle(cx);
        let view = saved_view.borrow().as_ref().expect("canvas view").clone();
        let state = |cx: &mut VisualTestAppContext| {
            cx.update(|app| file_window_snapshot::canvas_state(&view, app))
        };
        let panel = |cx: &mut VisualTestAppContext| {
            cx.update(|app| file_window_snapshot::canvas_panel(&view, app))
        };
        assert!(
            matches!(
                state(cx).images.get(&key),
                Some(FrameImage::Ready(FrameDrawing::Vector(_)))
            ),
            "SVG must load as native vector drawing, not a bitmap"
        );
        if save {
            let file = format!("{SCENE}_{mode}{suffix}.png");
            cx.capture_screenshot(window)
                .expect("capture canvas")
                .save(dir.join(&file))
                .expect("save canvas");
            println!("captured {}", dir.join(&file).display());
            files.push(file);
        }
        assert_eq!(
            panel(cx),
            if width >= 1040.0 {
                Some("Properties")
            } else {
                None
            }
        );
        let at = point(px(if width >= 1100.0 { 674.0 } else { 454.0 }), px(310.0));
        cx.simulate_mouse_move(window, at, None, Modifiers::default());
        cx.simulate_mouse_down(window, at, gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(window, at, gpui::MouseButton::Left, Modifiers::default());
        settle(cx);
        assert_eq!(
            state(cx).selected_layer.as_deref(),
            Some("12"),
            "canvas click selects the sun layer"
        );
        assert_eq!(
            svg_source(&state(cx)),
            svg,
            "clicking a layer must not move it"
        );
        if suffix.is_empty() && mode == "light" {
            let message = "Change only the selected layer’s fill to #ff5500. Keep everything else in the SVG unchanged.".to_owned();
            let request =
                cx.update(|app| file_window_snapshot::canvas_request(&view, message, app));
            let selection = request
                .selection
                .as_deref()
                .expect("selected layer context");
            assert!(
                selection.contains("Launch.canvas/Home/Hero.svg")
                    && selection.contains(r#"id="sun", outline 12"#),
                "request identifies the clicked SVG element: {selection}"
            );
        }
        if width < 1040.0 {
            click(cx, window, width - 56.0, 22.0);
        }
        assert_eq!(
            panel(cx),
            Some("Properties"),
            "properties panel is reachable"
        );
        assert_eq!(
            svg_source(&state(cx)),
            svg,
            "opening properties must not move the selected layer"
        );
        assert_board_bounds(cx, &view, width, height, 272.0);
        if save {
            let selected = format!("{SCENE}_selected_{mode}{suffix}.png");
            cx.capture_screenshot(window)
                .expect("capture selected canvas")
                .save(dir.join(&selected))
                .expect("save selected canvas");
            files.push(selected);
        }
        if suffix.is_empty() {
            // Exercise the toolbar and the viewport together: zoom anchors the selected sun,
            // while the small curve and text near its center remain visible at 800%.
            let bounds = cx.update(|app| file_window_snapshot::canvas_board_bounds(&view, app));
            let zoom_in = f32::from(bounds.origin.x + bounds.size.width) - 20.0;
            let zoom_out = zoom_in - 64.0;
            let scene = match state(cx).images.get(&key) {
                Some(FrameImage::Ready(FrameDrawing::Vector(scene))) => scene.clone(),
                _ => panic!("native vector scene is missing"),
            };
            for target in [2.0, 8.0] {
                while state(cx).zoom() < target {
                    let before = state(cx).zoom();
                    click(cx, window, zoom_in, 65.0);
                    assert!(
                        state(cx).zoom() > before,
                        "zoom-in must advance to {target}"
                    );
                }
                assert_eq!(state(cx).zoom(), target);
                assert_eq!(state(cx).selected_layer.as_deref(), Some("12"));
                assert_eq!(svg_source(&state(cx)), svg, "zoom does not edit the frame");
                assert!(
                    matches!(state(cx).images.get(&key),
                        Some(FrameImage::Ready(FrameDrawing::Vector(current))) if Arc::ptr_eq(&scene, current)),
                    "zoom must reuse the same compiled vector scene"
                );
                let name = format!("{SCENE}_zoom{}_{mode}.png", (target * 100.0) as u32);
                let screenshot = cx
                    .capture_screenshot(window)
                    .expect("capture zoomed canvas");
                if target == 8.0 {
                    // Each region is entirely inside the sun. Dark pixels in the first
                    // region come from the curved path, and in the second from the text.
                    // Scale coordinates to the screenshot's device-pixel dimensions.
                    for (label, (x0, y0, x1, y1)) in [
                        ("curve", (600, 100, 850, 160)),
                        ("text", (650, 275, 840, 335)),
                    ] {
                        let (width, height) = screenshot.dimensions();
                        let mut dark = 0;
                        for y in y0 * height / 820..y1 * height / 820 {
                            for x in x0 * width / 1240..x1 * width / 1240 {
                                let pixel = screenshot.get_pixel(x, y).0;
                                if pixel[0] < 50 && pixel[1] < 70 && pixel[2] < 60 {
                                    dark += 1;
                                }
                            }
                        }
                        assert!(
                            dark > 100,
                            "zoomed {label} must be visible in the native viewport; found {dark} dark pixels"
                        );
                    }
                }
                screenshot
                    .save(dir.join(&name))
                    .expect("save zoomed canvas");
                files.push(name);
            }
            while state(cx).zoom() > 0.4 {
                let before = state(cx).zoom();
                click(cx, window, zoom_out, 65.0);
                assert!(state(cx).zoom() < before, "zoom-out must advance");
            }
            assert_eq!(state(cx).zoom(), 0.4);
            assert_eq!(state(cx).selected_layer.as_deref(), Some("12"));
            let source = |cx: &mut VisualTestAppContext| {
                let canvas = state(cx);
                let frame = &canvas.page().expect("page").frames[0];
                match canvas.frames.get(&frame_key(frame)).expect("frame source") {
                    FrameContent::Ready { content, .. } => content.clone(),
                    _ => panic!("frame source not ready"),
                }
            };
            let original = source(cx);
            let original_shape = rushdino_desktop::models::canvas::edit::inspect(&original, "12")
                .expect("original sun");
            drag(cx, window, (727.0, 362.0), (739.0, 370.0));
            let resized = source(cx);
            let resized_shape = rushdino_desktop::models::canvas::edit::inspect(&resized, "12")
                .expect("resized sun");
            assert!(
                resized_shape.width > original_shape.width
                    && resized_shape.height > original_shape.height,
                "corner drag resizes the selected layer"
            );
            assert!(
                (resized_shape.x.unwrap() - original_shape.x.unwrap()).abs() < 0.01
                    && (resized_shape.y.unwrap() - original_shape.y.unwrap()).abs() < 0.01,
                "resize keeps the opposite corner fixed"
            );
            click(cx, window, 807.0, 65.0);
            assert_eq!(
                source(cx),
                original,
                "undo restores the SVG before resizing"
            );
            drag(cx, window, (674.0, 310.0), (686.0, 318.0));
            let moved = source(cx);
            let moved_shape =
                rushdino_desktop::models::canvas::edit::inspect(&moved, "12").expect("moved sun");
            assert!(
                moved_shape.x > original_shape.x && moved_shape.y > original_shape.y,
                "drag moves the selected layer"
            );
            click(cx, window, 807.0, 65.0);
            assert_eq!(
                source(cx),
                original,
                "undo restores the SVG before dragging"
            );
            click(cx, window, 1090.0, 136.0);
            cx.simulate_keystrokes(window, "cmd-a");
            cx.simulate_input(window, "900");
            cx.simulate_keystrokes(window, "enter");
            settle(cx);
            let edited = source(cx);
            assert!(
                edited.contains("id=\"sun\" data-name=\"Sun\" cx=\"1033\""),
                "changing X updates the selected ellipse in SVG: {edited}"
            );
            click(cx, window, 296.0, 65.0);
            let inserted = source(cx);
            assert_ne!(inserted, edited, "inserting a rectangle changes the SVG");
            assert_eq!(
                inserted.matches("<rect").count(),
                edited.matches("<rect").count() + 1,
                "one rectangle was inserted"
            );
            click(cx, window, 807.0, 65.0);
            assert_eq!(
                source(cx),
                edited,
                "undo restores the exact SVG before insertion"
            );
            click(cx, window, 835.0, 65.0);
            assert_eq!(source(cx), inserted, "redo restores the inserted rectangle");
        }
        let before_team = svg_source(&state(cx));
        click(cx, window, width - 24.0, 22.0);
        assert_eq!(
            panel(cx),
            Some("Team"),
            "team panel is reachable with a selected layer"
        );
        assert!(
            state(cx).selected_layer.is_some(),
            "switching panels keeps selection"
        );
        assert_eq!(
            svg_source(&state(cx)),
            before_team,
            "switching panels must not move the selected layer"
        );
        assert_board_bounds(cx, &view, width, height, 340.0);
        if save {
            let team = format!("{SCENE}_team_{mode}{suffix}.png");
            cx.capture_screenshot(window)
                .expect("capture canvas team")
                .save(dir.join(&team))
                .expect("save canvas team");
            files.push(team);
        }
        click(cx, window, width - 56.0, 22.0);
        assert_eq!(
            panel(cx),
            Some("Properties"),
            "Properties header button remains reachable"
        );
        click(cx, window, width - 24.0, 22.0);
        assert_eq!(
            panel(cx),
            Some("Team"),
            "Team header button remains reachable"
        );
        let board = cx.update(|app| file_window_snapshot::canvas_board_bounds(&view, app));
        let board_left: f32 = board.origin.x.into();
        let board_width: f32 = board.size.width.into();
        let zoom_before = state(cx).zoom();
        click(cx, window, board_left + board_width - 20.0, 65.0);
        assert!(
            state(cx).zoom() > zoom_before,
            "zoom in is reachable at {width} × {height}"
        );
        let before_layers = cx.update(|app| file_window_snapshot::canvas_board_bounds(&view, app));
        click(cx, window, board_left + 20.0, 65.0);
        let after_layers = cx.update(|app| file_window_snapshot::canvas_board_bounds(&view, app));
        assert_ne!(
            before_layers.origin.x, after_layers.origin.x,
            "layers control changes visible board origin at {width} × {height}"
        );
        assert!(
            f32::from(after_layers.size.width) >= 440.0,
            "board remains usable after toggling layers"
        );
        if width == 860.0 {
            assert!(
                f32::from(after_layers.origin.x) > 200.0,
                "layers list opens at the short viewport"
            );
            let before = cx
                .capture_screenshot(window)
                .expect("capture layers before scroll");
            cx.simulate_event(
                window,
                gpui::ScrollEvent {
                    position: point(px(100.0), px(400.0)),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-300.0))),
                    ..Default::default()
                },
            );
            settle(cx);
            let after = cx
                .capture_screenshot(window)
                .expect("capture layers after scroll");
            assert!(
                before.as_raw() != after.as_raw(),
                "layers can scroll in a 520px-tall window"
            );
        }
        println!("responsive {mode} {width}x{height}: properties, team, zoom, layers passed");
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("close canvas window");
        cx.run_until_parked();
    }
    files
}

fn svg_source(canvas: &CanvasState) -> String {
    let frame = &canvas.page().expect("page").frames[0];
    match canvas.frames.get(&frame_key(frame)).expect("frame source") {
        FrameContent::Ready { content, .. } => content.clone(),
        _ => panic!("frame source not ready"),
    }
}

fn assert_board_bounds(
    cx: &mut VisualTestAppContext,
    view: &Entity<FileWindow>,
    width: f32,
    height: f32,
    panel_width: f32,
) {
    let bounds = cx.update(|app| file_window_snapshot::canvas_board_bounds(view, app));
    let x: f32 = bounds.origin.x.into();
    let y: f32 = bounds.origin.y.into();
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    assert!(
        x >= 0.0 && (x + w - (width - panel_width)).abs() < 1.0,
        "board and panel must not overlap at {width} × {height}: {bounds:?}"
    );
    assert!(
        y >= 80.0 && (y + h - height).abs() < 1.0 && w >= 440.0,
        "toolbar and board remain within window at {width} × {height}: {bounds:?}"
    );
}

fn drag(cx: &mut VisualTestAppContext, window: AnyWindowHandle, from: (f32, f32), to: (f32, f32)) {
    let from = point(px(from.0), px(from.1));
    let to = point(px(to.0), px(to.1));
    cx.simulate_mouse_move(window, from, None, Modifiers::default());
    cx.simulate_mouse_down(window, from, gpui::MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        window,
        to,
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    cx.simulate_mouse_up(window, to, gpui::MouseButton::Left, Modifiers::default());
    settle(cx);
}

#[allow(dead_code)]
fn click(cx: &mut VisualTestAppContext, window: AnyWindowHandle, x: f32, y: f32) {
    let at = point(px(x), px(y));
    cx.simulate_mouse_move(window, at, None, Modifiers::default());
    cx.simulate_click(window, at, Modifiers::default());
    settle(cx);
}
