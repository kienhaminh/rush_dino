//! Throwaway check of a canvas whose frames run in the app's own window, on a real screen. Never merged.
#[cfg(target_os = "macos")]
#[path = "../tests/support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::{
        App, AppContext as _, AsyncApp, Bounds, Entity, WindowBounds, WindowOptions, point, px,
        size,
    };
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::sel;
    use objc2::{AllocAnyThread as _, Encoding, MainThreadMarker, RefEncode, msg_send};
    use objc2_app_kit::{
        NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags,
        NSEventType, NSScreen, NSView, NSWindow,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
    use objc2_web_kit::WKWebView;
    use rushdino_desktop::{
        app_menu,
        assets::RushAssets,
        fonts,
        models::spaces::FileKind,
        state::AppState,
        theme,
        views::file_page::{
            FilePage,
            snapshot::{self, Board},
        },
    };

    use crate::my_space::MySpace;

    const WIDE: f64 = 1280.;
    const HIGH: f64 = 800.;

    #[repr(C)]
    struct Image([u8; 0]);
    // SAFETY: how Objective-C names a CGImageRef.
    unsafe impl RefEncode for Image {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCreateImage(at: NSRect, list: u32, window: u32, how: u32) -> *mut Image;
    }

    /// The window as the screen shows it, web view included.
    fn shot(window: &NSWindow, file: &Path) {
        let nowhere = NSRect::new(
            NSPoint::new(f64::INFINITY, f64::INFINITY),
            NSSize::new(0., 0.),
        );
        // This window only (1 << 3), without its shadow (1 << 0).
        let image =
            unsafe { CGWindowListCreateImage(nowhere, 1 << 3, window.windowNumber() as u32, 1) };
        if image.is_null() {
            println!("FAIL  no picture of the window for {}", file.display());
            return;
        }
        let rep: Allocated<NSBitmapImageRep> = NSBitmapImageRep::alloc();
        let rep: Retained<NSBitmapImageRep> = unsafe { msg_send![rep, initWithCGImage: image] };
        let png = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        };
        std::fs::write(file, png.expect("a PNG").to_vec()).unwrap();
        println!("SHOT  {}", file.display());
    }

    thread_local! { static HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
    fn held() -> NSEventModifierFlags {
        NSEventModifierFlags(HELD.get())
    }

    #[repr(C)]
    struct Cg([u8; 0]);
    // SAFETY: how Objective-C names a CGEventRef.
    unsafe impl RefEncode for Cg {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(
            source: *const u8,
            unit: u32,
            count: u32,
            a: i32,
            b: i32,
            c: i32,
        ) -> *mut Cg;
        fn CGEventCreate(source: *const u8) -> *mut Cg;
        fn CGEventSetType(event: *mut Cg, kind: u32);
        fn CGEventSetFlags(event: *mut Cg, flags: u64);
        fn CGEventSetLocation(event: *mut Cg, at: NSPoint);
        fn CGEventSetIntegerValueField(event: *mut Cg, field: u32, value: i64);
        fn CGEventSetDoubleValueField(event: *mut Cg, field: u32, value: f64);
    }
    /// Sends a made-up trackpad event. It has no window, so its place on screen is its place there.
    fn send(window: &NSWindow, event: *mut Cg, x: f64, y: f64) {
        let mtm = MainThreadMarker::new().unwrap();
        let screen = NSScreen::screens(mtm)
            .firstObject()
            .unwrap()
            .frame()
            .size
            .height;
        let height = window.contentView().unwrap().frame().size.height;
        unsafe { CGEventSetFlags(event, 0) };
        unsafe { CGEventSetLocation(event, NSPoint::new(x, screen - (height - y))) };
        let event: Option<Retained<NSEvent>> =
            unsafe { msg_send![objc2::class!(NSEvent), eventWithCGEvent: event] };
        if let Some(event) = event {
            window.sendEvent(&event);
        }
    }
    fn wheel(window: &NSWindow, x: f64, y: f64, dx: i32, dy: i32) {
        send(
            window,
            unsafe { CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 2, dy, dx, 0) },
            x,
            y,
        );
    }
    /// A pinch, from the undocumented fields AppKit reads. 1 begins, 2 moves, 4 ends.
    fn pinch(window: &NSWindow, x: f64, y: f64, by: f64, phase: i64) {
        let event = unsafe { CGEventCreate(std::ptr::null()) };
        unsafe {
            CGEventSetType(event, 29);
            CGEventSetIntegerValueField(event, 110, 8);
            CGEventSetDoubleValueField(event, 113, by);
            CGEventSetIntegerValueField(event, 132, phase);
        }
        send(window, event, x, y);
    }
    extern "C-unwind" fn yes(_: *const AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    /// The window takes clicks and keys as the key window does, while the user works elsewhere.
    fn act_as_key(window: &NSWindow) {
        let object: &AnyObject = window.as_ref();
        let app = objc2::class!(NSApplication);
        let same: extern "C-unwind" fn(*const AnyObject, Sel) -> Bool = yes;
        for (class, name) in [
            (object.class(), sel!(isKeyWindow)),
            (object.class(), sel!(isMainWindow)),
            (app, sel!(isActive)),
        ] {
            unsafe {
                let class = std::ptr::from_ref::<AnyClass>(class).cast_mut();
                objc2::ffi::class_replaceMethod(
                    class,
                    name,
                    std::mem::transmute::<
                        extern "C-unwind" fn(*const AnyObject, Sel) -> Bool,
                        unsafe extern "C-unwind" fn(),
                    >(same),
                    c"B@:".as_ptr(),
                );
            }
        }
        let name = NSString::from_str("NSWindowDidBecomeKeyNotification");
        unsafe {
            let center: Retained<AnyObject> =
                msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![&*center, postNotificationName: &*name, object: object];
        }
    }
    fn web_view(view: &NSView) -> Option<Retained<NSView>> {
        view.subviews().iter().find_map(|sub| {
            if sub.downcast_ref::<WKWebView>().is_some() {
                Some(sub)
            } else {
                web_view(&sub)
            }
        })
    }

    fn mouse(window: &NSWindow, kind: NSEventType, x: f64, y: f64, clicks: isize) {
        let height = window.contentView().unwrap().frame().size.height;
        let pressure = f32::from(u8::from(kind == NSEventType::LeftMouseDown));
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, NSPoint::new(x, height - y), held(), 0., window.windowNumber(), None, 0, clicks, pressure,
        );
        if let Some(event) = event {
            window.sendEvent(&event);
        }
    }

    fn key(window: &NSWindow, chars: &str, code: u16, command: bool) {
        let flags = if command {
            NSEventModifierFlags::Command
        } else {
            NSEventModifierFlags::empty()
        };
        let chars = NSString::from_str(chars);
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind, NSPoint::new(0., 0.), flags, 0., window.windowNumber(), None, &chars, &chars, false, code,
            );
            let Some(event) = event else { continue };
            // Command keys go to key equivalents first, as the app itself sends them.
            if command && kind == NSEventType::KeyDown && window.performKeyEquivalent(&event) {
                println!("INFO  ⌘{chars} was taken as a key equivalent");
                continue;
            }
            window.sendEvent(&event);
        }
    }

    struct Run {
        page: Entity<FilePage>,
        space: Arc<MySpace>,
        window: Retained<NSWindow>,
        out: PathBuf,
        failed: usize,
        shots: usize,
    }
    struct Closed;
    impl gpui::Global for Closed {}

    async fn pause(cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    const LOGIN: (f64, f64) = (0., 0.);
    const LOGIN_FILE: &str = "App.canvas/Home/Đăng nhập.html";

    impl Run {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{}  {what}", if ok { "PASS" } else { "FAIL" });
            self.failed += usize::from(!ok);
        }
        fn shot(&mut self, name: &str) {
            self.shots += 1;
            let file = self.out.join(format!("{:02}-{name}.png", self.shots));
            shot(&self.window, &file);
        }
        fn now(&self, cx: &mut AsyncApp) -> Board {
            let page = self.page.clone();
            cx.update(|cx| snapshot::board(&page, cx))
                .unwrap_or_else(|why| panic!("frames do not run: {why}"))
        }
        /// Where a point of the login frame is in the window.
        fn spot(&self, at: (f64, f64), x: f64, y: f64, cx: &mut AsyncApp) -> (f64, f64) {
            let [vx, vy, z] = self.now(cx).view;
            let content = self.window.contentView().unwrap();
            let web = web_view(&content).expect("the web view");
            let area = web.convertRect_toView(web.bounds(), None);
            let top = content.frame().size.height - area.origin.y - area.size.height;
            (
                area.origin.x + vx + (at.0 + x) * z,
                top + vy + (at.1 + y) * z,
            )
        }
        /// A tool of the dock, by how far it is from the middle.
        fn dock(&self, from_middle: f64, _cx: &mut AsyncApp) -> (f64, f64) {
            let content = self.window.contentView().unwrap();
            let web = web_view(&content).expect("the web view");
            let area = web.convertRect_toView(web.bounds(), None);
            let bottom = content.frame().size.height - area.origin.y;
            (
                area.origin.x + area.size.width / 2. + from_middle,
                bottom - 36.,
            )
        }
        async fn click(&self, (x, y): (f64, f64), clicks: isize, cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, x, y, 0);
            pause(cx, 60).await;
            for n in 1..=clicks {
                mouse(&self.window, NSEventType::LeftMouseDown, x, y, n);
                mouse(&self.window, NSEventType::LeftMouseUp, x, y, n);
            }
            pause(cx, 350).await;
        }
        async fn drag(&self, from: (f64, f64), to: (f64, f64), cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, from.0, from.1, 0);
            pause(cx, 60).await;
            mouse(&self.window, NSEventType::LeftMouseDown, from.0, from.1, 1);
            for step in 1..=8 {
                let part = f64::from(step) / 8.;
                mouse(
                    &self.window,
                    NSEventType::LeftMouseDragged,
                    from.0 + (to.0 - from.0) * part,
                    from.1 + (to.1 - from.1) * part,
                    1,
                );
                pause(cx, 20).await;
            }
            pause(cx, 60).await;
        }
        async fn drop_at(&self, at: (f64, f64), cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::LeftMouseUp, at.0, at.1, 1);
            pause(cx, 350).await;
        }
        async fn until(
            &mut self,
            what: &str,
            done: impl Fn(&Board, &MySpace) -> bool,
            cx: &mut AsyncApp,
        ) {
            let began = Instant::now();
            loop {
                let now = self.now(cx);
                if done(&now, &self.space) {
                    let ms = began.elapsed().as_millis();
                    return self.check(&format!("{what} ({ms} ms)"), true);
                }
                if began.elapsed() > Duration::from_secs(8) {
                    println!(
                        "INFO  view {:?} picked {:?} {:?} error {:?} problems {:?}",
                        now.view, now.frames, now.place, now.error, now.problems
                    );
                    println!(
                        "INFO  file: {}",
                        self.space
                            .read(LOGIN_FILE)
                            .lines()
                            .filter(|l| l.contains("<h1") || l.contains("id=\"card\""))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    );
                    return self.check(what, false);
                }
                pause(cx, 30).await;
            }
        }
        fn type_text(&self, text: &str) {
            for c in text.chars() {
                key(&self.window, &c.to_string(), 0, false);
            }
        }

        async fn everything(&mut self, cx: &mut AsyncApp) {
            let has = |text: &'static str| {
                move |now: &Board, _: &MySpace| now.problems.iter().any(|p| p.contains(text))
            };
            let file = |text: &'static str| {
                move |_: &Board, space: &MySpace| space.read(LOGIN_FILE).contains(text)
            };
            self.until(
                "the login frame runs in its own screen",
                has("ran 390x844"),
                cx,
            )
            .await;
            self.until(
                "the dashboard runs in its own screen",
                has("ran 1440x900"),
                cx,
            )
            .await;
            pause(cx, 900).await;
            self.shot("board");
            let nothing = self.now(cx).frames.is_empty();
            self.check("a canvas opens with nothing picked", nothing);

            // Two fingers pan, a pinch zooms at the pointer.
            let before = self.now(cx).view;
            wheel(&self.window, 700., 400., 0, -60);
            pause(cx, 300).await;
            let after = self.now(cx).view;
            println!("INFO  wheel: {before:?} -> {after:?}");
            self.check(
                "the wheel pans the board",
                (after[1] - before[1]).abs() > 5. && after[2] == before[2],
            );
            pinch(&self.window, 700., 400., 0., 1);
            for _ in 0..5 {
                pinch(&self.window, 700., 400., 0.12, 2);
                pause(cx, 20).await;
            }
            pinch(&self.window, 700., 400., 0., 4);
            pause(cx, 300).await;
            let zoomed = self.now(cx).view;
            println!("INFO  pinch: {after:?} -> {zoomed:?}");
            self.check("a pinch zooms", zoomed[2] > after[2] * 1.2);
            cx.update(|cx| snapshot::on_board(&self.page, "board.zoom({ fit: true })", cx));
            pause(cx, 300).await;

            // macOS keeps a window's first click for bringing it forward.
            let empty = self.spot(LOGIN, -30., -30., cx);
            self.click(empty, 1, cx).await;

            // A click picks the frame, the next one the element under it.
            let title = self.spot(LOGIN, 100., 140., cx);
            self.click(title, 1, cx).await;
            self.until(
                "a click picks the frame",
                |now, _| {
                    now.frames == [LOGIN_FILE]
                        && now.place.as_deref().is_some_and(|p| !p.starts_with('<'))
                },
                cx,
            )
            .await;
            pause(cx, 500).await;
            self.shot("frame");
            let title = self.spot(LOGIN, 100., 140., cx);
            self.click(title, 1, cx).await;
            self.until(
                "the next one picks the heading",
                |now, _| now.place.as_deref().is_some_and(|p| p.starts_with("<h1>")),
                cx,
            )
            .await;
            println!("INFO  the bots are told: {:?}", self.now(cx).place);
            pause(cx, 500).await;
            self.shot("element");

            // Colors from the side, drags on the board, text in place: all of it into the file.
            cx.update(|cx| snapshot::commit_field(&self.page, "Color", "#5b5bd6", cx));
            self.until("a color goes into the file", file("color: #5b5bd6"), cx)
                .await;
            let card = self.spot(LOGIN, 195., 330., cx);
            self.click(card, 1, cx).await;
            self.until(
                "the card is picked",
                |now, _| now.place.as_deref().is_some_and(|p| p.starts_with("<div>")),
                cx,
            )
            .await;
            let (from, to) = (
                self.spot(LOGIN, 195., 330., cx),
                self.spot(LOGIN, 195., 430., cx),
            );
            self.drag(from, to, cx).await;
            self.shot("dragging");
            self.drop_at(to, cx).await;
            self.until(
                "a dragged element's place goes into the file",
                |_, space| {
                    space
                        .read(LOGIN_FILE)
                        .lines()
                        .any(|l| l.contains("id=\"card\"") && l.contains("top: 3"))
                },
                cx,
            )
            .await;
            println!(
                "INFO  {:?}",
                self.space
                    .read(LOGIN_FILE)
                    .lines()
                    .find(|l| l.contains("id=\"card\""))
            );
            key(&self.window, "z", 6, true);
            self.until(
                "⌘Z in the board puts it back",
                |_, space| !space.read(LOGIN_FILE).contains("top: 3"),
                cx,
            )
            .await;
            let title = self.spot(LOGIN, 100., 140., cx);
            self.click(title, 2, cx).await;
            pause(cx, 300).await;
            key(&self.window, "a", 0, true);
            self.type_text("Chao Kien");
            pause(cx, 200).await;
            self.shot("writing");
            key(&self.window, "\u{1b}", 53, false);
            self.until(
                "text written in place goes into the file",
                file("Chao Kien</h1>"),
                cx,
            )
            .await;
            self.shot("written");

            // Frames move by their name, snap, and come back.
            let from = self.spot((1500., 0.), 700., 450., cx);
            key(&self.window, "\u{1b}", 53, false);
            key(&self.window, "\u{1b}", 53, false);
            pause(cx, 200).await;
            let to = self.spot((1500., 0.), 700., 520., cx);
            self.drag(from, to, cx).await;
            self.shot("moving-a-frame");
            self.drop_at(to, cx).await;
            self.until(
                "a moved frame's place goes into canvas.json",
                |_, space| {
                    !space
                        .read("App.canvas/canvas.json")
                        .contains("\"x\": 1500,\n      \"y\": 0,")
                },
                cx,
            )
            .await;
            println!(
                "INFO  canvas.json: {}",
                self.space
                    .read("App.canvas/canvas.json")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            key(&self.window, "z", 6, true);
            pause(cx, 500).await;

            // Trying the frames: the pointer is theirs until esc.
            cx.update(|cx| snapshot::on_board(&self.page, "board.zoom({ fit: true })", cx));
            pause(cx, 300).await;
            let button = self.spot(LOGIN, 195., 640., cx);
            self.click(button, 1, cx).await;
            self.check(
                "a click while editing does not press the frame's button",
                !has("pressed")(&self.now(cx), &self.space),
            );
            let play = self.dock(41., cx);
            self.click(play, 1, cx).await;
            let button = self.spot(LOGIN, 195., 640., cx);
            self.click(button, 1, cx).await;
            self.until("trying it presses the button", has("pressed 1"), cx)
                .await;
            self.shot("trying");
            key(&self.window, "\u{1b}", 53, false);
            pause(cx, 300).await;
            let button = self.spot(LOGIN, 195., 640., cx);
            self.click(button, 1, cx).await;
            self.check(
                "esc brings the editor back",
                !has("pressed 2")(&self.now(cx), &self.space),
            );

            // Bots at work.
            let page = self.page.clone();
            cx.update(|cx| snapshot::cursors(&page, bots(), cx));
            pause(cx, 700).await;
            let text = self
                .space
                .read(LOGIN_FILE)
                .replace(">Đăng nhập</button>", ">Vào ứng dụng</button>");
            std::fs::write(self.space.root.join(LOGIN_FILE), text).unwrap();
            pause(cx, 3200).await;
            self.shot("bots");
            wheel(&self.window, 700., 400., 0, -40);
            pause(cx, 500).await;
            self.shot("bots-after-a-pan");

            // A copy, then gone again.
            key(&self.window, "\u{1b}", 53, false);
            let title = self.spot(LOGIN, 200., 750., cx);
            self.click(title, 1, cx).await;
            key(&self.window, "d", 2, true);
            self.until(
                "⌘D copies the frame",
                |_, space| space.root.join("App.canvas/Home/Đăng nhập 2.html").exists(),
                cx,
            )
            .await;
            pause(cx, 1200).await;
            self.shot("copied");
            key(&self.window, "\u{7f}", 51, false);
            self.until(
                "⌫ takes it away",
                |_, space| !space.root.join("App.canvas/Home/Đăng nhập 2.html").exists(),
                cx,
            )
            .await;
            println!("INFO  problems now: {:?}", self.now(cx).problems);
            key(&self.window, "w", 13, true);
            pause(cx, 300).await;
            let closed = cx.update(|cx| cx.has_global::<Closed>());
            self.check("⌘W closes the file from the board", closed);
        }
    }

    fn bots() -> rushdino_desktop::models::cursors::CursorBoard {
        use rushdino_desktop::models::cursors::{
            CursorAction, CursorBoard, CursorStep, FileCursor,
        };
        let step = |seq, action, path: Option<&str>| CursorStep {
            seq,
            action,
            tool: "space".into(),
            path: path.map(str::to_owned),
            to: None,
            running: true,
            failed: false,
        };
        let cursor = |bot: &str, step: CursorStep, area: Option<&str>| FileCursor {
            bot_id: bot.into(),
            active: true,
            doing: Some(step.clone()),
            at: Some(step),
            area: area.map(str::to_owned),
        };
        let mut board = CursorBoard::default();
        board.apply(
            vec![
                cursor(
                    "builder",
                    step(4, CursorAction::Edit, Some(LOGIN_FILE)),
                    Some("Đăng nhập"),
                ),
                cursor(
                    "architect",
                    step(
                        5,
                        CursorAction::View,
                        Some("App.canvas/Home/Tổng quan.html"),
                    ),
                    None,
                ),
            ],
            Instant::now(),
        );
        board
    }

    fn login() -> &'static str {
        r##"<!doctype html>
