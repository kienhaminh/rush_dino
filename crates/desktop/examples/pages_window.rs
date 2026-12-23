//! Throwaway: a page with data in the app's own window, on a real screen. Never merged.
#[cfg(target_os = "macos")]
#[path = "../tests/support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gpui::{
        App, AppContext as _, AsyncApp, Bounds, Entity, Styled as _, WindowBounds, WindowOptions, point,
        px, size,
    };
    use gpui_component::{Root, TitleBar};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::sel;
    use objc2::{AllocAnyThread as _, Encoding, MainThreadMarker, RefEncode, msg_send};
    use objc2_app_kit::{
        NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags,
        NSEventType, NSWindow,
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
        web_page::{self, LookAt, PageSource},
    };
    use serde_json::{Value, json};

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

    fn mouse(window: &NSWindow, kind: NSEventType, x: f64, y: f64, clicks: isize) {
        let height = window.contentView().unwrap().frame().size.height;
        let pressure = f32::from(u8::from(kind == NSEventType::LeftMouseDown));
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, NSPoint::new(x, height - y), NSEventModifierFlags::empty(), 0., window.windowNumber(), None, 0, clicks, pressure,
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


    async fn pause(cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    type Asked = Arc<Mutex<Vec<Value>>>;

    /// The server's part: a mailbox, a click needed to send, and what the page tells the test.
    fn server(asked: Asked) -> String {
        use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
        async fn call(State(asked): State<Asked>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
            asked.lock().unwrap().push(body.clone());
            match body["tool"].as_str().unwrap() {
                "gmail__search_threads" => {
                    tokio::time::sleep(Duration::from_millis(900)).await;
                    let threads = json!({"threads": [
                        {"from": "Minh Anh", "subject": "Lịch họp thứ Năm"},
                        {"from": "Kế toán", "subject": "Hoá đơn tháng 12"},
                        {"from": "Lan", "subject": "Báo cáo tuần của nhóm mình"},
                    ]});
                    (StatusCode::OK, Json(json!({"result": threads.to_string()})))
                }
                "gmail__send_message" if body["act"].is_null() => (StatusCode::BAD_REQUEST, Json(json!({
                    "error": "validation error: gmail__send_message changes something, so it runs only right after a click in the page."
                }))),
                _ => (StatusCode::OK, Json(json!({"result": "{}"}))),
            }
        }
        async fn ask(State(asked): State<Asked>, Json(body): Json<Value>) -> Json<Value> {
            asked.lock().unwrap().push(body.clone());
            tokio::time::sleep(Duration::from_millis(700)).await;
            Json(json!({"answer": "Tuần này còn hai việc, gấp nhất là chốt số liệu quý 4."}))
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let app = Router::new()
                .route("/api/pages/call", post(call))
                .route("/api/pages/ask", post(ask))
                .with_state(asked);
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        url
    }

    struct Run {
        space: Arc<MySpace>,
        window: Retained<NSWindow>,
        asked: Asked,
        out: PathBuf,
        failed: usize,
    }

    const PAGE: &str = "Kế hoạch/Tuần này.html";
    const DATA: &str = "Kế hoạch/Tuần này.data.json";
    const CSV: &str = "Số liệu/doanh-thu.csv";

    impl Run {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{}  {what}", if ok { "PASS" } else { "FAIL" });
            self.failed += usize::from(!ok);
        }
        fn shot(&self, name: &str) {
            shot(&self.window, &self.out.join(format!("{name}.png")));
        }
        async fn click(&self, x: f64, y: f64, cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, x, y, 0);
            pause(cx, 60).await;
            mouse(&self.window, NSEventType::LeftMouseDown, x, y, 1);
            mouse(&self.window, NSEventType::LeftMouseUp, x, y, 1);
            pause(cx, 350).await;
        }
        fn asked(&self) -> Vec<Value> {
            self.asked.lock().unwrap().clone()
        }
        fn saw(&self, what: &str) -> bool {
            self.asked().iter().any(|one| {
                one["arguments"]["what"].as_str().is_some_and(|said| said.contains(what))
            })
        }
        async fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool, cx: &mut AsyncApp) {
            let began = Instant::now();
            while !ready(self) && began.elapsed() < Duration::from_secs(6) {
                pause(cx, 30).await;
            }
            let ms = began.elapsed().as_millis();
            self.check(&format!("{what} ({ms} ms)"), ready(self));
        }

        async fn everything(&mut self, state: Entity<AppState>, cx: &mut AsyncApp) {
            cx.update(|cx| state.update(cx, |state, cx| state.open_file(MySpace::ID, PAGE, cx)));
            self.until("the page has what was kept", |run| run.saw("tasks Chốt số liệu quý 4, Gọi cho khách mới"), cx).await;
            self.until("it reads the CSV of another folder", |run| run.saw("rows 4"), cx).await;
            self.until("a script alone sends nothing", |run| run.saw("alone: gmail__send_message changes something"), cx).await;
            pause(cx, 1500).await;
            self.shot("1-open");

            // macOS keeps a window's first click for bringing it forward.
            self.click(1230., TOP + 700., cx).await;
            // The places in the page: the header row is 44 high, the page starts below it.
            let list = |run: &Run| run.space.read(DATA);
            self.click(230., TOP + 284., cx).await;
            for (chars, code) in [("I", 34), ("n", 45), (" ", 49), ("t", 17), ("h", 4), ("u", 32)] {
                key(&self.window, chars, code, false);
            }
            pause(cx, 200).await;
            self.shot("2-typed");
            key(&self.window, "\r", 36, false);
            self.until("Enter adds a task and the file has it", |run| list(run).contains("\"title\": \"In thu\""), cx).await;
            self.click(74., TOP + 198., cx).await;
            self.until("a tick reaches the file", |run| list(run).contains("true"), cx).await;
            println!("INFO  the file: {}", list(self));

            let text = list(self).replace("In thu", "In thư mời");
            std::fs::write(self.space.root.join(DATA), text).unwrap();
            self.until("a bot's change shows at once", |run| run.saw("In thư mời"), cx).await;
            let rows = self.space.read(CSV) + "Th 12,142\n";
            std::fs::write(self.space.root.join(CSV), rows).unwrap();
            self.until("a new line in the CSV shows", |run| run.saw("rows 5"), cx).await;
            pause(cx, 1500).await;
            self.shot("3-changed");

            self.asked.lock().unwrap().clear();
            self.click(718., TOP + 536., cx).await;
            self.until("a click sends", |run| run.saw("said Đã gửi cho Lan."), cx).await;
            let sent = self.asked().into_iter().find(|one| one["tool"] == "gmail__send_message");
            println!("INFO  the server got: {}", sent.clone().unwrap_or_default());
            let act = sent.map(|sent| sent["act"].clone()).unwrap_or_default();
            self.check("the server hears what was clicked", act["control"] == "Gửi báo cáo cho Lan");
            self.check("and what stood there", act["around"].as_str().is_some_and(|t| t.contains("lan@congty.example")));
            self.shot("4-sent");
            self.click(879., TOP + 536., cx).await;
            self.until("the bot answers", |run| run.saw("said Tuần này còn hai việc"), cx).await;
            pause(cx, 200).await;
            self.shot("5-asked");

            let before = list(self);
            self.asked.lock().unwrap().clear();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let host = self.space.api.space_page_host(MySpace::ID, PAGE, runtime.handle().clone()).unwrap().for_bot();
            let look = runtime.spawn(web_page::look(PageSource::page(host), self.space.read(PAGE), LookAt::window(1200, 760, 0)));
            while !look.is_finished() {
                pause(cx, 50).await;
            }
            let seen = runtime.block_on(look).unwrap();
            if let Ok(seen) = &seen {
                println!("INFO  a bot's look: {:?}", seen.problems);
                std::fs::write(self.out.join("6-look.png"), &seen.picture).unwrap();
            }
            self.check("a bot looks at it", seen.is_ok_and(|seen| seen.problems.is_empty()));
            let read = self.asked().iter().any(|one| one["tool"] == "gmail__search_threads");
            self.check("the look reads the mail too", read);
            self.check("the look changed nothing", list(self) == before);

            let api = self.space.api.clone();
            runtime.block_on(api.rename_local_entry(MySpace::ID, PAGE, "Kế hoạch/Tuần 52.html")).unwrap();
            self.check("the data goes with the page's new name", self.space.read("Kế hoạch/Tuần 52.data.json") == before);
            runtime.shutdown_background();
        }
    }
    const TOP: f64 = 44.;

    pub fn run() {
        let out = PathBuf::from(std::env::args().nth(1).expect("a folder for the pictures"));
        std::fs::create_dir_all(&out).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(90));
            println!("FAIL  still running after 90 s");
            std::process::exit(2);
        });
        let asked = Asked::default();
        let space = Arc::new(MySpace::with_server(&server(asked.clone())));
        for (path, text) in [
            (PAGE, include_str!("tuan-nay.html")),
            (DATA, r#"{"tasks": [{"title": "Chốt số liệu quý 4", "done": false}, {"title": "Gọi cho khách mới", "done": false}]}"#),
            (CSV, "Tháng,Doanh thu\nTh 8,96\nTh 9,104\nTh 10,121\nTh 11,118\n"),
        ] {
            let file = space.root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let app = gpui_platform::application().with_assets(RushAssets);
        app.run(move |cx: &mut App| {
            fonts::register_fonts(cx).unwrap();
            gpui_component::init(cx);
            markdown_editor::init(cx);
            theme::init_theme(cx);
            cx.bind_keys(app_menu::key_bindings());
            let app_state = cx.new(|_| state(&space));
            app_state.update(cx, |state, cx| state.start_space_events(cx));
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
            let _: gpui::AnyWindowHandle = cx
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
                let mut run = Run {
                    space,
                    window,
                    asked,
                    out,
                    failed: 0,
                };
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| state.navigate(NavSection::Spaces, cx))
                });
                pause(cx, 900).await;
                run.everything(app_state, cx).await;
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
