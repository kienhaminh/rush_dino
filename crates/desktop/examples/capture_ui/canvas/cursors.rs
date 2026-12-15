//! Collaboration snapshot in the native Canvas window.
use super::super::{LARGE, apply_base_fixture, settle};
use gpui::{AnyWindowHandle, AppContext as _, Entity, VisualTestAppContext, px, size};
use gpui_component::Root;
use rushdino_desktop::{state::AppState, theme::AppearancePreference};
use serde_json::json;
use std::{path::Path, sync::Arc};

pub(super) const SCENE: &str = "file_canvas_cursors";

/// A canvas window with bots at work on it: one moving a button (its box outlined), one typing
/// in a price, Dino talking to a teammate (its tag kept clear of the mover's), one that just
/// finished, and one running a command, waiting along the top on the bare board.
pub(super) fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    path: &Path,
) {
    use rushdino_desktop::models::canvas::cursors::{
        ChangeVerb, CursorAction, CursorBoard, CursorStep, FileCursor, FrameChange,
    };
    use rushdino_desktop::models::canvas::{
        CanvasDetail, CanvasFrame, CanvasPage, CanvasState, FrameContent, FrameDrawing, FrameImage,
        FrameKind, Layer, frame_key, parse_frame,
    };
    use rushdino_desktop::models::spaces::{FileDetail, FolderSpace};
    use rushdino_desktop::views::file_window::snapshot as file_window_snapshot;

    const SPACE: &str = "space-landing";
    const CANVAS: &str = "Landing.canvas";
    let hero = draw_frame(&[
        Shape::Rect("Background", 0, 0, 1280, 800, [247, 245, 240]),
        Shape::Rect("Nav", 0, 0, 1280, 72, [255, 255, 255]),
        Shape::Rect("Logo", 48, 22, 120, 28, [31, 36, 48]),
        Shape::Text("Ship in a day", 96, 300, 520, 64, [31, 36, 48]),
        Shape::Text(
            "Your bots design, build and test while you sleep.",
            96,
            360,
            600,
            24,
            [107, 113, 128],
        ),
        Shape::Rect("Sign up button", 96, 420, 240, 64, [47, 107, 255]),
        Shape::Rect("Preview", 720, 160, 464, 480, [220, 228, 247]),
    ]);
    let pricing = draw_frame(&[
        Shape::Rect("Background", 0, 0, 1280, 800, [255, 255, 255]),
        Shape::Text("Pricing", 96, 140, 260, 48, [31, 36, 48]),
        Shape::Rect("Free plan", 96, 220, 336, 440, [241, 242, 245]),
        Shape::Rect("Pro plan", 472, 220, 336, 440, [232, 238, 255]),
        Shape::Text("$29 / month", 504, 320, 220, 40, [31, 36, 48]),
        Shape::Rect("Team plan", 848, 220, 336, 440, [241, 242, 245]),
    ]);
    let frame = |file: &str, name: &str, content: &str| CanvasFrame {
        path: format!("{CANVAS}/Home/{file}"),
        page: "Home".to_owned(),
        name: name.to_owned(),
        kind: FrameKind::Svg,
        bytes: content.len() as u64,
        modified_at: Some("2026-12-07T09:00:00Z".to_owned()),
    };
    let frames = [
        frame("Hero.svg", "Hero", &hero.0),
        frame("Pricing.svg", "Pricing", &pricing.0),
    ];
    let mut canvas = CanvasState {
        detail: Some(CanvasDetail {
            path: CANVAS.to_owned(),
            pages: vec![
                CanvasPage {
                    folder: "Home".to_owned(),
                    name: "Home".to_owned(),
                    frames: frames.to_vec(),
                },
                CanvasPage {
                    folder: "Checkout".to_owned(),
                    name: "Checkout".to_owned(),
                    frames: Vec::new(),
                },
            ],
        }),
        ..CanvasState::default()
    };
    fn layer_id(layers: &[Layer], name: &str) -> Option<String> {
        layers.iter().find_map(|l| {
            if l.name == name {
                Some(l.id.clone())
            } else {
                layer_id(&l.children, name)
            }
        })
    }
    let mut layer_ids = Vec::new();
    for (frame, (content, png)) in frames.iter().zip([hero, pricing]) {
        let parsed = parse_frame(&content, FrameKind::Svg);
        let id = |name: &str| layer_id(&parsed.layers, name);
        layer_ids.push((id("Sign up button"), id("$29 / month")));
        let key = frame_key(frame);
        canvas
            .frames
            .insert(key.clone(), FrameContent::Ready { content, parsed });
        canvas.images.insert(
            key,
            FrameImage::Ready(FrameDrawing::Bitmap(Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png,
            )))),
        );
    }
    let step = |seq: u64,
                action: CursorAction,
                tool: &str,
                path: Option<&str>,
                to: Option<&str>,
                running: bool| CursorStep {
        seq,
        action,
        tool: tool.to_owned(),
        path: path.map(str::to_owned),
        to: to.map(str::to_owned),
        running,
    };
    let (hero_path, pricing_path) = (frames[0].path.as_str(), frames[1].path.as_str());
    let edit_hero = step(14, CursorAction::Edit, "edit", Some(hero_path), None, true);
    let edit_price = step(
        13,
        CursorAction::Edit,
        "edit",
        Some(pricing_path),
        None,
        true,
    );
    let viewed_hero = step(9, CursorAction::View, "read", Some(hero_path), None, false);
    let viewed_pricing = step(
        7,
        CursorAction::View,
        "read",
        Some(pricing_path),
        None,
        false,
    );
    let cursor = |bot: &str, active: bool, doing: &CursorStep, at: &CursorStep| FileCursor {
        bot_id: bot.to_owned(),
        active,
        doing: Some(doing.clone()),
        at: Some(at.clone()),
    };
    let now = std::time::Instant::now();
    let mut cursors = CursorBoard::default();
    cursors.apply(
        vec![
            cursor("builder", true, &edit_hero, &edit_hero),
            cursor("architect", true, &edit_price, &edit_price),
            cursor(
                "main",
                true,
                &step(
                    15,
                    CursorAction::Message,
                    "message_agent",
                    None,
                    Some("builder"),
                    true,
                ),
                &viewed_hero,
            ),
            cursor("reviewer", false, &viewed_pricing, &viewed_pricing),
            // Works on nothing in this canvas: waits along the top, on the board itself.
            FileCursor {
                bot_id: "build-lead".to_owned(),
                active: true,
                doing: Some(step(
                    16,
                    CursorAction::Run,
                    "enqueue_local_render",
                    None,
                    None,
                    true,
                )),
                at: None,
            },
        ],
        now,
    );
    cursors.note_change(
        hero_path,
        FrameChange {
            layer: layer_ids[0].0.clone(),
            verb: ChangeVerb::Moving,
        },
        now,
    );
    cursors.note_change(
        pricing_path,
        FrameChange {
            layer: layer_ids[1].1.clone(),
            verb: ChangeVerb::Typing,
        },
        now,
    );

    let detail: FileDetail = serde_json::from_value(json!({
        "file": { "id": "file-1", "spaceId": SPACE, "path": CANVAS, "kind": "canvas", "conversationId": "space-file-1" },
        "teamMessages": [
            { "id": "t1", "from_agent": "main", "to_agent": "architect", "kind": "request", "state": "done",
              "content": "Anh muốn trang chủ gọn hơn, nút đăng ký nổi bật hơn. Architect xem lại bố cục và giá nhé.", "created_at": "2026-12-07T09:01:00Z" },
            { "id": "t2", "from_agent": "architect", "to_agent": "main", "kind": "reply", "state": "done",
              "content": "Nút Sign up nên nằm ngay dưới tiêu đề. Em sửa giá gói Pro thành $29 / month.", "created_at": "2026-12-07T09:02:00Z" },
            { "id": "t3", "from_agent": "main", "to_agent": "builder", "kind": "request", "state": "open",
              "content": "Builder chuyển nút Sign up lên dưới tiêu đề Hero, giữ màu xanh.", "created_at": "2026-12-07T09:03:00Z" }
        ]
    }))
    .expect("file detail fixture");

    cx.update(|app| {
        app_state.update(app, |s, cx| {
            apply_base_fixture(s);
            s.spaces.list = vec![FolderSpace {
                id: SPACE.to_owned(),
                name: "Landing".to_owned(),
                path: "/Users/demo/RushDino/Landing".to_owned(),
                managed: false,
                created_at: String::new(),
                updated_at: String::new(),
            }];
            s.set_appearance(pref, None, cx);
            cx.notify();
        });
    });
    let window: AnyWindowHandle = cx
        .open_offscreen_window(size(px(LARGE.0), px(LARGE.1)), |window, app| {
            let view = file_window_snapshot::canvas_window(
                app_state.clone(),
                (SPACE, CANVAS),
                detail,
                canvas,
                cursors,
                window,
                app,
            );
            app.new(|cx| Root::new(view, window, cx))
        })
        .expect("open offscreen canvas window")
        .into();
    settle(cx);
    let image = cx
        .capture_screenshot(window)
        .expect("Metal offscreen capture_screenshot");
    image.save(path).expect("save screenshot png");
    println!("captured {}", path.display());
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("close offscreen window");
    cx.update(|app| app_state.update(app, |s, _| s.spaces.list.clear()));
    cx.run_until_parked();
}

