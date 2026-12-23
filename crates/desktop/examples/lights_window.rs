//! Throwaway: where the window buttons are in the app's real window, measured on a real screen. Never merged.
#[cfg(target_os = "macos")]
#[path = "../tests/support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use gpui::{
        App, AppContext as _, AsyncApp, Bounds, Styled as _, WindowBounds, WindowOptions, point,
        px, size,
    };
    use gpui_component::{Root, TitleBar};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::sel;
    use objc2::{
        AllocAnyThread as _, Encoding, MainThreadMarker, MainThreadOnly as _, RefEncode, msg_send,
    };
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSBitmapImageFileType, NSBitmapImageRep, NSEvent,
        NSEventModifierFlags, NSEventType, NSScreen, NSToolbar, NSWindow, NSWindowButton,
        NSWindowOcclusionState, NSWindowStyleMask, NSWindowToolbarStyle,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
    use rushdino_desktop::{
        app_menu,
        assets::RushAssets,
        client::ServerKind,
        fonts, macos_app,
        models::{AgentSummary, HealthResponse},
        shell::{RootShell, TRAFFIC_LIGHTS_ORIGIN},
        state::{ActiveServerInfo, AppState, NavSection, ServerStatus},
        theme,
    };

    use crate::my_space::MySpace;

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

    /// The app with one bot and nothing said yet, on a server that is not there.
    fn state(space: &MySpace) -> AppState {
        let mut state = AppState::new_idle();
        state.api = Some(space.api.clone());
        state.show_server_connect = false;
        state.active_server = Some(ActiveServerInfo {
            profile_id: Some("local".to_owned()),
            name: "This computer".to_owned(),
            kind: ServerKind::Local,
            api_url: None,
            from_env: false,
        });
        state.active_section = NavSection::Chat;
        let health = HealthResponse {
            status: "ok".to_owned(),
            version: Some("0.1.8".to_owned()),
            provider: Some("openai".to_owned()),
            chat_ready: Some(true),
            connection_required: Some(false),
            uptime_secs: Some(120),
            effective_profile_id: Some("default".to_owned()),
            runtime_unavailable_error: None,
            service: Some("rushdino".to_owned()),
            server_name: Some("Local".to_owned()),
            api_version: Some(2),
            min_client_api_version: Some(2),
            api_level: Some(rushdino_desktop::client::backend::DESKTOP_API_LEVEL),
        };
        state.health = Some(health.clone());
        state.server_status = ServerStatus::Ready(health);
        state.agents_loaded = true;
        state.messages_loaded = true;
        state.active_conversation_id = "conv".to_owned();
        state.active_bot_id = Some("main".to_owned());
        state.agents = vec![
            serde_json::from_value::<AgentSummary>(serde_json::json!({
                "id": "main", "name": "Dino", "slug": "dino", "description": "Main assistant", "isMain": true,
            }))
            .unwrap(),
        ];
        state.agents_version = 1;
        state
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
    /// The window takes clicks and keys as the key window does, while the user works elsewhere.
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

    /// Where the three buttons stand: left of the first, top and right of the last, in points.
    fn stand(window: &NSWindow) -> [f64; 3] {
        let at = |kind| {
            window.standardWindowButton(kind).map(|button| {
                let there = button.convertRect_toView(button.bounds(), None);
                let top = window.frame().size.height - there.origin.y - there.size.height;
                (there.origin.x, top, there.origin.x + there.size.width)
            })
        };
        let first = at(NSWindowButton::CloseButton).unwrap_or_default();
        let last = at(NSWindowButton::ZoomButton).unwrap_or_default();
        [first.0, first.1, last.2]
    }

    /// Watches the buttons for `ms` after something happened: every place they stood in.
    async fn watch(name: &str, window: &NSWindow, ms: u128, cx: &mut AsyncApp) {
        let began = std::time::Instant::now();
        let mut places: Vec<(u128, [f64; 3])> = Vec::new();
        while began.elapsed().as_millis() < ms {
            let now = stand(window);
            if places.last().is_none_or(|(_, last)| *last != now) {
                places.push((began.elapsed().as_millis(), now));
            }
            pause(cx, 4).await;
        }
        let steady = places.len() == 1 && places[0].1 == [17., 16., 77.];
        println!(
            "WATCH {name}: {} {places:?}",
            if steady { "steady" } else { "MOVED" }
        );
    }

    /// The dots as drawn, in points: left, top, right, bottom of each; and the first ink after
    /// them in the header row.
    fn measure(name: &str, file: &Path, wide: f64) {
        let image = image::open(file).unwrap().to_rgba8();
        let scale = f64::from(image.width()) / wide;
        let high = (60. * scale) as u32;
        let dot = |is: fn([i32; 3]) -> bool| {
            let mut found: Option<[u32; 4]> = None;
            for y in 0..high {
                for x in 0..(110. * scale) as u32 {
                    let p = image.get_pixel(x, y);
                    if is([p[0].into(), p[1].into(), p[2].into()]) {
                        let f = found.get_or_insert([x, y, x, y]);
                        *f = [f[0].min(x), f[1].min(y), f[2].max(x), f[3].max(y)];
                    }
                }
            }
            found.map(|f| {
                [f[0], f[1], f[2] + 1, f[3] + 1].map(|v| (f64::from(v) / scale * 10.).round() / 10.)
            })
        };
        let red = dot(|[r, g, b]| r > 200 && g < 140 && b < 140);
        let yellow = dot(|[r, g, b]| r > 200 && (150..215).contains(&g) && b < 110);
        let green = dot(|[r, g, b]| g > 150 && r < 130 && b < 130);
        println!("DOTS  {name}: red {red:?} yellow {yellow:?} green {green:?} at {scale}x");
        // What the header row draws past the buttons, by what differs from its ground.
        let ground = *image.get_pixel((88. * scale) as u32, (23. * scale) as u32);
        let mut ink: Option<[u32; 4]> = None;
        for y in (4. * scale) as u32..(42. * scale) as u32 {
            for x in (90. * scale) as u32..(116. * scale) as u32 {
                let p = image.get_pixel(x, y);
                if (0..3).any(|i| p[i].abs_diff(ground[i]) > 60) {
                    let f = ink.get_or_insert([x, y, x, y]);
                    *f = [f[0].min(x), f[1].min(y), f[2].max(x), f[3].max(y)];
                }
            }
        }
        let ink = ink.map(|f| {
            [f[0], f[1], f[2] + 1, f[3] + 1].map(|v| (f64::from(v) / scale * 10.).round() / 10.)
        });
        println!("INK   {name}: first mark after the buttons {ink:?}");
    }

    async fn pause(cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    pub fn run() {
        let out = PathBuf::from(std::env::args().nth(1).expect("a folder for the pictures"));
        std::fs::create_dir_all(&out).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(90));
            println!("FAIL  still running after 90 s");
            std::process::exit(2);
        });
        let space = Arc::new(MySpace::link());
        for (name, content) in [
            ("Kế hoạch.pptx", include_bytes!("office/deck.pptx") as &[u8]),
            ("Chiến lược.pptx", include_bytes!("office/chien-luoc.pptx")),
            ("Danh sách.docx", include_bytes!("office/danh-sach.docx")),
            ("Ngân sách.xlsx", include_bytes!("office/ngan-sach.xlsx")),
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
            let app_state = cx.new(|_| state(&space));
            // The app's own window, as in main.rs.
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(60.), px(60.)),
                    size(px(1280.), px(800.)),
                ))),
                window_min_size: Some(size(px(960.0), px(600.0))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(macos_app::APP_NAME.into()),
                    traffic_light_position: Some(TRAFFIC_LIGHTS_ORIGIN),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            let shown = app_state.clone();
            let handle: gpui::AnyWindowHandle = cx
                .open_window(options, |window, cx| {
                    rushdino_desktop::vibrancy::enable(window, cx);
                    let shell = cx.new(|cx| RootShell::new(shown, window, cx));
                    cx.new(|cx| {
                        Root::new(shell, window, cx)
                            .bg(gpui::transparent_black())
                            .font_weight(fonts::UI_BODY_WEIGHT)
                            .font_features(fonts::ui_font_features())
                    })
                })
                .unwrap()
                .into();
            cx.spawn(async move |cx| {
                pause(cx, 900).await;
                let mtm = MainThreadMarker::new().unwrap();
                let window = NSApplication::sharedApplication(mtm)
                    .windows()
                    .to_vec()
                    .into_iter()
                    .find(|window| window.isVisible())
                    .expect("the window is open");
                window.setLevel(3);
                window.setIgnoresMouseEvents(true);
                window.orderFrontRegardless();
                act_as_key(&window);
                pause(cx, 500).await;
                // How large macOS draws the buttons in windows of its own making.
                for (name, style) in [
                    ("title bar only", None),
                    ("toolbar, unified", Some(NSWindowToolbarStyle::Unified)),
                    (
                        "toolbar, compact",
                        Some(NSWindowToolbarStyle::UnifiedCompact),
                    ),
                    (
                        "toolbar, below the title",
                        Some(NSWindowToolbarStyle::Expanded),
                    ),
                ] {
                    let plain = unsafe {
                        NSWindow::initWithContentRect_styleMask_backing_defer(
                            NSWindow::alloc(mtm),
                            NSRect::new(NSPoint::new(80., 80.), NSSize::new(700., 400.)),
                            NSWindowStyleMask::Titled
                                | NSWindowStyleMask::Closable
                                | NSWindowStyleMask::Miniaturizable
                                | NSWindowStyleMask::Resizable
                                | NSWindowStyleMask::FullSizeContentView,
                            NSBackingStoreType::Buffered,
                            false,
                        )
                    };
                    unsafe { plain.setReleasedWhenClosed(false) };
                    plain.setTitle(&NSString::from_str("Measure"));
                    if let Some(style) = style {
                        let toolbar = NSToolbar::initWithIdentifier(
                            NSToolbar::alloc(mtm),
                            &NSString::from_str("measure"),
                        );
                        plain.setToolbar(Some(&toolbar));
                        plain.setToolbarStyle(style);
                    }
                    plain.setLevel(3);
                    plain.setIgnoresMouseEvents(true);
                    plain.orderFrontRegardless();
                    pause(cx, 500).await;
                    let button = plain
                        .standardWindowButton(NSWindowButton::CloseButton)
                        .unwrap();
                    let size = button.frame().size;
                    let layout = plain.contentLayoutRect();
                    println!(
                        "SYSTEM {name}: button {} x {}, stands {:?}, bar {} high",
                        size.width,
                        size.height,
                        stand(&plain),
                        plain.frame().size.height - layout.origin.y - layout.size.height,
                    );
                    shot(
                        &plain,
                        &out.join(format!("system-{}.png", name.replace([',', ' '], "-"))),
                    );
                    plain.close();
                }
                // The built-in Retina screen, when there is one.
                watch("shown", &window, 300, cx).await;
                let home = window.frame().origin;
                let retina = NSScreen::screens(mtm)
                    .to_vec()
                    .into_iter()
                    .find(|screen| screen.backingScaleFactor() > 1.);
                if let Some(screen) = retina {
                    let there = screen.visibleFrame();
                    window.setFrameOrigin(NSPoint::new(
                        there.origin.x + 40.,
                        there.origin.y + there.size.height - window.frame().size.height - 20.,
                    ));
                    watch("moved to the Retina screen", &window, 700, cx).await;
                }
                // Behind a full-screen app or on a sleeping screen, nothing draws there.
                let seen = |window: &NSWindow| {
                    window
                        .occlusionState()
                        .contains(NSWindowOcclusionState::Visible)
                };
                println!(
                    "INFO  on that screen the window can be seen: {}",
                    seen(&window)
                );
                if !seen(&window) {
                    window.setFrameOrigin(home);
                    watch("back on the first screen", &window, 700, cx).await;
                    println!("INFO  back there it can be seen: {}", seen(&window));
                }
                println!("INFO  the window is at {}x", window.backingScaleFactor());
                // macOS keeps a window's first click for bringing it forward.
                mouse(&window, NSEventType::LeftMouseDown, 700., 300., 1);
                mouse(&window, NSEventType::LeftMouseUp, 700., 300., 1);
                for kind in [
                    NSWindowButton::CloseButton,
                    NSWindowButton::MiniaturizeButton,
                    NSWindowButton::ZoomButton,
                ] {
                    if let Some(button) = window.standardWindowButton(kind) {
                        let _: () = unsafe { msg_send![&*button, setNeedsDisplay: true] };
                    }
                }
                watch("a click", &window, 400, cx).await;
                let look = |name: &str| {
                    let file = out.join(format!("{name}.png"));
                    shot(&window, &file);
                    measure(name, &file, window.frame().size.width);
                };
                look("1-home");
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| state.navigate(NavSection::Spaces, cx))
                });
                watch("My Space", &window, 1500, cx).await;
                look("1-space");
                for (at, file, name, turns) in [
                    (2, "Kế hoạch.pptx", "deck", 40),
                    (3, "Danh sách.docx", "lists", 0),
                    (4, "Ngân sách.xlsx", "budget", 0),
                ] {
                    cx.update(|cx| {
                        app_state.update(cx, |state, cx| state.open_file(MySpace::ID, file, cx))
                    });
                    watch(&format!("opening {name}"), &window, 3500, cx).await;
                    for _ in 0..turns {
                        wheel(&window, 700., 450., 0, -40);
                        pause(cx, 16).await;
                    }
                    pause(cx, 300).await;
                    look(&format!("{at}-{name}"));
                }
                for title in ["RushDino — One", "RushDino — Two", "RushDino"] {
                    handle
                        .update(cx, |_, window, _| window.set_window_title(title))
                        .unwrap();
                    watch(
                        &format!("the app sets the title {title:?}"),
                        &window,
                        500,
                        cx,
                    )
                    .await;
                }
                let mut frame = window.frame();
                frame.size.width -= 140.;
                window.setFrame_display(frame, true);
                watch("a narrower window", &window, 400, cx).await;
                frame.size.width += 140.;
                window.setFrame_display(frame, true);
                watch("a wider window", &window, 400, cx).await;
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| {
                        state.set_appearance(theme::AppearancePreference::Dark, None, cx);
                        cx.notify();
                    })
                });
                watch("dark", &window, 800, cx).await;
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| {
                        state.open_file(MySpace::ID, "Chiến lược.pptx", cx)
                    })
                });
                watch("opening another while dark", &window, 3500, cx).await;
                look("5-strategy-dark");
                for name in [
                    "NSWindowDidResignKeyNotification",
                    "NSWindowDidBecomeKeyNotification",
                ] {
                    let name = NSString::from_str(name);
                    let object: &AnyObject = window.as_ref();
                    unsafe {
                        let center: Retained<AnyObject> =
                            msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
                        let _: () =
                            msg_send![&*center, postNotificationName: &*name, object: object];
                    }
                    watch(&format!("{name}"), &window, 400, cx).await;
                }
                println!("DONE");
                std::process::exit(0);
            })
            .detach();
        });
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    my_space::in_own_home(native::run);
}
