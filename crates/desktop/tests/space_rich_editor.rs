//! Native GPUI file-window regression. Run on macOS with
//! `cargo test --features visual-snapshot --test space_rich_editor -- --nocapture`.
#[cfg(target_os = "macos")]
mod native {

    use gpui::{AppContext as _, Modifiers, VisualTestAppContext, point, px};
    use rushdino_desktop::{assets::RushAssets, client::ApiClient, fonts, state::AppState, theme};
    use serde_json::{Value, json};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    struct Fixture {
        url: String,
        state: Arc<Mutex<(String, Vec<Value>, usize)>>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl Fixture {
        fn new(original: &str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let state = Arc::new(Mutex::new((original.to_owned(), Vec::new(), 0)));
            let stop = Arc::new(AtomicBool::new(false));
            let (data, done) = (state.clone(), stop.clone());
            let thread = thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let data = data.clone();
                            thread::spawn(move || {
                                stream
                                    .set_read_timeout(Some(Duration::from_secs(2)))
                                    .unwrap();
                                let mut bytes = Vec::new();
                                let mut buf = [0; 4096];
                                let (end, length) = loop {
                                    let n = match stream.read(&mut buf) {
                                        Ok(n) => n,
                                        Err(_) => return,
                                    };
                                    if n == 0 {
                                        break (0, 0);
                                    }
                                    bytes.extend_from_slice(&buf[..n]);
                                    if let Some(pos) =
                                        bytes.windows(4).position(|w| w == b"\r\n\r\n")
                                    {
                                        let headers = String::from_utf8_lossy(&bytes[..pos]);
                                        let len = headers
                                            .lines()
                                            .find_map(|l| {
                                                l.to_ascii_lowercase()
                                                    .strip_prefix("content-length:")
                                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                            })
                                            .unwrap_or(0);
                                        if bytes.len() >= pos + 4 + len {
                                            break (pos + 4, len);
                                        }
                                    }
                                };
                                if end == 0 {
                                    return;
                                }
                                let first = String::from_utf8_lossy(&bytes[..end]);
                                let line = first.lines().next().unwrap_or("");
                                let answer = if line.starts_with("GET /api/spaces/space/file?") {
                                    let mut s = data.lock().unwrap();
                                    s.2 += 1;
                                    json!({"kind":"doc","file":{"path":"Note.md","content":s.0,"modifiedAt":"v1","knowledgeRevision":"pinned-v1"}})
                                } else if line.starts_with("POST /api/spaces/space/knowledge/save ")
                                {
                                    let body: Value =
                                        serde_json::from_slice(&bytes[end..end + length]).unwrap();
                                    let mut s = data.lock().unwrap();
                                    s.0 = body["content"].as_str().unwrap().to_owned();
                                    s.1.push(body);
                                    json!({"revision":"pinned-v2"})
                                } else if line.contains("/files/open")
                                    || line.contains("/files/detail")
                                {
                                    json!({"file":{"id":"file","spaceId":"space","path":"Note.md","kind":"doc","conversationId":""}})
                                } else {
                                    json!({"items":[]})
                                };
                                let body = answer.to_string();
                                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => panic!("fixture server: {e}"),
                    }
                }
            });
            Self {
                url,
                state,
                stop,
                thread: Some(thread),
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.thread.take().unwrap().join();
        }
    }

    fn pump(cx: &mut VisualTestAppContext, window: gpui::AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
            .unwrap();
        cx.run_until_parked();
    }
    fn wait_for(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
        condition: impl Fn() -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for file API");
            pump(cx, window);
            thread::sleep(Duration::from_millis(10));
        }
        pump(cx, window);
    }
    fn click(cx: &mut VisualTestAppContext, window: gpui::AnyWindowHandle, x: f32, y: f32) {
        let at = point(px(x), px(y));
        cx.simulate_mouse_move(window, at, None, Modifiers::default());
        cx.simulate_click(window, at, Modifiers::default());
        pump(cx, window);
    }

    fn editor_pixels(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
    ) -> image::RgbaImage {
        let screenshot = cx.capture_screenshot(window).unwrap();
        // Exclude the clicked header controls and unrelated team pane.
        image::imageops::crop_imm(&screenshot, 0, 90, 930, 240).to_image()
    }

    pub fn run() {
        let header = "---\r\ntype: note\r\nx-team: [한글, dữ liệu] # preserve\r\n---\r\n";
        let original = &format!("{header}Title\r\n=====\r\n\r\n* __One__\r\n* Two\r\n");
        let fixture = Fixture::new(original);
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
                s.api = Some(Arc::new(
                    ApiClient::new(&fixture.url, &"00".repeat(32)).unwrap(),
                ));
                s
            })
        });
        cx.update(|app| state.update(app, |s, cx| s.open_file_window("space", "Note.md", cx)));
        cx.run_until_parked();
        let window =
            cx.update(|app| state.read(app).file_windows[&("space".into(), "Note.md".into())]);
        wait_for(&mut cx, window, || fixture.state.lock().unwrap().2 > 0);
        let formatted = editor_pixels(&mut cx, window);
        // Each click must visibly change the window, so a moved hit target cannot give a false pass.
        click(&mut cx, window, 790.0, 65.0);
        let source = editor_pixels(&mut cx, window);
        assert!(formatted != source, "Markdown source must open");
        click(&mut cx, window, 790.0, 65.0);
        let formatted_again = editor_pixels(&mut cx, window);
        assert!(source != formatted_again, "formatted editor must reopen");
        click(&mut cx, window, 890.0, 65.0);
        let preview = editor_pixels(&mut cx, window);
        assert!(formatted_again != preview, "preview must open");
        click(&mut cx, window, 890.0, 65.0);
        assert!(
            preview != editor_pixels(&mut cx, window),
            "Edit must reopen the editor"
        );
        // Switching views without editing must not write normalized bytes.
        cx.simulate_keystrokes(window, "cmd-s");
        pump(&mut cx, window);
        assert_eq!(&fixture.state.lock().unwrap().0, original);
        assert!(
            fixture.state.lock().unwrap().1.is_empty(),
            "switching views must not dirty the document"
        );
        // Replace with plain text, select it, and use the standard bold shortcut.
        click(&mut cx, window, 110.0, 150.0);
        cx.simulate_keystrokes(window, "cmd-a");
        cx.simulate_input(window, "Typed phrase");
        cx.simulate_keystrokes(window, "cmd-a cmd-b cmd-s");
        wait_for(&mut cx, window, || {
            !fixture.state.lock().unwrap().1.is_empty()
        });
        let s = fixture.state.lock().unwrap();
        assert_eq!(s.0, format!("{header}**Typed phrase**\r\n"));
        assert_eq!(s.1.len(), 1);
        assert_eq!(s.1[0]["expectedRevision"], "pinned-v1");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
