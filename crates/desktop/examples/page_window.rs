//! Throwaway check of a running page in the app's own window, on a real screen. Never merged.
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
    use objc2::{AllocAnyThread as _, Encoding, MainThreadMarker, RefEncode, msg_send};
    use objc2_app_kit::{
        NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags,
        NSEventType, NSWindow,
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
        println!("SHOT  {}", file.display());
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

    struct Run {
        page: Entity<FilePage>,
        space: Arc<MySpace>,
        window: Retained<NSWindow>,
        out: PathBuf,
        failed: usize,
        shots: usize,
    }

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
        fn shot(&mut self, name: &str) {
            self.shots += 1;
            let file = self.out.join(format!("{}-{name}.png", self.shots));
            shot(&self.window, &file);
        }
        async fn click(&self, x: f64, y: f64, cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, x, y, 0);
            pause(cx, 60).await;
            mouse(&self.window, NSEventType::LeftMouseDown, x, y, 1);
            mouse(&self.window, NSEventType::LeftMouseUp, x, y, 1);
            pause(cx, 350).await;
        }
        fn problems(&self, cx: &mut AsyncApp) -> Vec<String> {
            let page = self.page.clone();
            cx.update(|cx| snapshot::running_page(&page, cx))
                .map(|(_, problems)| problems)
                .unwrap_or_else(|error| vec![format!("NOT RUNNING: {error}")])
        }
        async fn until(&mut self, what: &str, said: &str, cx: &mut AsyncApp) {
            let began = Instant::now();
            loop {
                let problems = self.problems(cx);
                if problems.iter().any(|problem| problem.contains(said)) {
                    let ms = began.elapsed().as_millis();
                    return self.check(&format!("{what} ({ms} ms)"), true);
                }
                if began.elapsed() > Duration::from_secs(8) {
                    println!("INFO  problems: {problems:?}");
                    return self.check(what, false);
                }
                pause(cx, 30).await;
            }
        }

        async fn everything(&mut self, cx: &mut AsyncApp) {
            // The page says what it sees by failing with it.
            self.until("the page runs", "hello from the page", cx).await;
            pause(cx, 400).await;
            self.shot("running");

            // A click and typing reach the page; its own ⌘-less keys stay with it.
            self.click(140., 366., cx).await;
            self.until("a click reaches the page", "clicked 1", cx)
                .await;
            self.click(420., 366., cx).await;
            for (chars, code) in [("d", 2), ("i", 34), ("n", 45), ("o", 31)] {
                key(&self.window, chars, code, false);
            }
            self.until("typing reaches the page", "typed dino", cx)
                .await;
            self.shot("typed");
            key(&self.window, "w", 13, true);
            pause(cx, 300).await;
            let closed = cx.update(|cx| cx.has_global::<Closed>());
            self.check("⌘W typed in the page closes the window", closed);

            // Scrolled down, a bot's save loads the page again in place.
            self.click(640., 644., cx).await;
            self.until("the page scrolled", "scrolled 400", cx).await;
            let text = self.space.read("plan.html").replace("Quý 4", "Quý 1");
            let api = self.space.api.clone();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime
                .block_on(api.space_write_file_force(MySpace::ID, "plan.html", text))
                .unwrap();
            runtime.shutdown_background();
            self.until("a save loads it again where it was", "again at 400", cx)
                .await;
            pause(cx, 500).await;
            self.shot("reloaded");

            // Header, right to left: More, team chat, source, History.
            let button = |n: f64| WIDE - 16. - 14. - 32. * n;
            let header = 22.;
            self.click(button(3.), header, cx).await;
            pause(cx, 300).await;
            self.shot("history");
            self.click(button(3.) - 40., header + 36. + 28. * 2., cx)
                .await;
            pause(cx, 700).await;
            self.shot("earlier");
            self.click(button(2.), header, cx).await;
            pause(cx, 500).await;
            self.shot("source");
            self.click(button(2.), header, cx).await;
            mouse(&self.window, NSEventType::MouseMoved, 300., 700., 0);
            pause(cx, 300).await;
            self.shot("earlier-again");
            self.click(WIDE - 90., 62., cx).await;
            pause(cx, 1200).await;
            self.shot("restored");
            let restored = self.space.read("plan.html").contains("Quý 3");
            self.check(
                "Restore puts the earlier version back in the file",
                restored,
            );
            println!("INFO  problems now: {:?}", self.problems(cx));
            self.click(button(1.), header, cx).await;
            pause(cx, 900).await;
            self.shot("team");
        }
    }

    struct Closed;
    impl gpui::Global for Closed {}

    fn plan(version: &str) -> String {
        format!(
            r#"<!doctype html><html lang="vi"><meta charset="utf-8"><title>Kế hoạch</title>
<style>
:root {{ color-scheme: light dark; --ink: #1c1d22; --soft: #6b6f7b; --card: #fff; --page: #f5f5f8 }}
@media (prefers-color-scheme: dark) {{ :root {{ --ink: #f1f1f4; --soft: #a0a3ad; --card: #26272c; --page: #1b1c20 }} }}
* {{ box-sizing: border-box }}
body {{ margin: 0; font: 15px/1.5 -apple-system, sans-serif; color: var(--ink); background: var(--page); height: 1900px }}
main {{ padding: 40px 48px }} h1 {{ font-size: 30px; margin: 0 0 4px }} p {{ color: var(--soft); margin: 0 0 24px }}
.row {{ display: flex; gap: 16px }} .card {{ flex: 1; background: var(--card); border-radius: 14px; padding: 20px; box-shadow: 0 1px 3px #0002 }}
.card b {{ display: block; font-size: 26px }}
#controls {{ position: absolute; left: 48px; top: 264px; display: flex; gap: 16px }}
button, input {{ font: inherit; height: 44px; width: 220px; border-radius: 10px; border: 1px solid #8884; padding: 0 14px; background: var(--card); color: inherit }}
button {{ background: #5b5bd6; color: #fff; border: 0 }}
#down {{ position: absolute; left: 48px; right: 48px; top: 540px; width: auto }}
</style>
<main><h1>Doanh thu {version}</h1><p>Trang này do bot viết và đang chạy trong RushDino.</p>
<div class="row"><div class="card">Doanh thu<b>1,24 tỷ</b></div><div class="card">Đơn hàng<b>3.812</b></div><div class="card">Khách mới<b>640</b></div></div></main>
<div id="controls"><button id="count">Bấm thử: 0</button><input id="name" placeholder="Gõ thử"></div>
<button id="down">Cuộn xuống</button>
<script>
const say = (text) => setTimeout(() => {{ throw new Error(text) }});
let count = 0;
document.getElementById("count").onclick = (e) => {{ e.target.textContent = "Bấm thử: " + ++count; say("clicked " + count) }};
document.getElementById("name").oninput = (e) => say("typed " + e.target.value);
document.getElementById("down").onclick = () => {{ scrollTo(0, 400); setTimeout(() => say("scrolled " + scrollY), 200) }};
say("hello from the page");
addEventListener("load", () => setTimeout(() => say("again at " + scrollY), 400));
</script></html>"#
        )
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
        std::fs::write(space.root.join("plan.html"), plan("Quý 2")).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for quarter in ["Quý 3", "Quý 4"] {
            runtime
                .block_on(
                    space
                        .api
                        .space_write_file_force(MySpace::ID, "plan.html", plan(quarter)),
                )
                .unwrap();
        }
        runtime.shutdown_background();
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
                let place = (MySpace::ID, "plan.html");
                let page = snapshot::page(&state, place, FileKind::Text, window, cx);
                opened = Some(page.clone());
                cx.new(|cx| gpui_component::Root::new(page, window, cx))
            })
            .unwrap();
            cx.activate(true);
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
                window.orderFrontRegardless();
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
