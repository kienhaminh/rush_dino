//! A page of My Space in WebKit: it runs beside its files and nothing else, says what fails in it,
//! loads again where the user was when a bot saves it, and shows a bot what it looks like.
//!
//! Run on macOS with `cargo test --features visual-snapshot --test space_page -- --nocapture`.
//! With `RUSHDINO_PAGE_SHOTS=<folder>` it also leaves there the pictures a bot gets.
#[cfg(target_os = "macos")]
#[path = "support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use std::io::Read as _;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, VisualTestAppContext, px, size};
    use objc2_foundation::{NSDate, NSRunLoop};
    use rushdino_desktop::{
        assets::RushAssets,
        fonts,
        models::spaces::FileKind,
        state::AppState,
        theme,
        views::file_page::snapshot::{page, running_page},
        web_page::{self, LookAt, Seen},
    };

    use crate::my_space::MySpace;

    /// WebKit answers on the main thread's run loop.
    fn turn() {
        NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
    }

    fn look(
        space: &MySpace,
        path: &str,
        (width, height): (u32, u32),
        top: u32,
    ) -> Result<Seen, String> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (files, text) = (
            space.api.space_page_files(MySpace::ID, path).unwrap(),
            space.read(path),
        );
        let name = path.rsplit('/').next().unwrap().to_owned();
        let at = LookAt::window(width, height, top);
        let looking = runtime.spawn(web_page::look(files, name, text, at));
        while !looking.is_finished() {
            turn();
        }
        runtime.block_on(looking).unwrap()
    }

    fn shot(name: &str, seen: &Seen) -> image::RgbaImage {
        if let Some(dir) = std::env::var_os("RUSHDINO_PAGE_SHOTS") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(std::path::Path::new(&dir).join(name), &seen.picture).unwrap();
        }
        image::load_from_memory(&seen.picture).unwrap().to_rgba8()
    }

    /// Every way out a page could try, at a listener that must hear nothing.
    fn reaching_out(port: u16) -> String {
        let at = format!("127.0.0.1:{port}");
        format!(
            r#"<!doctype html><meta http-equiv="refresh" content="1; url=http://{at}/refresh">
<link rel="stylesheet" href="http://{at}/css"><script src="http://{at}/script"></script>
<img src="http://{at}/img"><iframe src="http://{at}/frame"></iframe>
<style>@import url("http://{at}/import"); body {{ background: url("http://{at}/bg") }}</style>
<form id="f" action="http://{at}/form"></form>
<script>
fetch("http://{at}/fetch").catch(() => {{}});
try {{ new WebSocket("ws://{at}/socket"); }} catch {{}}
try {{ navigator.sendBeacon("http://{at}/beacon"); }} catch {{}}
try {{ new EventSource("http://{at}/events"); }} catch {{}}
try {{ new RTCPeerConnection({{ iceServers: [{{ urls: "stun:{at}" }}] }}); }} catch {{}}
try {{ window.open("http://{at}/open"); }} catch {{}}
setTimeout(() => document.getElementById("f").submit(), 100);
setTimeout(() => {{ location.href = "http://{at}/leave"; }}, 200);
</script>"#
        )
    }

    pub fn run() {
        let space = MySpace::link();
        let write = |path: &str, text: &str| {
            let file = space.root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let page_text = |note: &str| {
            format!(
                r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<link rel="stylesheet" href="look.css"><h1>Kế hoạch {note}</h1><p id="data"></p>
<script src="data.js"></script>
<script>
document.getElementById("data").textContent = months.join(", ");
document.body.classList.add(months.length === 3 ? "ready" : "broken");
throw new Error("boom {note}");
</script><script src="https://cdn.example.com/chart.js"></script>
<script>setTimeout(() => Promise.reject(new Error("at " + scrollY)), 700);
fetch("docs/notes.md").then((file) => file.text()).then((text) => {{ throw new Error("read " + text) }})</script>"#
            )
        };
        write("site/plan.html", &page_text("one"));
        write("site/data.js", "const months = ['Jan', 'Feb', 'Mar'];");
        write("site/docs/notes.md", "# Ghi chú");
        write(
            "site/look.css",
            "* { margin: 0 } body { height: 3000px; background: #c00 } body.ready { background: #0a0 }",
        );

        // A bot's look: the page with the files beside it, and what failed in it, by place.
        let seen = look(&space, "site/plan.html", (800, 600), 0).unwrap();
        println!("problems: {:#?}", seen.problems);
        let picture = shot("look.png", &seen);
        assert_eq!(seen.page_height, 3000);
        assert_eq!(picture.width() * 600, picture.height() * 800);
        let corner = picture.get_pixel(picture.width() - 5, picture.height() - 5);
        assert!(corner[1] > 120 && corner[0] < 90, "not ready: {corner:?}");
        let told = |what: &str| seen.problems.iter().any(|problem| problem.contains(what));
        assert!(told("boom one") && told("line 7"), "{:?}", seen.problems);
        assert!(told("cdn.example.com"), "{:?}", seen.problems);
        assert!(told("read # Ghi chú"), "{:?}", seen.problems);
        let further = look(&space, "site/plan.html", (390, 844), 1200).unwrap();
        shot("phone.png", &further);

        // It may load itself again.
        write(
            "again.html",
            "<script>if (sessionStorage.again) throw new Error('loaded again');\
             sessionStorage.again = 1; onload = () => location.reload()</script>",
        );
        let again = look(&space, "again.html", (400, 300), 0).unwrap();
        assert!(
            again.problems.iter().any(|p| p.contains("loaded again")),
            "{:?}",
            again.problems
        );

        // Nothing it tries leaves the page.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut request = [0; 256];
                let read = stream.unwrap().read(&mut request).unwrap_or(0);
                println!("heard: {}", String::from_utf8_lossy(&request[..read]));
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        write("out.html", &reaching_out(port));
        let _ = look(&space, "out.html", (400, 300), 0);
        assert_eq!(heard.load(Ordering::SeqCst), 0, "the page reached outside");

        // A page that never ends does not hold the bot.
        write("stuck.html", "<script>for (;;) {}</script>");
        let started = Instant::now();
        let stuck = look(&space, "stuck.html", (400, 300), 0).unwrap_err();
        println!("stuck: {stuck}");
        assert!(started.elapsed() < Duration::from_secs(12));

        // The file page runs it, and a bot's save loads it again where the user was.
        let scrolling = |note: &str| {
            let text = page_text(note);
            if note != "one" {
                return text;
            }
            format!("{text}<script>addEventListener('load', () => scrollTo(0, 640))</script>")
        };
        write("site/plan.html", &scrolling("one"));
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );
        let state = cx.update(|app| {
            fonts::register_fonts(app).unwrap();
            gpui_component::init(app);
            markdown_editor::init(app);
            theme::init_theme(app);
            app.bind_keys(rushdino_desktop::app_menu::key_bindings());
            app.new(|_| {
                let mut s = AppState::new_idle();
                s.api = Some(space.api.clone());
                s
            })
        });
        let mut opened = None;
        let window: gpui::AnyWindowHandle = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), |w, app| {
                let page = page(
                    &state,
                    (MySpace::ID, "site/plan.html"),
                    FileKind::Text,
                    w,
                    app,
                );
                opened = Some(page.clone());
                app.new(|cx| gpui_component::Root::new(page, w, cx))
            })
            .unwrap()
            .into();
        let opened = opened.unwrap();
        let mut wait_for = |what: &str, text: &str, problem: &str| {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                turn();
                cx.advance_clock(Duration::from_millis(100));
                cx.run_until_parked();
                cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
                    .unwrap();
                let (shown, problems) = cx.update(|cx| running_page(&opened, cx)).unwrap();
                if shown.as_deref() == Some(text)
                    && problems.iter().any(|said| said.contains(problem))
                {
                    println!("{what}: {problems:?}");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {problems:?}"
                );
            }
        };
        wait_for("the page", &scrolling("one"), "at 640");
        write("site/plan.html", &scrolling("two"));
        wait_for("the bot's save", &scrolling("two"), "at 640");
        println!("space_page: ok");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
