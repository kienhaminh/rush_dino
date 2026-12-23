//! Throwaway check of Office files shown by Quick Look in the app's own window, on a real screen. Never merged.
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
    use rushdino_desktop::{
        app_menu,
        assets::RushAssets,
        fonts,
        models::spaces::FileKind,
        state::AppState,
        theme,
        views::file_page::{FilePage, snapshot},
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
    }

    fn picture(file: &Path) -> image::RgbaImage {
        image::open(file).unwrap().to_rgba8()
    }

    /// The share of the page under the header that is not as it was.
    fn changed(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
        if a.dimensions() != b.dimensions() {
            return 1.;
        }
        let top = a.height() * 8 / 100;
        let (mut all, mut other) = (0_u32, 0_u32);
        for y in (top..a.height()).step_by(3) {
            for x in (0..a.width()).step_by(3) {
                let (p, q) = (a.get_pixel(x, y), b.get_pixel(x, y));
                all += 1;
                other += u32::from((0..3).any(|i| p[i].abs_diff(q[i]) > 24));
            }
        }
        f64::from(other) / f64::from(all)
    }

    fn memory(of: &str) -> u64 {
        let out = std::process::Command::new("ps")
            .args(["-axo", "rss=,comm="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| line.contains(of))
            .filter_map(|line| line.trim().split(' ').next()?.parse::<u64>().ok())
            .sum::<u64>()
            / 1024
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

    /// Holds the open file, as the app's window does.
    struct Host {
        page: Option<Entity<FilePage>>,
    }
    impl gpui::Render for Host {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{ParentElement as _, Styled as _, prelude::FluentBuilder as _};
            gpui::div()
                .size_full()
                .when_some(self.page.clone(), |all, page| all.child(page))
        }
    }

    struct Run {
        host: Entity<Host>,
        state: Entity<AppState>,
        handle: gpui::AnyWindowHandle,
        space: Arc<MySpace>,
        window: Retained<NSWindow>,
        out: PathBuf,
        failed: usize,
        shots: usize,
        began: std::time::SystemTime,
    }
    struct Closed;
    impl gpui::Global for Closed {}

    async fn pause(cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    impl Run {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{}  {what}", if ok { "PASS" } else { "FAIL" });
            self.failed += usize::from(!ok);
        }
        fn shot(&mut self, name: &str) -> image::RgbaImage {
            self.shots += 1;
            let file = self.out.join(format!("{:02}-{name}.png", self.shots));
            shot(&self.window, &file);
            println!("SHOT  {}", file.display());
            picture(&file)
        }
        fn look(&self) -> image::RgbaImage {
            let file = std::env::temp_dir().join(format!("office-look-{}.png", std::process::id()));
            shot(&self.window, &file);
            picture(&file)
        }
        /// Waits until the page stops changing, and says how long that took.
        async fn still(&self, limit: u64, cx: &mut AsyncApp) -> (image::RgbaImage, Vec<String>) {
            let began = Instant::now();
            let mut last = self.look();
            let (mut at, mut steps) = (Instant::now(), Vec::new());
            loop {
                pause(cx, 120).await;
                let now = self.look();
                let part = changed(&last, &now);
                if part > 0.002 {
                    steps.push(format!(
                        "{} ms: {:.1}%",
                        began.elapsed().as_millis(),
                        part * 100.
                    ));
                    at = Instant::now();
                }
                last = now;
                let quiet = at.elapsed().as_millis() as u64;
                if (quiet > 2500 && !steps.is_empty()) || began.elapsed().as_millis() as u64 > limit
                {
                    return (last, steps);
                }
            }
        }
        async fn open(&mut self, path: &'static str, cx: &mut AsyncApp) {
            let (host, state) = (self.host.clone(), self.state.clone());
            self.handle
                .update(cx, |_, window, cx| {
                    let kind = FileKind::from_name(path);
                    let page = snapshot::page(&state, (MySpace::ID, path), kind, window, cx);
                    // As My Space does when it opens a file.
                    window.focus(&gpui::Focusable::focus_handle(page.read(cx), cx), cx);
                    host.update(cx, |host, cx| {
                        host.page = Some(page);
                        cx.notify();
                    });
                })
                .unwrap();
        }
        async fn shut(&mut self, cx: &mut AsyncApp) {
            let host = self.host.clone();
            cx.update(|cx| {
                host.update(cx, |host, cx| {
                    host.page = None;
                    cx.notify();
                })
            });
            pause(cx, 400).await;
        }
        async fn wheel(&self, by: i32, times: usize, cx: &mut AsyncApp) {
            for _ in 0..times {
                wheel(&self.window, 700., 450., 0, by);
                pause(cx, 16).await;
            }
            pause(cx, 500).await;
        }
        async fn click(&self, (x, y): (f64, f64), cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, x, y, 0);
            pause(cx, 60).await;
            mouse(&self.window, NSEventType::LeftMouseDown, x, y, 1);
            mouse(&self.window, NSEventType::LeftMouseUp, x, y, 1);
            pause(cx, 500).await;
        }

        async fn chat(&self, open: bool, cx: &mut AsyncApp) {
            let state = self.state.clone();
            cx.update(|cx| {
                state.update(cx, |state, cx| {
                    state.file_panel = open;
                    cx.notify();
                })
            });
            pause(cx, 1200).await;
        }
        async fn look_of(&self, look: theme::AppearancePreference, cx: &mut AsyncApp) {
            let state = self.state.clone();
            cx.update(|cx| {
                state.update(cx, |state, cx| {
                    state.set_appearance(look, None, cx);
                    cx.notify();
                })
            });
            pause(cx, 900).await;
        }

        async fn everything(&mut self, cx: &mut AsyncApp) {
            // macOS keeps a window's first click for bringing it forward.
            self.click((640., 400.), cx).await;
            let empty = self.look();

            self.open("Kế hoạch.pptx", cx).await;
            let (deck, steps) = self.still(20_000, cx).await;
            println!("INFO  the presentation came in: {steps:?}");
            self.shot("deck");
            self.check("a presentation shows", changed(&empty, &deck) > 0.01);

            // Keys while the page has the focus, before any click in the file.
            key(&self.window, "\u{f703}", 124, false);
            key(&self.window, "\u{f703}", 124, false);
            pause(cx, 700).await;
            let third = self.shot("deck-two-keys-on");
            self.check(
                "arrow keys go through the slides",
                changed(&deck, &third) > 0.01,
            );

            // The file changes on disk, as when it is saved in PowerPoint.
            std::fs::write(
                self.space.root.join("Kế hoạch.pptx"),
                include_bytes!("office/deck2.pptx"),
            )
            .unwrap();
            pause(cx, 4000).await;
            let again = self.shot("deck-saved-again");
            self.check(
                "a file saved again stays on its slide",
                changed(&third, &again) < 0.004 && changed(&deck, &again) > 0.01,
            );
            self.wheel(60, 60, cx).await;
            let newer = self.shot("deck-saved-again-top");
            self.check(
                "and shows its new text",
                (0.0005..0.2).contains(&changed(&deck, &newer)),
            );
            self.wheel(-40, 60, cx).await;
            self.shot("deck-chart");

            self.chat(true, cx).await;
            self.shot("deck-with-chat");
            self.chat(false, cx).await;
            let before = self.look();
            self.click((WIDE - 28., 26.), cx).await;
            let menu = self.shot("deck-menu-over-it");
            self.check(
                "the menu lies over the file",
                changed(&before, &menu) > 0.001,
            );
            key(&self.window, "\u{1b}", 53, false);
            pause(cx, 300).await;
            // The dock's plus: the last but one of its tools.
            let before = self.look();
            key(&self.window, "=", 24, true);
            key(&self.window, "=", 24, true);
            pause(cx, 500).await;
            let zoomed = self.shot("deck-zoomed");
            self.check("⌘= zooms the slides", changed(&before, &zoomed) > 0.01);
            key(&self.window, "0", 29, true);
            self.look_of(theme::AppearancePreference::Dark, cx).await;
            self.shot("deck-dark");

            // Written by a script, with notes Quick Look stumbles over.
            self.open("Chiến lược.pptx", cx).await;
            let (_, steps) = self.still(20_000, cx).await;
            println!("INFO  the presentation with notes came in: {steps:?}");
            let notes = self.shot("deck-notes-dark");
            self.check(
                "a presentation with notes shows",
                changed(&empty, &notes) > 0.01,
            );
            self.click((640., 300.), cx).await;
            key(&self.window, "\u{f703}", 124, false);
            pause(cx, 700).await;
            self.shot("deck-notes-second");

            self.open("Biên bản.docx", cx).await;
            let (letter, steps) = self.still(20_000, cx).await;
            println!("INFO  the letter came in: {steps:?}");
            self.shot("letter-dark");
            self.wheel(-60, 20, cx).await;
            let further = self.shot("letter-scrolled");
            self.check(
                "the wheel goes through a letter",
                changed(&letter, &further) > 0.02,
            );
            self.look_of(theme::AppearancePreference::Light, cx).await;
            for (file, name) in [
                ("Hợp đồng.docx", "contract"),
                ("Aptos.docx", "aptos"),
                ("Ghi chú.rtf", "rich-text"),
                ("Danh sách.docx", "lists"),
                ("Hợp đồng cũ.doc", "old-word"),
                ("Hợp đồng.rtf", "long-rich-text"),
                ("Biên bản.odt", "open-document"),
                ("Chiến lược cũ.ppt", "old-deck"),
                ("Ngân sách cũ.xls", "old-budget"),
            ] {
                self.open(file, cx).await;
                let (now, steps) = self.still(20_000, cx).await;
                println!("INFO  {file} came in: {steps:?}");
                self.shot(name);
                if name == "contract" || name == "lists" {
                    self.wheel(-60, 12, cx).await;
                    self.shot(&format!("{name}-further"));
                }
                self.check(&format!("{file} shows"), changed(&empty, &now) > 0.008);
            }

            self.open("Chi phí.xlsx", cx).await;
            let (sheet, steps) = self.still(20_000, cx).await;
            println!("INFO  the spreadsheet came in: {steps:?}");
            self.shot("sheet-with-notice");
            self.check("a spreadsheet shows", changed(&empty, &sheet) > 0.02);
            self.open("Ngân sách.xlsx", cx).await;
            let (budget, _) = self.still(20_000, cx).await;
            self.shot("budget");
            // Tabs of the dock: the second sheet, about the middle of the row.
            self.click((590., HIGH - 36.), cx).await;
            pause(cx, 900).await;
            let wide = self.shot("budget-second-sheet");
            self.check(
                "a click on a tab shows its sheet",
                changed(&budget, &wide) > 0.03,
            );
            self.click((690., HIGH - 36.), cx).await;
            pause(cx, 900).await;
            self.shot("budget-third-sheet");

            // Another program is told of nobody who opens a letter with a picture on the web.
            let heard = std::net::TcpListener::bind("127.0.0.1:48123").unwrap();
            heard.set_nonblocking(true).unwrap();
            self.open("Có ảnh trên mạng.docx", cx).await;
            self.still(15_000, cx).await;
            self.shot("letter-with-web-picture");
            self.check("nothing on the web is told", heard.accept().is_err());

            // One that is not whole says so, and shows once it is.
            let half = &include_bytes!("office/deck.pptx")[..20_000];
            std::fs::write(self.space.root.join("Dở dang.pptx"), half).unwrap();
            self.open("Dở dang.pptx", cx).await;
            pause(cx, 1500).await;
            let broken = self.shot("half-written");
            std::fs::write(
                self.space.root.join("Dở dang.pptx"),
                include_bytes!("office/deck.pptx"),
            )
            .unwrap();
            let (whole, steps) = self.still(20_000, cx).await;
            println!("INFO  once whole it came in: {steps:?}");
            self.shot("half-written-now-whole");
            self.check(
                "a file still being written shows once it is whole",
                changed(&broken, &whole) > 0.01,
            );

            // Files that close give back what they took.
            self.shut(cx).await;
            let before = (memory("office_window"), memory("WebKit"));
            for _ in 0..8 {
                self.open("Kế hoạch.pptx", cx).await;
                pause(cx, 900).await;
                self.shut(cx).await;
            }
            pause(cx, 1500).await;
            println!(
                "INFO  the app and all WebKit helpers (MB): {before:?}, after 8 more openings {:?}",
                (memory("office_window"), memory("WebKit"))
            );
            let left = std::fs::read_dir(std::env::temp_dir())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| {
                    // Those of this run: one before it may have been stopped with a file open.
                    entry
                        .metadata()
                        .and_then(|folder| folder.modified())
                        .is_ok_and(|made| made > self.began)
                })
                .filter(|entry| {
                    std::fs::read_dir(entry.path()).is_ok_and(|mut inside| {
                        inside.any(|entry| {
                            entry.is_ok_and(|entry| {
                                entry.path().extension().is_some_and(|e| e == "qlpreview")
                            })
                        })
                    })
                })
                .count();
            self.check("no pages are left in the temporary folder", left == 0);

            self.open("Biên bản.docx", cx).await;
            pause(cx, 1500).await;
            self.click((640., 400.), cx).await;
            key(&self.window, "w", 13, true);
            pause(cx, 400).await;
            let closed = cx.update(|cx| cx.try_global::<Closed>().is_some());
            self.check("⌘W reaches the app from inside the file", closed);
        }
    }

    pub fn run() {
        let out = PathBuf::from(std::env::args().nth(1).expect("a folder for the pictures"));
        std::fs::create_dir_all(&out).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(300));
            println!("FAIL  still running after 300 s");
            std::process::exit(2);
        });
        let space = Arc::new(MySpace::link());
        for (name, content) in [
            (
                "Kế hoạch.pptx",
                include_bytes!("office/deck.pptx").as_slice(),
            ),
            ("Biên bản.docx", include_bytes!("office/letter.docx")),
            ("Chiến lược.pptx", include_bytes!("office/chien-luoc.pptx")),
            ("Hợp đồng.docx", include_bytes!("office/hop-dong.docx")),
            ("Aptos.docx", include_bytes!("office/aptos.docx")),
            ("Ghi chú.rtf", include_bytes!("office/ghi-chu.rtf")),
            ("Danh sách.docx", include_bytes!("office/danh-sach.docx")),
            ("Hợp đồng cũ.doc", include_bytes!("office/old/hop-dong.doc")),
            ("Hợp đồng.rtf", include_bytes!("office/old/hop-dong.rtf")),
            ("Biên bản.odt", include_bytes!("office/old/letter.odt")),
            (
                "Chiến lược cũ.ppt",
                include_bytes!("office/old/chien-luoc.ppt"),
            ),
            (
                "Ngân sách cũ.xls",
                include_bytes!("office/old/ngan-sach.xls"),
            ),
            ("Ngân sách.xlsx", include_bytes!("office/ngan-sach.xlsx")),
            ("Chi phí.xlsx", include_bytes!("office/costs.xlsx")),
            (
                "Có ảnh trên mạng.docx",
                include_bytes!("office/tracked.docx"),
            ),
        ] {
            std::fs::write(space.root.join(name), content).unwrap();
        }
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
            let host = cx.new(|_| Host { page: None });
            let shown = host.clone();
            let handle = cx
                .open_window(options, |window, cx| {
                    cx.new(|cx| gpui_component::Root::new(shown, window, cx))
                })
                .unwrap()
                .into();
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
                    host,
                    state,
                    handle,
                    space,
                    window,
                    out,
                    failed: 0,
                    shots: 0,
                    began: std::time::SystemTime::now(),
                };
                run.everything(cx).await;
                println!("DONE  {} failed", run.failed);
                // As ⌘Q does, with a file open.
                std::mem::forget(run);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    my_space::in_own_home(native::run);
}
