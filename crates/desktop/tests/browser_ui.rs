//! Visual UI smoke test for the Built-in Browser: loads a live local HTTP page in Chromium (CEF),
//! places element-anchored comment pins, opens Draft (`@mention`) and Mini-thread popovers,
//! triggers the batch bar, switches to Expanded Dark + Phone viewport, and saves composited PNGs.
//!
//! Run on macOS with:
//! `RUSHDINO_BROWSER_SHOTS=<dir> cargo test --features visual-snapshot --test browser_ui -- --nocapture`

#[cfg(target_os = "macos")]
#[path = "support/web.rs"]
mod web;

#[cfg(target_os = "macos")]
mod native {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use axum::{Router, response::Html, routing::get};
    use gpui::{AppContext as _, Entity, VisualTestAppContext, px, size};
    use gpui_component::Root;
    use image::{Rgba, RgbaImage};
    use rushdino_desktop::{
        assets::RushAssets,
        browser::PickedPoint,
        fonts,
        models::{AgentSummary, ChatMessage, ChatRole, HealthResponse},
        shell::RootShell,
        state::{AppState, ServerStatus},
        theme::{self, AppearancePreference},
        views::BrowserPane,
    };

    use crate::web::turn;

    const DEMO_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Acme Pricing</title>
<style>
  * { box-sizing: border-box; margin: 0; }
  body {
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
    background: #f8fafc; color: #0f172a; padding: 32px 28px;
  }
  header { display: flex; justify-content: space-between; align-items: center; margin-bottom: 28px; }
  .brand { font-weight: 600; font-size: 16px; letter-spacing: -0.02em; }
  nav a { color: #475569; text-decoration: none; font-size: 13px; margin-left: 16px; }
  h1 { font-size: 32px; letter-spacing: -0.03em; margin-bottom: 8px; }
  .sub { color: #475569; font-size: 15px; margin-bottom: 24px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 16px; }
  .pricing-card {
    background: #ffffff; border: 1px solid #e2e8f0; border-radius: 14px;
    padding: 20px; box-shadow: 0 1px 2px rgba(15, 23, 42, 0.04);
  }
  .pricing-card.pro { border-color: #2563eb; box-shadow: 0 8px 24px rgba(37, 99, 235, 0.12); }
  .tier { font-size: 13px; font-weight: 600; color: #64748b; text-transform: uppercase; letter-spacing: 0.04em; }
  .price { font-size: 36px; font-weight: 600; margin: 10px 0 4px; letter-spacing: -0.03em; }
  .meta { font-size: 13px; color: #64748b; margin-bottom: 16px; }
  ul { list-style: none; padding: 0; margin: 0 0 20px; font-size: 13px; color: #334155; }
  li { padding: 4px 0; }
  .cta-primary {
    display: inline-flex; width: 100%; justify-content: center; align-items: center;
    height: 36px; border: 0; border-radius: 999px;
    background: #2563eb; color: #ffffff; font-size: 13px; font-weight: 500;
  }
  .cta-secondary {
    display: inline-flex; width: 100%; justify-content: center; align-items: center;
    height: 36px; border: 1px solid #cbd5e1; border-radius: 999px;
    background: #ffffff; color: #0f172a; font-size: 13px; font-weight: 500;
  }
</style>
</head>
<body>
  <header>
    <div class="brand">Acme Cloud</div>
    <nav><a href="#">Features</a><a href="#">Pricing</a><a href="#">Docs</a></nav>
  </header>
  <h1>Simple pricing for teams</h1>
  <p class="sub">Start free and scale when your agents need more capacity.</p>
  <div class="grid">
    <div class="pricing-card">
      <div class="tier">Starter</div>
      <div class="price">$0</div>
      <div class="meta">Up to 3 bots</div>
      <ul><li>Local workspace</li><li>Built-in browser</li><li>Community support</li></ul>
      <button class="cta-secondary">Start Free</button>
    </div>
    <div class="pricing-card pro">
      <div class="tier">Pro</div>
      <div class="price">$29</div>
      <div class="meta">Per workspace, billed monthly</div>
      <ul><li>Unlimited bots &amp; groups</li><li>Pinned web feedback</li><li>Priority queues</li></ul>
      <button class="cta-primary">Upgrade to Pro</button>
    </div>
  </div>
  <script>
    setTimeout(() => {
      throw new Error("ResizeObserver loop limit exceeded in pricing table");
    }, 80);
  </script>
</body>
</html>"##;

    fn start_demo_server() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let app = Router::new().route("/pricing", get(|| async { Html(DEMO_HTML) }));
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(async move {
                    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                    axum::serve(listener, app).await.unwrap();
                });
        });
        format!("http://{addr}/pricing")
    }

    fn settle(cx: &mut VisualTestAppContext, window: gpui::AnyWindowHandle) {
        for _ in 0..4 {
            rushdino_desktop::browser::pump_events();
            turn();
            cx.advance_clock(Duration::from_millis(60));
            cx.run_until_parked();
            let _ = cx.update_window(window, |_, w, app| w.simulate_next_frame(app));
        }
    }

    fn alpha_blend(dst: Rgba<u8>, src: Rgba<u8>) -> Rgba<u8> {
        let sa = f32::from(src[3]) / 255.0;
        let da = f32::from(dst[3]) / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 0.0001 {
            return Rgba([0, 0, 0, 0]);
        }
        let ch = |s: u8, d: u8| -> u8 {
            ((f32::from(s) * sa + f32::from(d) * da * (1.0 - sa)) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgba([
            ch(src[0], dst[0]),
            ch(src[1], dst[1]),
            ch(src[2], dst[2]),
            255,
        ])
    }

    /// Captures GPUI's offscreen frame and composites the live `WKWebView` PNG behind any
    /// transparent `NativeView` cutout so the saved PNG reflects the real macOS window.
    fn save_composited(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
        pane: &Entity<BrowserPane>,
        out_path: &Path,
    ) {
        settle(cx, window);
        let mut gpui_img: RgbaImage = cx.capture_screenshot(window).unwrap();
        let (gw, gh) = (gpui_img.width(), gpui_img.height());
        let scale = f64::from(gw) / 1280.0;

        // Find the transparent NativeView hole left by GPUI's Metal renderer.
        let mut min_x = gw;
        let mut min_y = gh;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        for y in 0..gh {
            for x in 0..gw {
                if gpui_img.get_pixel(x, y)[3] < 245 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        let hole_dims = (min_x <= max_x && min_y <= max_y)
            .then(|| ((max_x - min_x + 1).max(1), (max_y - min_y + 1).max(1)));
        if let Some((hw, hh)) = hole_dims {
            let _ = cx.update_window(window, |_, _, app| {
                pane.read(app)
                    .snapshot_set_webview_size(f64::from(hw) / scale, f64::from(hh) / scale);
            });
            settle(cx, window);
            gpui_img = cx.capture_screenshot(window).unwrap();
        }

        let web_rx = cx.update_window(window, |_, _, app| pane.read(app).snapshot_webview_png());
        if let Ok(Some(mut rx)) = web_rx {
            let deadline = Instant::now() + Duration::from_secs(5);
            let web_bytes = loop {
                rushdino_desktop::browser::pump_events();
                turn();
                if let Ok(Some(res)) = rx.try_recv() {
                    break res.ok();
                }
                if Instant::now() >= deadline {
                    break None;
                }
            };
            if let Some(bytes) = web_bytes
                && let Ok(web_img) = image::load_from_memory(&bytes)
                && let Some((hole_w, hole_h)) = hole_dims
            {
                let web_rgba = web_img.to_rgba8();
                let scaled = image::imageops::resize(
                    &web_rgba,
                    hole_w,
                    hole_h,
                    image::imageops::FilterType::Triangle,
                );
                for y in 0..hole_h {
                    for x in 0..hole_w {
                        let gx = min_x + x;
                        let gy = min_y + y;
                        let fg = *gpui_img.get_pixel(gx, gy);
                        if fg[3] < 255 {
                            let bg = *scaled.get_pixel(x, y);
                            gpui_img.put_pixel(gx, gy, alpha_blend(bg, fg));
                        }
                    }
                }
            }
        }
        gpui_img.save(out_path).unwrap();
        println!("saved {}", out_path.display());
    }

    fn make_agent(id: &str, name: &str, is_main: bool) -> AgentSummary {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "slug": name.to_ascii_lowercase(),
            "isMain": is_main,
            "name": name,
            "description": if is_main { "Coordinator" } else { "Specialist" }
        }))
        .unwrap()
    }

    fn make_msg(id: &str, role: ChatRole, content: &str, ts: &str) -> ChatMessage {
        ChatMessage {
            id: id.to_owned(),
            role,
            content: content.to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some(ts.to_owned()),
            trace_id: None,
        }
    }

    fn make_point(
        url: &str,
        selector: &str,
        tag: &str,
        label: &str,
        rect: [f64; 4],
    ) -> PickedPoint {
        PickedPoint {
            url: url.to_owned(),
            title: "Acme Pricing".to_owned(),
            selector: selector.to_owned(),
            tag: tag.to_owned(),
            label: label.to_owned(),
            text: label.to_owned(),
            aria_label: String::new(),
            styles: BTreeMap::from([
                ("background-color".to_owned(), "rgb(37, 99, 235)".to_owned()),
                ("height".to_owned(), format!("{}px", rect[3] as i32)),
            ]),
            rect,
            rel: [0.5, 0.5],
            doc: [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0],
            viewport: [640, 740],
            region: None,
        }
    }

    pub fn run() {
        rushdino_desktop::browser::init_runtime().expect("CEF runtime failed to initialize");
        let out_dir = std::env::var_os("RUSHDINO_BROWSER_SHOTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("rushdino-browser-shots"));
        std::fs::create_dir_all(&out_dir).unwrap();
        let pins_tmp = tempfile::tempdir().unwrap();
        let pins_path = pins_tmp.path().join("browser_pins.json");

        let url = start_demo_server();
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );

        let app_state = cx.update(|app| {
            fonts::register_fonts(app).unwrap();
            gpui_component::init(app);
            markdown_editor::init(app);
            theme::init_theme(app);
            app.bind_keys(rushdino_desktop::app_menu::key_bindings());
            app.new(|cx| {
                let mut s = AppState::new_idle();
                let health = HealthResponse {
                    status: "ok".to_owned(),
                    version: Some("0.1.10".to_owned()),
                    provider: Some("openai".to_owned()),
                    chat_ready: Some(true),
                    connection_required: Some(false),
                    uptime_secs: Some(120),
                    effective_profile_id: None,
                    runtime_unavailable_error: None,
                    service: Some("rushdino".to_owned()),
                    server_name: Some("Studio Mac".to_owned()),
                    api_version: Some(2),
                    min_client_api_version: Some(2),
                    api_level: Some(rushdino_desktop::client::backend::DESKTOP_API_LEVEL),
                };
                s.health = Some(health.clone());
                s.server_status = ServerStatus::Ready(health);
                s.feed_connected = true;
                s.agents = vec![
                    make_agent("main", "Dino", true),
                    make_agent("frontend", "Frontend", false),
                    make_agent("designer", "Designer", false),
                ];
                s.messages = Arc::new(vec![
                    make_msg(
                        "m1",
                        ChatRole::User,
                        "Start the pricing page and let me review it here.",
                        "2026-12-26T04:00:00Z",
                    ),
                    make_msg(
                        "m2",
                        ChatRole::Assistant,
                        &format!(
                            "The pricing preview is live at [Acme Pricing]({url}). Click any element with the comment tool to send pinned feedback."
                        ),
                        "2026-12-26T04:00:08Z",
                    ),
                ]);
                s.messages_loaded = true;
                s.browser_open = true;
                s.browser_expanded = false;
                s.browser_width_ratio = 0.52;
                s.browser_pending_url = Some(url.clone());
                s.set_appearance(AppearancePreference::Light, None, cx);
                s
            })
        });

        let app_state_for_shell = app_state.clone();
        let shell_slot: Rc<RefCell<Option<Entity<RootShell>>>> = Rc::new(RefCell::new(None));
        let slot_clone = shell_slot.clone();
        let window: gpui::AnyWindowHandle = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), move |w, app| {
                let shell = app.new(|cx| RootShell::new(app_state_for_shell.clone(), w, cx));
                *slot_clone.borrow_mut() = Some(shell.clone());
                app.new(|cx| Root::new(shell, w, cx))
            })
            .unwrap()
            .into();

        // Wait for BrowserPane + WKWebView to finish loading the local demo page and error.
        let pane = {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                settle(&mut cx, window);
                let found = cx.update(|app| shell_slot.borrow().as_ref()?.read(app).browser_pane());
                if let Some(pane) = found {
                    pane.update(&mut cx, |p, cx| {
                        p.snapshot_use_temp_pins(pins_path.clone());
                        p.snapshot_set_groups(
                            vec![
                                ("grp-web".to_owned(), "Web Team".to_owned()),
                                ("grp-launch".to_owned(), "Launch Review".to_owned()),
                            ],
                            cx,
                        );
                    });
                    break pane;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for BrowserPane"
                );
            }
        };

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            settle(&mut cx, window);
            let (loaded, errs) = cx.update(|app| {
                let p = pane.read(app);
                (p.snapshot_is_loaded(), p.snapshot_error_count())
            });
            if loaded && errs >= 1 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for live page load (loaded={loaded}, errs={errs})"
            );
        }

