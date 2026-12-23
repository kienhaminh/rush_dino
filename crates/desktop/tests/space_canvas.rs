//! A canvas of My Space in WebKit: its frames run side by side, each on its own, an element picked
//! in one is changed in its file without starting it over, a bot's save loads that frame again,
//! and seen from far the frames are pictures.
//!
//! Run on macOS with `cargo test --features visual-snapshot --test space_canvas -- --nocapture`.
#[cfg(target_os = "macos")]
#[path = "support/my_space.rs"]
mod my_space;
#[cfg(target_os = "macos")]
#[path = "support/web.rs"]
mod web;

#[cfg(target_os = "macos")]
mod native {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::{AnyWindowHandle, AppContext as _, Entity, VisualTestAppContext, px, size};
    use rushdino_desktop::{
        assets::RushAssets,
        fonts,
        models::spaces::FileKind,
        state::AppState,
        theme,
        views::file_page::{
            FilePage,
            snapshot::{Board, board, commit_field, on_board, page},
        },
    };

    use crate::my_space::MySpace;
    use crate::web::{Listener, reaching_out, turn};

    /// A frame says what it sees by failing with it.
    const LOGIN: &str = r#"<!doctype html>
<link rel="stylesheet" href="look.css">
<h1>Hello</h1>
<script src="../shared.js"></script>
<script>
const say = (text) => setTimeout(() => { throw new Error(text) });
addEventListener("load", () => say(`ran ${innerWidth} ${shared} ${getComputedStyle(document.body).backgroundColor}`));
try { say("saw the board " + parent.document.title) } catch { say("kept to itself") }
addEventListener("message", (event) => say("was told " + JSON.stringify(event.data)));
new MutationObserver(() => say("now " + getComputedStyle(document.querySelector("h1")).color))
  .observe(document.querySelector("h1"), { attributes: true });
</script>
"#;

    struct Run {
        cx: VisualTestAppContext,
        window: AnyWindowHandle,
        page: Entity<FilePage>,
    }

    impl Run {
        fn until(&mut self, what: &str, done: impl Fn(&Board) -> bool) -> Board {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                turn();
                self.cx.advance_clock(Duration::from_millis(100));
                self.cx.run_until_parked();
                self.cx
                    .update_window(self.window, |_, w, app| w.simulate_next_frame(app))
                    .unwrap();
                let now = self.cx.update(|cx| board(&self.page, cx)).unwrap();
                if done(&now) {
                    println!("{what}: {:?} {:?}", now.place, now.problems);
                    return now;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {:?} {:?} {:?}",
                    now.place,
                    now.error,
                    now.problems
                );
            }
        }

        fn on_board(&mut self, script: &str) {
            self.cx.update(|cx| on_board(&self.page, script, cx));
        }
    }

    fn told(board: &Board, what: &str) -> bool {
        board.problems.iter().any(|problem| problem.contains(what))
    }

    pub fn run() {
        let space = MySpace::link();
        let write = |path: &str, text: &str| {
            let file = space.root.join("App.canvas").join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let outside = Listener::start();
        write("shared.js", "const shared = 'shared';");
        write("Home/look.css", "body { background: rgb(0, 170, 0) }");
        write("Home/Login.html", LOGIN);
        write("Home/Out.html", &reaching_out(outside.port));
        write(
            "Home/Icon.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"><rect width="400" height="300" fill="#0a0"/></svg>"##,
        );
        for n in 1..=12 {
            let text =
                format!("<!doctype html><style>body {{ background: #0a0 }}</style><h1>{n}</h1>");
            write(&format!("Home/Screen {n}.html"), &text);
        }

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
        let window: AnyWindowHandle = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), |w, app| {
                let place = (MySpace::ID, "App.canvas");
                let page = page(&state, place, FileKind::Canvas, w, app);
                opened = Some(page.clone());
                app.new(|cx| gpui_component::Root::new(page, w, cx))
            })
            .unwrap()
            .into();
        let mut run = Run {
            cx,
            window,
            page: opened.unwrap(),
        };

        // Seen from far, the board takes pictures of the frames.
        run.until("the board", |board| board.view[2] < 0.35);
        let count = "webkit.messageHandlers.rushPage.postMessage('problem\\n' + \
             [...document.querySelectorAll('.frame img')].filter((img) => img.naturalWidth > 100).length + ' pictures')";
        let began = Instant::now();
        while !told(&run.until("a count", |_| true), "15 pictures") {
            assert!(began.elapsed() < Duration::from_secs(60), "no pictures");
            run.on_board(count);
            std::thread::sleep(Duration::from_millis(200));
        }

        // Close by they run, each with its screen, the files beside it and nothing else.
        let login = "App.canvas/Home/Login.html";
        let near = format!(
            "board.select({{ frames: ['{login}'], node: 1, reveal: true }}); board.zoom({{ to: 0.6 }})"
        );
        run.on_board(&near);
        let board = run.until("the frame", |board| {
            told(board, "ran 1440 shared rgb(0, 170, 0)") && board.place.is_some()
        });
        assert!(told(&board, "Home/Login.html: ") && told(&board, "kept to itself"));
        assert!(!told(&board, "saw the board") && !told(&board, "was told"));
        assert_eq!(board.frames, [login]);
        let place = board.place.unwrap();
        assert!(
            place.contains("<h1>") && place.contains("line 3"),
            "{place}"
        );

        // A field changes the element where it runs, and its file.
        run.cx.run_until_parked();
        run.cx
            .update(|cx| commit_field(&run.page, "Color", "#ff0000", cx));
        let after = run.until("the color", |board| told(board, "now rgb(255, 0, 0)"));
        let written = LOGIN.replace("<h1>", r#"<h1 style="color: #ff0000">"#);
        let deadline = Instant::now() + Duration::from_secs(10);
        while space.read(login) != written {
            assert!(Instant::now() < deadline, "saved: {}", space.read(login));
            run.until("the save", |_| true);
        }
        assert_eq!(after.error, None);

        // A bot's save starts that frame over.
        write("Home/Login.html", &written.replace("ran ", "ran again "));
        run.until("the bot's save", |board| {
            told(board, "ran again 1440") && board.started > after.started
        });

        // Whatever a frame tries, nothing leaves it.
        run.on_board("board.select({ frames: ['App.canvas/Home/Out.html'], reveal: true })");
        run.until("the frame that reaches out", |board| {
            told(board, "Home/Out.html: Blocked")
        });
        for _ in 0..30 {
            run.until("its time", |_| true);
        }
        assert_eq!(outside.heard(), 0, "a frame reached outside");
        println!("space_canvas: ok");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
