//! The window, laid out like RushDino's file page, and the checks that run through it.
use std::cell::RefCell;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    App, AsyncWindowContext, Bounds, Context, Entity, KeyBinding, NativeView, Window, WindowBounds,
    WindowOptions, actions, div, point, prelude::*, px, rgb, size,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindow, NSWindowOcclusionState};
use serde_json::Value;

use crate::mac::{self, FromPage, Picture, Web};

actions!(web_embed, [Save]);

const WIDE: f32 = 1440.;
const HIGH: f32 = 860.;
const HEADER: f32 = 44.;
const RIGHT: f32 = 280.;
const LEFT: f32 = 240.;
/// Typed key by key, with codes. No letter of it means anything to a Vietnamese keyboard.
const WORD: [(&str, u16); 4] = [("m", 46), ("i", 34), ("n", 45), ("t", 17)];

struct Spike {
    page: NativeView,
    board: NativeView,
    showing_board: bool,
    left: f32,
    menu: bool,
    menu_clicks: usize,
    saves: usize,
    picked: String,
    cursor: Option<(f32, f32)>,
}

impl Render for Spike {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = if self.showing_board {
            self.board.clone()
        } else {
            self.page.clone()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Save, _, cx| {
                this.saves += 1;
                cx.notify();
            }))
            .child(
                div()
                    .h(px(HEADER))
                    .flex_none()
                    .bg(rgb(0x00aa88))
                    .p_2()
                    .child("My Space › file"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .w(px(self.left))
                            .flex_none()
                            .h_full()
                            .bg(rgb(0xf4f4f6)),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(view))
                    .child(
                        div()
                            .w(px(RIGHT))
                            .flex_none()
                            .h_full()
                            .p_3()
                            .bg(rgb(0xf4f4f6))
                            .child(self.picked.clone()),
                    ),
            )
            .when(self.menu, |this| {
                this.child(
                    div()
                        .id("menu")
                        .absolute()
                        .left(px(300.))
                        .top(px(70.))
                        .w(px(240.))
                        .h(px(200.))
                        .occlude()
                        .bg(rgb(0x8000ff))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu_clicks += 1;
                            cx.notify();
                        })),
                )
            })
            .when_some(self.cursor, |this, (x, y)| {
                this.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .rounded_md()
                        .bg(rgb(0xff0055))
                        .px_2()
                        .child("Dino"),
                )
            })
    }
}

type Shared = Rc<RefCell<Vec<FromPage>>>;

struct Run {
    spike: Entity<Spike>,
    page: Web,
    board: Web,
    window: objc2::rc::Retained<NSWindow>,
    messages: Shared,
    out: PathBuf,
    mtm: MainThreadMarker,
    failed: usize,
}

fn info(name: &str, detail: impl std::fmt::Display) {
    println!("INFO  {name}: {detail}");
    std::io::stdout().flush().ok();
}

async fn pause(cx: &AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

fn close(a: Option<[u8; 3]>, b: [u8; 3]) -> bool {
    a.is_some_and(|a| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 40))
}

impl Run {
    fn check(&mut self, name: &str, passed: bool, detail: impl std::fmt::Display) {
        self.failed += usize::from(!passed);
        println!("{}  {name}: {detail}", if passed { "PASS" } else { "FAIL" });
        std::io::stdout().flush().ok();
    }

    fn update<R>(
        &self,
        cx: &mut AsyncWindowContext,
        f: impl FnOnce(&mut Spike, &mut Context<Spike>) -> R,
    ) -> R {
        self.spike.update(cx, |spike, cx| {
            let result = f(spike, cx);
            cx.notify();
            result
        })
    }