        // Pre-size WKWebView to the real Split pane dimensions so pins and snapshots match 1:1.
        let _ = cx.update_window(window, |_, _, app| {
            pane.read(app).snapshot_set_webview_size(511.0, 748.0);
        });
        // 1. Split live view (Chat left + Built-in Browser right with live error badge).
        save_composited(
            &mut cx,
            window,
            &pane,
            &out_dir.join("01_split_live_page.png"),
        );

        // 2. Pick primary CTA button -> Draft pin popover with annotated screenshot + @mention list.
        let pin1_id = cx
            .update_window(window, |_, w, app| {
                pane.update(app, |p, cx| {
                    p.snapshot_pick_point(
                        make_point(
                            &url,
                            "button.cta-primary",
                            "button",
                            "Upgrade to Pro",
                            [284.0, 326.0, 180.0, 36.0],
                        ),
                        w,
                        cx,
                    );
                    p.snapshot_set_draft_text("Make the CTA taller and check contrast @", w, cx);
                    p.snapshot_active_pin_id().unwrap()
                })
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cx.update(|app| pane.read(app).snapshot_pin_has_screenshot(&pin1_id)) {
            settle(&mut cx, window);
            if Instant::now() >= deadline {
                break;
            }
        }
        save_composited(
            &mut cx,
            window,
            &pane,
            &out_dir.join("02_draft_pin_popover.png"),
        );

        // 3. Keep draft #1, pick pricing card & keep draft #2 -> Batch Bar.
        cx.update_window(window, |_, w, app| {
            pane.update(app, |p, cx| {
                p.snapshot_keep_open_draft(cx);
                p.snapshot_pick_point(
                    make_point(
                        &url,
                        "div.pricing-card.pro",
                        "div",
                        "Pro $29",
                        [260.0, 150.0, 224.0, 230.0],
                    ),
                    w,
                    cx,
                );
                p.snapshot_set_draft_text("Soften the blue border shadow slightly.", w, cx);
                p.snapshot_keep_open_draft(cx);
            });
        })
        .unwrap();
        save_composited(&mut cx, window, &pane, &out_dir.join("03_batch_bar.png"));

        // 4. Mini-thread popover on pin #1 with a Markdown reply from Frontend.
        cx.update_window(window, |_, w, app| {
            pane.update(app, |p, cx| {
                p.snapshot_open_replied_thread(
                    &pin1_id,
                    "frontend",
                    "Frontend",
                    "Updated `.cta-primary` to **44px height** with `#1d4ed8` hover contrast (ratio 6.7:1).\n\nReload to check the spacing on both plans.",
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        save_composited(
            &mut cx,
            window,
            &pane,
            &out_dir.join("04_minithread_popover.png"),
        );

        // 5. Expanded full-width browser in Dark mode + Phone viewport preset.
        cx.update_window(window, |_, _, app| {
            pane.update(app, |p, cx| {
                p.snapshot_keep_open_draft(cx);
                p.snapshot_set_phone_viewport(cx);
            });
            app_state.update(app, |s, cx| {
                s.set_browser_expanded(true, cx);
                s.set_appearance(AppearancePreference::Dark, None, cx);
                cx.notify();
            });
        })
        .unwrap();
        save_composited(
            &mut cx,
            window,
            &pane,
            &out_dir.join("05_expanded_mobile_dark.png"),
        );

        println!("browser_ui: ok -> {}", out_dir.display());
        drop(pane);
        drop(shell_slot);
        drop(cx);
        rushdino_desktop::browser::shutdown();
    }
}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
