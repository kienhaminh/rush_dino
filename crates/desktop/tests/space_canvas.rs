//! A canvas of My Space in WebKit: its frames run side by side, each on its own, an element picked
//! in one is changed in its file without starting it over, a bot's save loads that frame again,
//! what frames share changes in all of them, and seen from far the frames are pictures. Then a deck:
//! one slide runs at a time, and all that are shown become the pages of a PDF.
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
    use std::io::Read as _;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use futures::channel::oneshot::Receiver;
    use gpui::{AnyWindowHandle, AppContext as _, Entity, VisualTestAppContext, px, size};
    use objc2::AllocAnyThread as _;
    use objc2_foundation::NSData;
    use objc2_pdf_kit::PDFDocument;
    use rushdino_desktop::{
        models::spaces::FileKind,
        platform::fonts,
        state::AppState,
        theme::{self, assets::RushAssets},
        views::file_page::{
            FilePage,
            snapshot::{
                Board, Exported, board, commit_field, commit_shared, export, on_board, page,
            },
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

    /// A frame whose colors and nav come from files beside the canvas. It says each new color.
    const KIT: &str = r#"<!doctype html>
<link rel="stylesheet" href="../../design/look.css">
<script src="../../design/parts.js"></script>
<app-nav></app-nav>
<h1>Kit</h1>
<app-nav></app-nav>
<script>
let shown = "";
setInterval(() => {
  const now = getComputedStyle(document.querySelector("h1")).color;
  if (now === shown) return;
  shown = now;
  const navs = [...document.querySelectorAll("nav")].map((nav) => nav.textContent).join(" ");
  setTimeout(() => { throw new Error(`kit ${navs} ${now}`) });
}, 50);
</script>
"#;
    const LOOK: &str = "@import \"colors.css\";\nh1 { color: var(--accent); --edge: 1px }\n";
    const COLORS: &str = ":root {\n  --accent: rgb(0, 0, 170);\n}\n";
    const PARTS: &str = "customElements.define(\"app-nav\", class extends HTMLElement {\n  \
        connectedCallback() { this.innerHTML = `<nav><a>Home</a></nav>`; }\n});\n";

    /// A slide that says it runs, on a ground of its own. Its title comes in slowly, and some of
    /// its text stands beside elements, in none of its own.
    fn slide(title: &str, ground: &str) -> String {
        format!(
            "<!doctype html><style>body {{ background: {ground} }} \
             h1 {{ opacity: 0; transition: opacity .6s }} .on h1 {{ opacity: 1 }}</style>\
             <h1>{title}</h1><div style='display: flex'>Loose</div><div>Beside<p>block</p></div>\
             <x-box></x-box><script>customElements.define('x-box', class extends HTMLElement {{ \
             connectedCallback() {{ this.attachShadow({{ mode: 'open' }}).innerHTML = 'Inside' }} }}); \
             addEventListener('load', () => setTimeout(() => {{ \
             document.body.className = 'on'; \
             throw new Error(`{title} ran ${{innerWidth}} ${{innerHeight}}`) }}))</script>"
        )
    }

    struct Run {
        cx: VisualTestAppContext,
        window: AnyWindowHandle,
        page: Entity<FilePage>,
    }

    impl Run {
        /// Starts to export the file as the type the menu calls `label`.
        fn export(&mut self, label: &str) -> Receiver<Exported> {
            let page = self.page.clone();
            self.cx
                .update_window(self.window, |_, _, app| export(&page, label, app))
                .unwrap()
                .unwrap()
        }

        fn exported(&mut self, file: &mut Receiver<Exported>) -> Vec<u8> {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if let Some(file) = file.try_recv().unwrap() {
                    let (bytes, note) = file.unwrap();
                    assert_eq!(note, None);
                    return bytes;
                }
                assert!(Instant::now() < deadline, "the export never came");
                self.until("the export", |_| true);
            }
        }

        fn until(&mut self, what: &str, done: impl Fn(&Board) -> bool) -> Board {
            let deadline = Instant::now() + Duration::from_secs(60);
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

        /// Runs the page until the file holds `text`.
        fn until_saved(&mut self, space: &MySpace, path: &str, text: &str) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while space.read(path) != text {
                assert!(Instant::now() < deadline, "saved: {}", space.read(path));
                self.until("the save", |_| true);
            }
        }

        fn on_board(&mut self, script: &str) {
            self.cx.update(|cx| on_board(&self.page, script, cx));
        }
    }

    fn open(
        cx: &mut VisualTestAppContext,
        state: &Entity<AppState>,
        name: &str,
        kind: FileKind,
    ) -> (AnyWindowHandle, Entity<FilePage>) {
        let mut opened = None;
        let window = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), |w, app| {
                let page = page(state, (MySpace::ID, name), kind, w, app);
                opened = Some(page.clone());
                app.new(|cx| gpui_component::Root::new(page, w, cx))
            })
            .unwrap();
        (window.into(), opened.unwrap())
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
        write("Home/Kit.html", KIT);
        write("../design/look.css", LOOK);
        write("../design/colors.css", COLORS);
        write("../design/parts.js", PARTS);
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
            app.bind_keys(rushdino_desktop::platform::menu::key_bindings());
            app.new(|_| {
                let mut s = AppState::new_idle();
                s.api = Some(space.api.clone());
                s
            })
        });
        let (window, page) = open(&mut cx, &state, "App.canvas", FileKind::Canvas);
        let mut run = Run { cx, window, page };

        // Seen from far, the board takes pictures of the frames.
        run.until("the board", |board| board.view[2] < 0.35);
        run.on_board(
            "{ const wait = setInterval(() => { \
             const drawn = [...document.querySelectorAll('.frame img')].filter((img) => img.naturalWidth > 100); \
             if (drawn.length < 16) return; \
             clearInterval(wait); \
             webkit.messageHandlers.rushPage.postMessage('problem\\nall 16 pictures'); }, 100) }",
        );
        run.until("the pictures", |board| told(board, "all 16 pictures"));

        // Close by they run, each with its screen, the files beside it and nothing else.
        let login = "App.canvas/Home/Login.html";
        let near = format!(
            "board.zoom({{ to: 0.6 }}); board.select({{ frames: ['{login}'], node: 1, reveal: true }})"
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
        run.until_saved(&space, login, &written);
        assert_eq!(after.error, None);

        // A bot's save starts that frame over.
        write("Home/Login.html", &written.replace("ran ", "ran again "));
        run.until("the bot's save", |board| {
            told(board, "ran again 1440") && board.started > after.started
        });

        // What frames share is read from beside the canvas, and changes there.
        run.on_board("board.select({ frames: ['App.canvas/Home/Kit.html'], reveal: true })");
        run.until("the kit", |board| {
            told(board, "kit Home Home rgb(0, 0, 170)")
        });
        run.cx
            .update(|cx| commit_shared(&run.page, "--accent", "#aa0000", cx));
        run.until("the shared color", |board| {
            told(board, "kit Home Home rgb(170, 0, 0)")
        });
        let red = COLORS.replace("rgb(0, 0, 170)", "#aa0000");
        assert_eq!(space.read("design/colors.css"), red);
        // An element of a component has a name of its script's; the canvas links two scripts.
        for script in 1..=2 {
            run.on_board(&format!(
                "board.set({{ path: 'App.canvas/Home/Kit.html', node: {script}000001, \
                 fields: {{ text: 'Start' }} }})"
            ));
        }
        run.until("the component", |board| {
            told(board, "kit Start Start rgb(170, 0, 0)")
        });
        run.until_saved(&space, "design/parts.js", &PARTS.replace("Home", "Start"));

        // Whatever a frame tries, nothing leaves it.
        run.on_board("board.select({ frames: ['App.canvas/Home/Out.html'], reveal: true })");
        run.until("the frame that reaches out", |board| {
            told(board, "Home/Out.html: Blocked")
        });
        for _ in 0..30 {
            run.until("its time", |_| true);
        }
        assert_eq!(outside.heard(), 0, "a frame reached outside");

        write("../Talk.slides/End.html", &slide("End", "#00a"));
        write("../Talk.slides/Start.html", &slide("Start", "#0a0"));
        write("../Talk.slides/Later.html", &slide("Later", "#a00"));
        write(
            "../Talk.slides/slides.json",
            r#"{"slides":["Start.html",{"file":"Later.html","skip":true},"End.html"]}"#,
        );
        (run.window, run.page) = open(&mut run.cx, &state, "Talk.slides", FileKind::Slides);
        deck(&mut run);
        println!("space_canvas: ok");
    }

    fn deck(run: &mut Run) {
        let first = run.until("the first slide", |board| {
            told(board, "Start ran 1920 1080")
        });
        assert!(!told(&first, "End ran") && !told(&first, "Later ran"));
        let mut pdf = run.export("PDF (.pdf)");
        let mut show = run.export("PowerPoint (.pptx)");
        for _ in 0..2 {
            run.on_board(
                r#"webkit.messageHandlers.rushPage.postMessage(
                    'board\n{"said":"command","name":"next"}')"#,
            );
        }
        run.until("the last slide", |board| told(board, "End ran 1920 1080"));

        // The slide that is skipped is no page of the PDF. Words stay words, those that come in
        // slowly too.
        let data = NSData::with_bytes(&run.exported(&mut pdf));
        // SAFETY: The fresh document is initialized once from NSData's copy. It stays
        // alive and unmodified on this thread while we read pages below its page count.
        let pages = unsafe {
            let pdf = PDFDocument::initWithData(PDFDocument::alloc(), &data)
                .expect("PDFKit could not open the exported slides");
            (0..pdf.pageCount())
                .map(|ix| pdf.pageAtIndex(ix).unwrap().string().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let pages: Vec<_> = pages.iter().map(|page| page.trim()).collect();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].starts_with("Start") && pages[1].starts_with("End"));

        // In PowerPoint the words are over a picture that has none of them.
        let show = run.exported(&mut show);
        let mut show = zip::ZipArchive::new(std::io::Cursor::new(show)).unwrap();
        for (number, text) in [(1, "Start"), (2, "End")] {
            let mut xml = String::new();
            let name = format!("ppt/slides/slide{number}.xml");
            show.by_name(&name)
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            for text in [text, "Loose", "Beside", "Inside"] {
                assert!(xml.contains(&format!("<a:t>{text}</a:t>")), "{text}: {xml}");
            }
            let mut picture = Vec::new();
            let name = format!("ppt/media/slide{number}.png");
            show.by_name(&name)
                .unwrap()
                .read_to_end(&mut picture)
                .unwrap();
            let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
            assert_eq!(picture.dimensions(), (3840, 2160));
            let ground = picture.get_pixel(3839, 2159);
            let near = |pixel: &image::Rgb<u8>| {
                let mut parts = pixel.0.iter().zip(ground.0);
                parts.all(|(part, ground)| part.abs_diff(ground) < 8)
            };
            assert!(picture.pixels().all(near), "{text} is still in the picture");
        }
        assert!(show.by_name("ppt/slides/slide3.xml").is_err());
    }
}

#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