    async fn js(&self, web: &Web, body: &str) -> String {
        match web.call(body, false).await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => format!("ERROR {error}"),
            Err(_) => "ERROR no answer".into(),
        }
    }

    async fn json(&self, web: &Web, expression: &str) -> Value {
        let text = self
            .js(web, &format!("return JSON.stringify(await ({expression}))"))
            .await;
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    fn picture(&mut self, name: &str) -> Option<Picture> {
        let picture = Picture::of(&self.window);
        if let Some(png) = picture.as_ref().and_then(Picture::png) {
            std::fs::write(self.out.join(format!("{name}.png")), png).ok();
        }
        picture
    }

    async fn everything(&mut self, cx: &mut AsyncWindowContext) {
        if std::env::args().nth(2).as_deref() == Some("second") {
            self.second_look(cx).await;
        } else {
            self.page_checks(cx).await;
            self.board_checks(cx).await;
        }
        println!("DONE  {} failed", self.failed);
        std::io::stdout().flush().ok();
    }

    fn errors(&self) -> Vec<String> {
        let messages = self.messages.borrow();
        let errors = messages.iter().filter(|m| m.body.contains("\"error\""));
        errors.map(|m| m.body.clone()).collect()
    }

    fn memory(&self, name: &str) {
        if let Some(pid) = self.board.process() {
            info(&format!("board memory, {name}"), usage(pid));
        }
    }

    async fn board_with(&mut self, plain: bool) {
        self.js(&self.board, "board.clear(); return ''").await;
        self.json(&self.board, &format!("board.build(34, {plain})"))
            .await;
    }

    async fn second_look(&mut self, cx: &mut AsyncWindowContext) {
        // Colours, read through the screen's own profile this time.
        let html = include_str!("../web/page.html");
        let _ = self.page.load(html).await;
        self.update(cx, |s, _| s.menu = true);
        pause(cx, 500).await;
        if let Some(picture) = self.picture("6-menu") {
            let menu = picture.at(&self.window, 420., 200.);
            let page = picture.at(&self.window, 900., 500.);
            let header = picture.at(&self.window, 700., 20.);
            self.check(
                "a menu covers the page",
                close(menu, [128, 0, 255])
                    && close(page, [255, 200, 0])
                    && close(header, [0, 170, 136]),
                format!("menu {menu:?} page {page:?} header {header:?}"),
            );
        }
        self.update(cx, |s, _| s.menu = false);

        // An error in the page's own script, not in one the app ran.
        let broken = html.replace(
            "</script>",
            "\nfunction total(items) { return items.length; }\ntotal();\n</script>",
        );
        let _ = self.page.load(&broken).await;
        pause(cx, 300).await;
        let errors = self.errors();
        self.check(
            "a page's own error is named, with its line",
            errors
                .iter()
                .any(|e| e.contains("undefined") && !e.contains("\"line\":0")),
            format!("{errors:?}"),
        );

        self.update(cx, |s, _| s.showing_board = true);
        let _ = self.board.load(&board_html()).await;
        let (screens, scale) = mac::to_sharpest_screen(&self.window, self.mtm);
        pause(cx, 600).await;
        info("screens", format!("{screens:?}, using {scale}x"));
        self.memory("empty");

        // Does it grow for good, or settle?
        for plain in [false, true] {
            let kind = if plain {
                "plain frames"
            } else {
                "frames with blur"
            };
            self.board_with(plain).await;
            pause(cx, 500).await;
            self.memory(&format!("{kind}, just opened"));
            for round in 1..=3 {
                self.js(&self.board, "board.fit(); return ''").await;
                pause(cx, 900).await;
                self.memory(&format!("{kind}, all in view, round {round}"));
                if round == 1 {
                    self.picture(if plain { "8-plain-all" } else { "7-blur-all" });
                }
                self.js(&self.board, "board.look(7, 1); return ''").await;
                pause(cx, 900).await;
                self.memory(&format!("{kind}, one in view, round {round}"));
            }
            let shown = self.json(&self.board, "board.cull(true)").await;
            pause(cx, 900).await;
            self.memory(&format!("{kind}, one in view, {shown} kept in the drawing"));
            self.json(&self.board, "board.cull(false)").await;
            self.js(&self.board, "board.fit(); return ''").await;
            pause(cx, 300).await;
            for motion in ["pan", "zoom"] {
                let r = self
                    .json(&self.board, &format!("board.run('{motion}', 2000, false)"))
                    .await;
                self.check(
                    &format!("{motion}, {kind}, all in view, {scale}x"),
                    r["fps"].as_f64().unwrap_or(0.) >= 50.,
                    &r,
                );
            }
            self.js(&self.board, "board.look(7, .5); return ''").await;
            pause(cx, 300).await;
            let r = self
                .json(&self.board, "board.run('zoom', 2000, false)")
                .await;
            self.check(
                &format!("zoom, {kind}, half size, {scale}x"),
                r["fps"].as_f64().unwrap_or(0.) >= 50.,
                &r,
            );
        }

        self.messages.borrow_mut().clear();
        self.json(&self.board, "board.breakOne()").await;
        pause(cx, 400).await;
        let errors = self.errors();
        self.check(
            "a frame's own error is named, with its line",
            errors
                .iter()
                .any(|e| e.contains("undefined") && !e.contains("\"line\":0")),
            format!("{errors:?}"),
        );

        // Small pictures in place of live frames when everything is in view.
        let sources = self.json(&self.board, "board.frames.map(f => f.src)").await;
        let sources = sources.as_array().cloned().unwrap_or_default();
        let start = Instant::now();
        let mut urls = Vec::new();
        for source in &sources {
            let png = mac::thumbnail(self.mtm, source.as_str().unwrap_or(""), 480.)
                .await
                .unwrap_or_default();
            urls.push(format!("data:image/png;base64,{}", base64(&png)));
        }
        let took = start.elapsed().as_millis();
        let kb = urls.iter().map(String::len).sum::<usize>() / 1024;
        info(
            "small pictures of every frame",
            format!("{} in {took} ms, {kb} KB", urls.len()),
        );
        self.js(&self.board, "board.fit(); return ''").await;
        let list = serde_json::to_string(&urls).unwrap_or_default();
        let shown = self
            .json(&self.board, &format!("board.thumbs({list})"))
            .await;
        pause(cx, 1200).await;
        self.memory(&format!("all in view as pictures (shown in {shown} ms)"));
        self.picture("9-pictures-all");
        let r = self
            .json(&self.board, "board.run('pan', 1500, false)")
            .await;
        info("pan, all in view as pictures", &r);
        let back = self.json(&self.board, "board.live()").await;
        self.check(
            "the live frames come back as they were",
            back["alive"]["nodes"].as_i64().unwrap_or(0) > 100,
            &back,
        );
    }

    async fn page_checks(&mut self, cx: &mut AsyncWindowContext) {
        let app = NSApplication::sharedApplication(self.mtm);
        info(
            "window",
            format!(
                "key {} active {} visible {}",
                self.window.isKeyWindow(),
                app.isActive(),
                self.window
                    .occlusionState()
                    .contains(NSWindowOcclusionState::Visible)
            ),
        );
        let html = include_str!("../web/page.html");
        let start = Instant::now();
        let loaded = self.page.load(html).await;
        self.check(
            "page loads",
            matches!(loaded, Ok(Ok(()))),
            format!("{:?} ms", start.elapsed().as_millis()),
        );
        pause(cx, 500).await;

        // Where it shows, and what may cover it.
        match self.picture("1-page") {
            None => info("pictures", "this macOS gives no picture of the window"),
            Some(picture) => {
                let header = picture.at(&self.window, 700., 20.);
                let page = picture.at(&self.window, 900., 500.);
                let left = picture.at(&self.window, 100., 500.);
                let right = picture.at(&self.window, 1380., 700.);
                self.check(
                    "page shows inside the window",
                    close(page, [255, 200, 0])
                        && close(header, [0, 170, 136])
                        && close(left, [244, 244, 246])
                        && close(right, [244, 244, 246]),
                    format!("header {header:?} page {page:?} left {left:?} right {right:?}"),
                );
            }
        }
        self.update(cx, |s, _| s.menu = true);
        pause(cx, 300).await;
        if let Some(picture) = self.picture("2-menu") {
            let menu = picture.at(&self.window, 420., 200.);
            let page = picture.at(&self.window, 900., 500.);
            self.check(
                "a menu covers the page",
                close(menu, [128, 0, 255]) && close(page, [255, 200, 0]),
                format!("menu {menu:?} page {page:?}"),
            );
        }

        // The mouse goes to whichever is on top.
        let height = self
            .window
            .contentView()
            .map_or(0., |v| v.frame().size.height);
        let before = self.json(&self.page, "log.under").await;
        mac::click(
            &self.window,
            objc2_foundation::NSPoint::new(420., height - 200.),
        );
        pause(cx, 200).await;
        let after = self.json(&self.page, "log.under").await;
        let clicks = self.update(cx, |s, _| s.menu_clicks);
        self.check(
            "a click on the menu stays on the menu",
            clicks == 1 && before == after,
            format!("menu {clicks}, page {before} then {after}"),
        );
        self.update(cx, |s, _| s.menu = false);
        pause(cx, 200).await;
        mac::click(&self.window, self.page.in_window(140., 70.));
        pause(cx, 200).await;
        let clicks = self.json(&self.page, "log.clicks").await;
        self.check("a click reaches a button in the page", clicks == 1, &clicks);

        // The keyboard.
        mac::click(&self.window, self.page.in_window(150., 140.));
        pause(cx, 200).await;
        for (key, code) in WORD {
            mac::key(&self.window, key, code, false);
            pause(cx, 40).await;
        }
        pause(cx, 200).await;
        let typed = self.json(&self.page, "box.value").await;
        self.check("typing goes into the page's field", typed == "mint", &typed);
        mac::key(&self.window, "s", 1, true);
        mac::key(&self.window, "z", 6, true);
        pause(cx, 300).await;
        let saves = self.update(cx, |s, _| s.saves);
        let keys = self.json(&self.page, "log.keys").await;
        self.check(
            "Command-S goes to the app, not the page",
            saves == 1 && !keys.to_string().contains("cmd-s"),
            format!("app {saves}, page saw {keys}"),
        );

        // The trackpad.
        let at = self.page.in_window(400., 400.);
        for _ in 0..20 {
            mac::wheel(&self.window, at, 0, -30, self.mtm);
            pause(cx, 8).await;
        }
        pause(cx, 300).await;
        let scrolled = self
            .json(
                &self.page,
                "({y: scrollY, wheels: log.wheels, scrolls: log.scrolls})",
            )
            .await;
        self.check(
            "the trackpad scrolls the page",
            scrolled["y"].as_f64().unwrap_or(0.) > 100.,
            &scrolled,
        );

        // Dragging a column.
        let before = self.json(&self.page, "innerWidth").await;
        let start = Instant::now();
        for step in 0..=40 {
            self.update(cx, |s, _| s.left = LEFT + step as f32 * 4.);
            pause(cx, 8).await;
        }
        let took = start.elapsed().as_millis();
        pause(cx, 300).await;
        let after = self.json(&self.page, "innerWidth").await;
        let steps = self.json(&self.page, "log.resizes.length").await;
        self.check(
            "the page follows a dragged column",
            before
                .as_f64()
                .zip(after.as_f64())
                .is_some_and(|(b, a)| (b - a - 160.).abs() < 1.),
            format!("{before} to {after}, {steps} steps in {took} ms"),
        );
        self.update(cx, |s, _| s.left = LEFT);

        // Reloading, as when a bot saves the file.
        let mut times = Vec::new();
        for n in 0..5 {
            let start = Instant::now();
            let _ = self
                .page
                .load(&html.replace(">0</button>", &format!(">v{n}</button>")))
                .await;
            times.push(start.elapsed().as_millis());
        }
        let label = self.json(&self.page, "btn.textContent").await;
        self.check(
            "the page reloads in place",
            label == "v4",
            format!("{label}, {times:?} ms"),
        );

        // What the bot sees.
        let start = Instant::now();
        let png = self.page.snapshot(1200.).await.ok().flatten();
        self.check(
            "the page can be pictured for the bot",
            png.is_some(),
            format!(
                "{} KB in {} ms",
                png.as_ref().map_or(0, Vec::len) / 1024,
                start.elapsed().as_millis()
            ),
        );
        self.js(
            &self.page,
            "setTimeout(() => { missing.call(); }, 0); return ''",
        )
        .await;
        pause(cx, 300).await;
        let error = self
            .messages
            .borrow()
            .iter()
            .find(|m| m.body.contains("\"error\""))
            .map(|m| m.body.clone());
        self.check(
            "the page's errors reach the app",
            error.is_some(),
            error.unwrap_or_default(),
        );

        // Nothing gets out.
        let (port, hits) = listen();
        std::net::TcpStream::connect(("127.0.0.1", port))
            .and_then(|mut s| s.write_all(b"GET /self HTTP/1.0\r\n\r\n"))
            .ok();
        pause(cx, 200).await;
        let own = hits.lock().unwrap().len();
        let report = self
            .js(&self.page, &format!("return await escape_({port})"))
            .await;
        pause(cx, 1500).await;
        let seen = hits.lock().unwrap().clone();
        self.check(
            "the page cannot reach the network",
            own == 1 && seen.len() == 1,
            format!(
                "listener saw {seen:?}, page says {report}, refused {:?}",
                self.page.refused()
            ),
        );
        self.check(
            "the page cannot see the app's channel",
            report.contains("\"bridge\":\"hidden\""),
            "",
        );
    }

    async fn board_checks(&mut self, cx: &mut AsyncWindowContext) {
        self.update(cx, |s, _| s.showing_board = true);
        let start = Instant::now();
        let loaded = self.board.load(&board_html()).await;
        self.check(
            "board loads",
            matches!(loaded, Ok(Ok(()))),
            format!("{} ms", start.elapsed().as_millis()),
        );
        let built = self.json(&self.board, "board.build(34)").await;
        self.check("34 live frames open", built["frames"] == 34, &built);
        let fit = self.json(&self.board, "board.fit()").await;
        pause(cx, 800).await;
        info("zoom that shows them all", &fit);
        self.picture("3-board-all");
        let mine = self.json(&self.board, "board.mine").await;
        let forged = self
            .messages
            .borrow()
            .iter()
            .filter(|m| m.body.contains("forged"))
            .map(|m| (m.handler.clone(), m.main_frame))
            .collect::<Vec<_>>();
        self.check(
            "a frame cannot read the board",
            mine["reach"] == "blocked",
            format!("{mine}, forged messages marked as main frame: {forged:?}"),
        );
        self.check(
            "a frame cannot pass for the board",
            forged.iter().all(|(_, main)| !main),
            format!("{forged:?}"),
        );

        // How evenly it moves. `false` draws every frame sharp, `true` moves a kept picture.
        info(
            "screen",
            self.window
                .screen()
                .map_or(0, |s| s.maximumFramesPerSecond()),
        );
        for (place, go) in [
            ("all 34 in view", "board.fit()"),
            ("half size", "board.look(7, .5)"),
            ("full size", "board.look(7, 1)"),
        ] {
            self.js(&self.board, &format!("{go}; return ''")).await;
            pause(cx, 400).await;
            for kind in ["pan", "zoom"] {
                for hint in [false, true] {
                    if kind == "zoom" && place == "full size" {
                        continue;
                    }
                    let r = self
                        .json(&self.board, &format!("board.run('{kind}', 2500, {hint})"))
                        .await;
                    let passed = r["fps"].as_f64().unwrap_or(0.) >= 50.
                        && r["p95"].as_f64().unwrap_or(999.) <= 34.;
                    let name = format!(
                        "{kind}, {place}, {}",
                        if hint { "kept picture" } else { "always sharp" }
                    );
                    if hint {
                        info(&name, &r)
                    } else {
                        self.check(&name, passed, &r)
                    }
                    if kind == "zoom" {
                        pause(cx, 300).await;
                    }
                }
            }
        }

        // The trackpad moves the board, and how late the app hears of it.
        self.js(&self.board, "board.look(7, .5); return ''").await;
        self.messages.borrow_mut().clear();
        let at = self.board.in_window(400., 400.);
        for _ in 0..60 {
            mac::wheel(&self.window, at, -4, -6, self.mtm);
            pause(cx, 8).await;
        }
        pause(cx, 300).await;
        let mut late = self
            .messages
            .borrow()
            .iter()
            .filter_map(|m| {
                Some(m.received - serde_json::from_str::<Value>(&m.body).ok()?["at"].as_f64()?)
            })
            .collect::<Vec<_>>();
        late.sort_by(f64::total_cmp);
        if let (Some(middle), Some(worst)) = (late.get(late.len() / 2), late.last()) {
            info(
                "the app hears of a move after",
                format!("{middle:.1} ms, at worst {worst:.1} ms"),
            );
        }
        let moved = self
            .json(
                &self.board,
                "({x: board.x, y: board.y, wheels: board.wheels})",
            )
            .await;
        self.check(
            "the trackpad pans the board",
            moved["wheels"].as_i64().unwrap_or(0) > 10,
            &moved,
        );
        let mut built = false;
        for (by, phase) in [(0., 1), (0.1, 2), (0.1, 2), (0.1, 2), (0., 4)] {
            built = mac::pinch(&self.window, at, by, phase, self.mtm);
            pause(cx, 30).await;
        }
        pause(cx, 200).await;
        info(
            "pinch",
            format!(
                "event built {built}, page got {}",
                self.json(&self.board, "board.gestures").await
            ),
        );

        // Pick, from a real click to the app's right column.
        self.js(&self.board, "board.look(5, .5); return ''").await;
        pause(cx, 200).await;
        self.messages.borrow_mut().clear();
        let (x, y) = (40. + 300. * 0.5, 40. + 40. * 0.5);
        let start = Instant::now();
        mac::click(&self.window, self.board.in_window(x, y));
        let picked = loop {
            let found = self
                .messages
                .borrow()
                .iter()
                .find(|m| m.body.contains("\"picked\""))
                .map(|m| m.body.clone());
            if found.is_some() || start.elapsed() > Duration::from_secs(2) {
                break found.unwrap_or_default();
            }
            pause(cx, 1).await;
        };
        let took = start.elapsed().as_millis();
        let hit = serde_json::from_str::<Value>(&picked).unwrap_or_default()["hit"].clone();
        self.check(
            "a click picks the element under it",
            hit["tag"] == "h1" && hit["frame"] == 5,
            format!("{hit} in {took} ms"),
        );
        let label = hit.to_string();
        self.update(cx, |s, _| {
            s.picked = label;
            s.cursor = Some((700., 300.));
        });
        pause(cx, 300).await;
        if let Some(picture) = self.picture("4-board-picked") {
            let tag = picture.at(&self.window, 702., 312.);
            self.check(
                "a bot's cursor shows over the board",
                close(tag, [255, 0, 85]),
                format!("{tag:?}"),
            );
        }

        // Change it from the app, then type into it, then read the HTML back.
        let path = hit["path"].as_str().unwrap_or("").to_owned();
        let moved = self
            .json(
                &self.board,
                &format!("board.ask(5, 'move', {{path: '{path}', dx: 12, dy: 4}})"),
            )
            .await;
        let focus = self.json(&self.board, &format!("(glass.style.pointerEvents = 'none', board.frames[5].el.focus(), board.ask(5, 'edit', {{path: '{path}'}}))")).await;
        for (key, code) in WORD {
            mac::key(&self.window, key, code, false);
            pause(cx, 40).await;
        }
        pause(cx, 200).await;
        let start = Instant::now();
        let saved = self.json(&self.board, "board.ask(5, 'commit')").await;
        let html = saved["html"].as_str().unwrap_or("");
        self.check(
            "typing in a frame ends up in its HTML",
            saved["text"] == "mint"
                && html.contains("translate: 12px 4px")
                && html.contains(">mint</h1>"),
            format!(
                "text {}, {} KB back in {} ms, moved {moved}, focus {focus}",
                saved["text"],
                html.len() / 1024,
                start.elapsed().as_millis()
            ),
        );
        self.js(&self.board, "glass.style.pointerEvents = ''; return ''")
            .await;

        let start = Instant::now();
        let png = self.board.snapshot(1600.).await.ok().flatten();
        self.check(
            "the board can be pictured for the bot",
            png.is_some(),
            format!(
                "{} KB in {} ms",
                png.as_ref().map_or(0, Vec::len) / 1024,
                start.elapsed().as_millis()
            ),
        );

        // What it costs.
        for (name, web) in [("page", self.page.clone()), ("board", self.board.clone())] {
            if let Some(pid) = web.process() {
                info(&format!("{name} process"), usage(pid));
            }
        }
        info("this process", usage(std::process::id() as i32));
        self.js(&self.board, "board.fit(); return ''").await;
        pause(cx, 2500).await;
        if let Some(pid) = self.board.process() {
            info(
                "board process, left alone with 30 frames animating nothing",
                usage(pid),
            );
        }
        self.update(cx, |s, _| s.showing_board = false);
        pause(cx, 300).await;
        self.update(cx, |s, _| s.showing_board = true);
        pause(cx, 300).await;
        let still = self.json(&self.board, "board.frames.length").await;
        self.check(
            "the board survives being hidden and shown",
            still == 34,
            &still,
        );
        self.picture("5-board-again");
    }
}

