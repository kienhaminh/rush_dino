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
    use objc2::{AllocAnyThread as _, Encoding, MainThreadMarker, RefEncode, msg_send};
    use objc2_app_kit::{
        NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSWindow, NSWindowButton,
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

    fn frames(name: &str, window: &NSWindow) {
        for kind in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            let Some(button) = window.standardWindowButton(kind) else {
                println!("FRAME {name}: no button");
                continue;
            };
            let there = button.convertRect_toView(button.bounds(), None);
            let high = window.frame().size.height;
            println!(
                "FRAME {name}: x {} to {}, y {} to {}",
                there.origin.x,
                there.origin.x + there.size.width,
                high - there.origin.y - there.size.height,
                high - there.origin.y,
            );
        }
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
        std::fs::write(
            space.root.join("Kế hoạch.md"),
            "# Kế hoạch\n\nMột đoạn văn.\n",
        )
        .unwrap();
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
                    size(px(1240.), px(820.)),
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
                let look = |name: &str| {
                    let file = out.join(format!("{name}.png"));
                    shot(&window, &file);
                    measure(name, &file, window.frame().size.width);
                    frames(name, &window);
                };
                look("1-home");
                handle
                    .update(cx, |_, window, cx| {
                        window.dispatch_action(Box::new(app_menu::ToggleSidebar), cx)
                    })
                    .unwrap();
                pause(cx, 1200).await;
                look("2-home-no-sidebar");
                handle
                    .update(cx, |_, window, cx| {
                        window.dispatch_action(Box::new(app_menu::ToggleSidebar), cx)
                    })
                    .unwrap();
                pause(cx, 1200).await;
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| {
                        state.open_file(MySpace::ID, "Kế hoạch.md", cx)
                    })
                });
                pause(cx, 1800).await;
                look("3-file");
                let mut frame = window.frame();
                frame.size.width -= 140.;
                frame.size.height -= 60.;
                window.setFrame_display(frame, true);
                pause(cx, 900).await;
                look("4-file-resized");
                window.setTitle(&NSString::from_str("Another title"));
                pause(cx, 500).await;
                look("5-file-new-title");
                cx.update(|cx| {
                    app_state.update(cx, |state, cx| {
                        state.set_appearance(theme::AppearancePreference::Dark, None, cx);
                        cx.notify();
                    })
                });
                pause(cx, 1200).await;
                look("6-file-dark");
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
