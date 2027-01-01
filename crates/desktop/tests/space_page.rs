//! A page of My Space in WebKit: it runs with the files of the Space and nothing else, says what
//! fails in it, loads again where the user was when a bot saves it, and shows a bot what it looks
//! like. What it keeps lands in a file beside it, and the app answers what it asks for.
//!
//! Run on macOS with `cargo test --features visual-snapshot --test space_page -- --nocapture`.
//! With `RUSHDINO_PAGE_SHOTS=<folder>` it also leaves there the pictures a bot gets.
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

    use gpui::{AppContext as _, VisualTestAppContext, px, size};
    use objc2::AllocAnyThread as _;
    use objc2_foundation::NSData;
    use objc2_pdf_kit::{PDFDisplayBox, PDFDocument};
    use rushdino_desktop::{
        models::{export::paper, spaces::FileKind},
        platform::fonts,
        runtime::sandbox::{self, LookAt, PAPER_WIDTH, PageSource, Seen, Take},
        state::AppState,
        theme,
        theme::assets::RushAssets,
        views::file_page::snapshot::{file_changed, page, running_page},
    };

    use crate::my_space::MySpace;
    use crate::web::{Listener, page_processes, reaching_out, turn};

    fn look(
        space: &MySpace,
        path: &str,
        (width, height): (u32, u32),
        top: u32,
    ) -> Result<Seen, String> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let page = space
            .api
            .space_page_host(MySpace::ID, path, runtime.handle().clone())
            .unwrap()
            .for_bot();
        let at = LookAt::window(width, height, top);
        look_at(&runtime, PageSource::page(page), space.read(path), at)
    }

    fn look_at(
        runtime: &tokio::runtime::Runtime,
        source: PageSource,
        text: String,
        at: LookAt,
    ) -> Result<Seen, String> {
        let looking = runtime.spawn(sandbox::look(source, text, at));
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

    /// A document on sheets of A4: every line of it is on one, as text, and its links work.
    fn on_paper(space: &MySpace) {
        std::fs::create_dir_all(space.root.join("Notes/img")).unwrap();
        std::fs::write(
            space.root.join("Notes/img/a.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 2\"/>",
        )
        .unwrap();
        let lines = (1..=400).map(|n| format!("Dòng {n:03} của kế hoạch.  \n"));
        let text = format!(
            "[Trang](https://example.com/) <img src=\"img/a.svg\" width=\"40\"> ![Thiếu](img/no.png)\n\n{}",
            lines.collect::<String>()
        );
        let at = LookAt {
            take: Take::Paper,
            ..LookAt::window(PAPER_WIDTH, 700, 0)
        };
        let files = space.api.canvas_files(MySpace::ID).unwrap();
        let source = PageSource::frame(files, "Notes/plan.md.html".into());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let page = paper::html(Some("Kế hoạch"), &text);
        let seen = look_at(&runtime, source, page, at).unwrap();
        if let Some(dir) = std::env::var_os("RUSHDINO_PAGE_SHOTS") {
            std::fs::write(std::path::Path::new(&dir).join("paper.pdf"), &seen.picture).unwrap();
        }
        println!("on paper: {:?}", seen.problems);
        assert_eq!(seen.told.as_deref(), Some("[\"img/no.png\"]"));
        let data = NSData::with_bytes(&seen.picture);
        // SAFETY: Initialize a fresh document from NSData's copy. It stays alive and
        // unmodified on this thread while we read each in-bounds page and its annotations.
        let pages: Vec<_> = unsafe {
            let pdf = PDFDocument::initWithData(PDFDocument::alloc(), &data)
                .expect("PDFKit could not open the exported document");
            (0..pdf.pageCount())
                .map(|ix| {
                    let page = pdf.pageAtIndex(ix).unwrap();
                    let sheet = page.boundsForBox(PDFDisplayBox::MediaBox).size;
                    let text = page.string().unwrap().to_string();
                    (sheet, text, page.annotations().count())
                })
                .collect()
        };
        assert!((10..16).contains(&pages.len()), "{} pages", pages.len());
        for (sheet, _, _) in &pages {
            assert_eq!((sheet.width, sheet.height), (595., 842.));
        }
        let (_, first, links) = &pages[0];
        assert!(first.starts_with("Kế hoạch"), "{first}");
        assert!(first.contains("Thiếu"), "{first}");
        assert_eq!(*links, 1);
        assert!(pages[1..].iter().all(|(_, _, links)| *links == 0));
        for n in 1..=400 {
            let line = format!("Dòng {n:03} của kế hoạch.");
            let on = pages
                .iter()
                .filter(|(_, text, _)| text.contains(&line))
                .count();
            assert_eq!(on, 1, "{line}");
        }
    }

    /// A server with one connector tool, which takes its time.
    fn server() -> String {
        use axum::{Json, Router, routing::post};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let call = post(async || {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                Json(serde_json::json!({ "result": "[{\"from\":\"Lan\"}]" }))
            });
            let app = Router::new().route("/api/pages/call", call);
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        url
    }

    /// It says what it has by failing with it.
    const KEEPS: &str = r#"<!doctype html><meta charset="utf-8">
<meta name="rushdino" content="mail__list">
<script>
const say = (text) => setTimeout(() => { throw new Error(text) });
say(`kept ${localStorage.name} ${JSON.stringify(localStorage.getItem("tasks"))}`);
if (!localStorage.seen) localStorage.setItem("seen", JSON.stringify({ at: "Hà Nội" }));
fetch("../Data/sales.csv").then((file) => file.text()).then((text) => say(`csv ${text}`));
rush.call("mail__list").then((mail) => say(`mail from ${mail[0].from}`), (e) => say(`no mail: ${e.message}`));
rush.call("mail__send").catch((e) => say(`refused: ${e.message}`));
rush.ask("Hi").catch((e) => say(`asked: ${e.message}`));
</script>
<iframe srcdoc="<script>webkit.messageHandlers.rush.postMessage('{}').catch((e) => { throw new Error('frame: ' + e.message) })</script>"></iframe>"#;

    pub fn run() {
        let space = MySpace::with_server(&server());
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

        on_paper(&space);

        // What a page keeps and reads, and what the app answers it; a look changes nothing.
        write("Tools/keeps.html", KEEPS);
        write("Data/sales.csv", "a,1");
        write(
            "Tools/keeps.data.json",
            r#"{"name": "Lan", "tasks": [1, 2]}"#,
        );
        let seen = look(&space, "Tools/keeps.html", (400, 300), 0).unwrap();
        println!("keeps: {:#?}", seen.problems);
        for said in [
            "kept Lan \"[1,2]\"",
            "csv a,1",
            "mail from Lan",
            "refused: This page does not say that it uses mail__send",
            "asked: A page asks nothing while it is only looked at",
        ] {
            let told = seen.problems.iter().any(|problem| problem.contains(said));
            assert!(told, "{said}: {:?}", seen.problems);
        }
        assert!(!seen.problems.iter().any(|p| p.contains("mail: ")));
        assert!(!space.read("Tools/keeps.data.json").contains("seen"));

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
        let outside = Listener::start();
        write("out.html", &reaching_out(outside.port));
        let _ = look(&space, "out.html", (400, 300), 0);
        assert_eq!(outside.heard(), 0, "the page reached outside");

        // A page that never ends does not hold the bot, and is not left running.
        let before = page_processes();
        write("stuck.html", "<script>for (;;) {}</script>");
        let started = Instant::now();
        let stuck = look(&space, "stuck.html", (400, 300), 0).unwrap_err();
        println!("stuck: {stuck}");
        assert!(started.elapsed() < Duration::from_secs(12));
        let busy = || {
            let mut now = page_processes().into_iter();
            now.any(|(pid, share)| share > 50. && !before.contains_key(&pid))
        };
        assert!(busy(), "the page never ran");
        while busy() {
            turn();
            assert!(started.elapsed() < Duration::from_secs(20), "still running");
        }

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
            app.bind_keys(rushdino_desktop::platform::menu::key_bindings());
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

        // In the window its data lands in the file, and what others change there or in a file it
        // loaded reaches it.
        let mut opened = None;
        let window: gpui::AnyWindowHandle = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), |w, app| {
                let place = (MySpace::ID, "Tools/keeps.html");
                let page = page(&state, place, FileKind::Text, w, app);
                opened = Some(page.clone());
                app.new(|cx| gpui_component::Root::new(page, w, cx))
            })
            .unwrap()
            .into();
        let opened = opened.unwrap();
        let mut wait_for = |changed: &str, what: &str, ready: &dyn Fn(&[String]) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(15);
            if !changed.is_empty() {
                cx.update(|cx| file_changed(&opened, changed, cx));
            }
            loop {
                turn();
                cx.advance_clock(Duration::from_millis(100));
                cx.run_until_parked();
                cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
                    .unwrap();
                let (_, problems) = cx.update(|cx| running_page(&opened, cx)).unwrap();
                if ready(&problems) {
                    println!("{what}: {problems:?}");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {problems:?}"
                );
            }
        };
        let says = |text: &'static str| {
            move |problems: &[String]| problems.iter().any(|said| said.contains(text))
        };
        let data = "Tools/keeps.data.json";
        wait_for("", "the page", &says("kept Lan"));
        wait_for("", "its data in the file", &|_| {
            space.read(data).contains("\"at\": \"Hà Nội\"")
        });
        write("Data/sales.csv", "a,2");
        wait_for("Data/sales.csv", "the new file", &says("csv a,2"));
        write(data, r#"{"name": "Mai", "seen": 1, "tasks": []}"#);
        wait_for(data, "the bot's change", &says("kept Mai \"[]\""));
        println!("space_page: ok");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