fn usage(pid: i32) -> String {
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd)
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let pid = pid.to_string();
    let ps = run("/bin/ps", &["-o", "rss=,%cpu=", "-p", &pid]);
    let footprint = run("/usr/bin/footprint", &["-p", &pid]);
    let footprint = footprint
        .lines()
        .find(|l| l.contains("Footprint:"))
        .unwrap_or("")
        .trim()
        .to_owned();
    let mut parts = ps.split_whitespace();
    let mb = parts
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024;
    format!(
        "{mb} MB resident, {}% CPU, {footprint}",
        parts.next().unwrap_or("?")
    )
}

/// Counts what reaches a port on this machine.
fn listen() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let port = listener.local_addr().expect("its address").port();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let seen = hits.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            stream
                .set_read_timeout(Some(Duration::from_millis(300)))
                .ok();
            let mut start = [0; 60];
            let n = stream.read(&mut start).unwrap_or(0);
            seen.lock().unwrap().push(
                String::from_utf8_lossy(&start[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned(),
            );
        }
    });
    (port, hits)
}

fn board_html() -> String {
    let samples: [(&str, u32, u32); 4] = [
        (include_str!("../web/fixture-hero.svg"), 0, 0),
        (include_str!("../web/dashboard.svg"), 0, 0),
        (include_str!("../web/mobile.svg"), 0, 0),
        (include_str!("../web/landing-class.svg"), 0, 0),
    ];
    let side = |svg: &str, name: &str| {
        let tag = &svg[svg.find("<svg").unwrap_or(0)..];
        let tag = &tag[..tag.find('>').unwrap_or(0)];
        tag.split(&format!(" {name}=\""))
            .nth(1)
            .and_then(|v| v.split('"').next())
            .and_then(|v| v.parse::<f64>().ok())
    };
    let samples = samples.map(|(svg, ..)| {
        let svg = &svg[svg.find("<svg").unwrap_or(0)..];
        serde_json::json!({ "src": svg, "w": side(svg, "width").unwrap_or(1440.), "h": side(svg, "height").unwrap_or(900.) })
    });
    let samples = serde_json::to_string(&samples)
        .expect("plain data")
        .replace("</", "<\\/");
    include_str!("../web/board.html").replace("/*SVGS*/[]", &samples)
}