/// One shape of a fixture frame: a named box, or a text line (its box sits above its baseline).
enum Shape {
    Rect(&'static str, u32, u32, u32, u32, [u8; 3]),
    Text(&'static str, u32, u32, u32, u32, [u8; 3]),
}

/// A 1280 × 800 frame's SVG and a PNG of it, text drawn as bars, so the fixture needs no
/// WebKit drawing.
fn draw_frame(shapes: &[Shape]) -> (String, Vec<u8>) {
    let (width, height) = (1280u32, 800u32);
    let mut svg =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">"#);
    let mut png = image::RgbaImage::from_pixel(width, height, image::Rgba([255, 255, 255, 255]));
    for shape in shapes {
        let (x, y, w, h, [r, g, b]) = match *shape {
            Shape::Rect(name, x, y, w, h, color) => {
                svg.push_str(&format!(
                    r#"<rect data-name="{name}" x="{x}" y="{y}" width="{w}" height="{h}" fill="rgb({},{},{})"/>"#,
                    color[0], color[1], color[2]
                ));
                (x, y, w, h, color)
            }
            Shape::Text(text, x, baseline, w, h, color) => {
                svg.push_str(&format!(
                    r#"<text x="{x}" y="{baseline}" font-size="{h}">{text}</text>"#
                ));
                (x, baseline.saturating_sub(h), w, h, color)
            }
        };
        for py in y..(y + h).min(height) {
            for px in x..(x + w).min(width) {
                png.put_pixel(px, py, image::Rgba([r, g, b, 255]));
            }
        }
    }
    svg.push_str("</svg>");
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(png)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode fixture frame");
    (svg, bytes)
}