<html lang="vi">
<meta charset="utf-8">
<style>
* { box-sizing: border-box }
body { margin: 0; height: 100vh; position: relative; font: 16px/1.5 -apple-system, sans-serif; background: linear-gradient(#eef0ff, #fff 60%); color: #1c1d22 }
h1 { position: absolute; left: 32px; top: 120px; width: 326px; margin: 0; font-size: 34px; line-height: 44px }
.card { position: absolute; left: 32px; top: 260px; width: 326px; height: 140px; border-radius: 20px; background: #fff; box-shadow: 0 8px 30px #1c1d2214 }
button { position: absolute; left: 32px; top: 612px; width: 326px; height: 56px; border: 0; border-radius: 16px; background: #5b5bd6; color: #fff; font: inherit; font-weight: 600 }
</style>
<h1>Chào bạn</h1>
<div class="card" id="card"></div>
<button>Đăng nhập</button>
<script>
const say = (text) => setTimeout(() => { throw new Error(text) });
let times = 0;
document.querySelector("button").onclick = () => say("pressed " + ++times);
onload = () => say(`ran ${innerWidth}x${innerHeight}`);
</script>
"##
    }

    fn overview() -> &'static str {
        r##"<!doctype html>
<html lang="vi"><meta charset="utf-8">
<style>
body { margin: 0; font: 18px/1.5 -apple-system, sans-serif; background: #f5f5f8; color: #1c1d22 }
main { padding: 56px } h1 { font-size: 40px; margin: 0 0 32px }
.row { display: flex; gap: 24px } .row div { flex: 1; padding: 28px; border-radius: 20px; background: #fff } b { display: block; font-size: 34px }
.bars { display: flex; align-items: end; gap: 20px; height: 420px; margin-top: 24px; padding: 28px; border-radius: 20px; background: #fff }
.bars i { flex: 1; border-radius: 10px; background: #5b5bd6; animation: up 1.2s ease-out both } @keyframes up { from { height: 0 } }
</style>
<main><h1>Tổng quan</h1>
<div class="row"><div>Doanh thu<b>1,24 tỷ</b></div><div>Đơn hàng<b>3.812</b></div><div>Khách mới<b>640</b></div></div>
<div class="bars"><i style="height:40%"></i><i style="height:62%"></i><i style="height:55%"></i><i style="height:80%"></i><i style="height:71%"></i><i style="height:94%"></i></div></main>
<script>onload = () => setTimeout(() => { throw new Error(`ran ${innerWidth}x${innerHeight}`) })</script></html>
"##
    }

    pub fn run() {
        let out = PathBuf::from(std::env::args().nth(1).expect("a folder for the pictures"));
        std::fs::create_dir_all(&out).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(120));
            println!("FAIL  still running after 120 s");
            std::process::exit(2);
        });
        let space = Arc::new(MySpace::link());
        let canvas = space.root.join("App.canvas/Home");
        std::fs::create_dir_all(&canvas).unwrap();
        std::fs::write(canvas.join("Đăng nhập.html"), login()).unwrap();
        std::fs::write(canvas.join("Tổng quan.html"), overview()).unwrap();
        std::fs::write(canvas.join("Logo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="360" height="360" viewBox="0 0 120 120"><rect width="120" height="120" rx="28" fill="#5b5bd6"/><circle cx="60" cy="60" r="28" fill="#fff"/></svg>"##).unwrap();
        std::fs::write(
            space.root.join("App.canvas/canvas.json"),
            r#"{
  "frames": {
    "Home/Đăng nhập.html": { "x": 0, "y": 0, "w": 390, "h": 844 },
    "Home/Logo.svg": { "x": 760, "y": 0 },
    "Home/Tổng quan.html": {
      "x": 1500,
      "y": 0,
      "w": 1440,
      "h": 900
    }
  }
}
"#,
        )
        .unwrap();
        let app = gpui_platform::application().with_assets(RushAssets);
        app.run(move |cx: &mut App| {
            fonts::register_fonts(cx).unwrap();
            gpui_component::init(cx);
            markdown_editor::init(cx);
            theme::init_theme(cx);
            cx.bind_keys(app_menu::key_bindings());
            cx.on_action(|_: &app_menu::CloseWindow, cx| cx.set_global(Closed));
            let api = space.api.clone();
            let state = cx.new(|_| {
                let mut state = AppState::new_idle();
                state.api = Some(api);
                state
            });
            let bounds = Bounds::new(
                point(px(60.), px(60.)),
                size(px(WIDE as f32), px(HIGH as f32)),
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mut opened = None;
            cx.open_window(options, |window, cx| {
                let place = (MySpace::ID, "App.canvas");
                let page = snapshot::page(&state, place, FileKind::Canvas, window, cx);
                opened = Some(page.clone());
                cx.new(|cx| gpui_component::Root::new(page, window, cx))
            })
            .unwrap();
            let page = opened.unwrap();
            cx.spawn(async move |cx| {
                pause(cx, 600).await;
                let mtm = MainThreadMarker::new().unwrap();
                let window = NSApplication::sharedApplication(mtm)
                    .windows()
                    .to_vec()
                    .into_iter()
                    .find(|window| window.isVisible())
                    .expect("the window is open");
                // Above the user's own windows, and out of the way of their pointer.
                window.setLevel(3);
                window.setIgnoresMouseEvents(true);
                window.orderFrontRegardless();
                act_as_key(&window);
                let mut run = Run {
                    page,
                    space,
                    window,
                    out,
                    failed: 0,
                    shots: 0,
                };
                run.everything(cx).await;
                println!("DONE  {} failed", run.failed);
                std::process::exit(i32::from(run.failed > 0));
            })
            .detach();
        });
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    my_space::in_own_home(native::run);
}