pub fn run() {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "/tmp/web-embed-spike".into()),
    );
    std::fs::create_dir_all(&out).expect("a folder for the pictures");
    // Never outstay the check, whatever hangs.
    static ALIVE: AtomicUsize = AtomicUsize::new(0);
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(150));
        println!(
            "FAIL  still running after 150 s ({})",
            ALIVE.load(Ordering::Relaxed)
        );
        std::process::exit(2);
    });
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new("cmd-s", Save, None)]);
        let bounds = Bounds::new(point(px(60.), px(60.)), size(px(WIDE), px(HIGH)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let mtm = MainThreadMarker::new().expect("GPUI tasks run on the main thread");
            let rules = mac::rules(mtm)
                .await
                .ok()
                .flatten()
                .expect("the content rules compile");
            let (sender, mut incoming) = mpsc::unbounded();
            let agent = include_str!("../web/agent.js");
            let page = Web::new(mtm, &rules, agent, sender.clone());
            let board = Web::new(mtm, &rules, agent, sender);
            let views = (page.clone(), board.clone());
            let handle = cx
                .open_window(options, |window, cx| {
                    // SAFETY: both are live views on the main thread, in no other window.
                    let embed = |web: &Web, window: &mut Window, cx: &mut App| {
                        let view = unsafe {
                            NativeView::new(NonNull::from(&*web.view).cast(), window, cx)
                        }
                        .expect("this window takes native views");
                        view.reserve_action::<Save>();
                        view
                    };
                    let page = embed(&views.0, window, cx);
                    let board = embed(&views.1, window, cx);
                    cx.new(|_| Spike {
                        page,
                        board,
                        showing_board: false,
                        left: LEFT,
                        menu: false,
                        menu_clicks: 0,
                        saves: 0,
                        picked: String::new(),
                        cursor: None,
                    })
                })
                .expect("the window opens");
            println!("PASS  the web views join the window");
            cx.update(|cx| cx.activate(true));
            let messages: Shared = Rc::default();
            let kept = messages.clone();
            cx.spawn(async move |_| {
                while let Some(message) = incoming.next().await {
                    kept.borrow_mut().push(message);
                }
            })
            .detach();
            handle
                .update(cx, |_, window, cx| {
                    let spike = cx.entity();
                    window
                        .spawn(cx, async move |cx| {
                            pause(cx, 800).await;
                            let window = page.window().expect("the page is in the window");
                            window.orderFrontRegardless();
                            let mut run = Run {
                                spike,
                                page,
                                board,
                                window,
                                messages,
                                out,
                                mtm,
                                failed: 0,
                            };
                            run.everything(cx).await;
                            std::process::exit(i32::from(run.failed > 0));
                        })
                        .detach();
                })
                .expect("the window is open");
        })
        .detach();
    });
}

fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..4 {
            let on = i <= part.len();
            out.push(if on {
                SET[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}
