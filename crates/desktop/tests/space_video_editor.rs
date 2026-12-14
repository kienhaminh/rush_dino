//! Native editor export smoke test (macOS):
//! cargo test --features visual-snapshot --test space_video_editor -- --nocapture
#[cfg(target_os = "macos")]
mod native {
    use gpui::{AppContext as _, Modifiers, VisualTestAppContext, point, px};
    use rushdino_desktop::{assets::RushAssets, client::ApiClient, fonts, state::AppState, theme};
    use rushdino_video::Project;
    use serde_json::{Value, json};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::Path,
        process::Command,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    struct State {
        project: String,
        writes: Vec<Value>,
        reads: usize,
        trees: usize,
        downloads: Vec<String>,
    }
    struct Fixture {
        url: String,
        state: Arc<Mutex<State>>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl Fixture {
        fn new(project: String, media: Vec<u8>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let state = Arc::new(Mutex::new(State {
                project,
                writes: vec![],
                reads: 0,
                trees: 0,
                downloads: vec![],
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let (data, done, media) = (state.clone(), stop.clone(), Arc::new(media));
            let thread = thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let (data, media) = (data.clone(), media.clone());
                            thread::spawn(move || {
                                stream
                                    .set_read_timeout(Some(Duration::from_secs(2)))
                                    .unwrap();
                                let mut bytes = Vec::new();
                                let mut buf = [0; 8192];
                                let (end, length) = loop {
                                    let n = match stream.read(&mut buf) {
                                        Ok(n) => n,
                                        Err(_) => return,
                                    };
                                    if n == 0 {
                                        return;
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
                                let request = String::from_utf8_lossy(&bytes[..end]);
                                let line = request.lines().next().unwrap_or("");
                                let (content_type, body) = if line
                                    .starts_with("GET /api/spaces/space/download?")
                                {
                                    data.lock().unwrap().downloads.push(line.to_owned());
                                    ("video/mp4", media.as_ref().clone())
                                } else {
                                    let response = if line
                                        .starts_with("GET /api/spaces/space/file?")
                                        && line.contains("path=words.srt")
                                    {
                                        json!({"kind":"other","file":{"path":"words.srt","content":"1\n00:00:00,000 --> 00:00:01,400\nXin chào Việt Nam\n","modifiedAt":"s1"}})
                                    } else if line.starts_with("GET /api/spaces/space/file?") {
                                        let mut s = data.lock().unwrap();
                                        s.reads += 1;
                                        json!({"kind":"video","file":{"path":"Demo.rdvideo","content":s.project,"modifiedAt":format!("v{}", s.writes.len()+1)}})
                                    } else if line.starts_with("PUT /api/spaces/space/file ") {
                                        let body: Value =
                                            serde_json::from_slice(&bytes[end..end + length])
                                                .unwrap();
                                        let mut s = data.lock().unwrap();
                                        s.project = body["content"].as_str().unwrap().to_owned();
                                        s.writes.push(body);
                                        json!({"modifiedAt":format!("v{}", s.writes.len()+1)})
                                    } else if line.starts_with("GET /api/spaces/space/tree") {
                                        data.lock().unwrap().trees += 1;
                                        json!({"entries":[{"path":"Demo.rdvideo","kind":"video"},{"path":"source.mp4","kind":"footage","size":media.len(),"modifiedAt":"original"},{"path":"words.srt","kind":"other"}]})
                                    } else if line.contains("/files/open")
                                        || line.contains("/files/detail")
                                    {
                                        json!({"file":{"id":"file","spaceId":"space","path":"Demo.rdvideo","kind":"video","conversationId":""}})
                                    } else {
                                        json!({"items":[]})
                                    };
                                    ("application/json", response.to_string().into_bytes())
                                };
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(&body);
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
        cx.advance_clock(Duration::from_millis(15));
        cx.run_until_parked();
        cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
            .unwrap();
        cx.run_until_parked();
    }
    fn wait_for(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
        label: &str,
        mut condition: impl FnMut(&mut VisualTestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !condition(cx) {
            assert!(Instant::now() < deadline, "timed out waiting for {label}");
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
    fn command(program: &str, args: &[&str]) -> std::process::Output {
        let output = Command::new(program)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        assert!(
            output.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
    fn verify_video(path: &Path, portrait: bool, frames: u64) {
        let path = path.to_str().unwrap();
        let probe = command(
            "ffprobe",
            &[
                "-v",
                "error",
                "-show_entries",
                "format=duration:stream=codec_type,codec_name,width,height,avg_frame_rate,nb_frames,sample_rate",
                "-of",
                "json",
                path,
            ],
        );
        let metadata: Value = serde_json::from_slice(&probe.stdout).unwrap();
        let duration: f64 = metadata["format"]["duration"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            (duration - frames as f64 / 30.0).abs() < 0.025,
            "unexpected duration {duration}"
        );
        let stream = metadata["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["codec_type"] == "video")
            .expect("video stream");
        let width = stream["width"].as_u64().unwrap();
        let height = stream["height"].as_u64().unwrap();
        assert_eq!(
            (width, height),
            if portrait { (1080, 1920) } else { (1920, 1080) }
        );
        assert_eq!(stream["nb_frames"], frames.to_string());
        assert_eq!(stream["avg_frame_rate"], "30/1");
        assert_eq!(stream["codec_name"], "h264");
        assert!(
            metadata["streams"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["codec_name"] == "aac" && s["sample_rate"] == "48000")
        );
        let frame = command(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-ss",
                "1",
                "-i",
                path,
                "-frames:v",
                "1",
                "-vf",
                "crop=2:2,scale=1:1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ],
        );
        assert_eq!(frame.stdout.len(), 3);
        assert!(
            frame.stdout[0] > 150 && frame.stdout[1] < 80 && frame.stdout[2] < 80,
            "output must contain the red source frame: {:?}",
            frame.stdout
        );
    }
    pub fn run() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.mp4");
        command(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x320:r=30:d=2,drawbox=x=124:y=106:w=72:h=104:color=red:t=fill,drawbox=x=0:y=0:w=12:h=320:color=red:t=fill",
                "-f",
                "lavfi",
                "-i",
                "sine=f=660:d=2,volume=enable='between(t,0.7,1.1)':volume=0",
                "-pix_fmt",
                "yuv420p",
                "-y",
                source.to_str().unwrap(),
            ],
        );
        let project = serde_json::to_string(&Project::new("Demo")).unwrap();
        let fixture = Fixture::new(project, std::fs::read(source).unwrap());
        let output = dir.path().join("export.mp4");
        rushdino_desktop::views::file_window::snapshot::set_next_video_export(output.clone());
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
        cx.update(|app| state.update(app, |s, cx| s.open_file_window("space", "Demo.rdvideo", cx)));
        cx.run_until_parked();
        let window =
            cx.update(|app| state.read(app).file_windows[&("space".into(), "Demo.rdvideo".into())]);
        wait_for(&mut cx, window, "empty editor", |_| {
            let s = fixture.state.lock().unwrap();
            s.reads > 0 && s.trees > 0
        });
        assert!(
            Project::parse(&fixture.state.lock().unwrap().project)
                .unwrap()
                .clips
                .is_empty()
        );
        let snapshot = |cx: &mut VisualTestAppContext, name: &str| {
            if let Some(path) = std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT") {
                let path = std::path::PathBuf::from(path).with_file_name(name);
                cx.capture_screenshot(window).unwrap().save(path).unwrap();
            }
        };
        snapshot(&mut cx, "01-empty.png");
        click(&mut cx, window, 76.0, 194.0);
        wait_for(&mut cx, window, "source persisted", |_| {
            let s = fixture.state.lock().unwrap();
            Project::parse(&s.project).is_ok_and(|p| p.clips.len() == 1)
        });
        {
            let s = fixture.state.lock().unwrap();
            let project = Project::parse(&s.project).unwrap();
            assert_eq!(project.clips[0].path, "source.mp4");
            assert!(project.frames() >= 59 && project.frames() <= 60);
            assert!(!s.writes.is_empty());
            assert_eq!(s.writes[0]["path"], "Demo.rdvideo");
            assert_eq!(s.writes[0]["expectedModifiedAt"], "v1");
        }
        // Sample inside the video frame, away from loading text and controls.
        wait_for(&mut cx, window, "rendered preview frame", |cx| {
            let image = cx.capture_screenshot(window).unwrap();
            let pixel = image.get_pixel(650, 350).0;
            pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80
        });
        snapshot(&mut cx, "02-preview.png");
        click(&mut cx, window, 1210.0, 67.0);
        // The renderer publishes the destination atomically only after successful completion.
        wait_for(&mut cx, window, "export completion", |_| output.exists());
        assert!(
            fixture
                .state
                .lock()
                .unwrap()
                .downloads
                .iter()
                .any(|line| line.contains("path=source.mp4")),
            "export must fetch the Space media"
        );
        verify_video(&output, true, 60);
        pump(&mut cx, window);
        snapshot(&mut cx, "03-export.png");

        // Switch the export preset through the toolbar and render a second file.
        click(&mut cx, window, 136.0, 67.0);
        let landscape = dir.path().join("youtube.mp4");
        rushdino_desktop::views::file_window::snapshot::set_next_video_export(landscape.clone());
        click(&mut cx, window, 1210.0, 67.0);
        wait_for(&mut cx, window, "landscape export", |_| landscape.exists());
        verify_video(&landscape, false, 60);
        assert_eq!(
            fixture.state.lock().unwrap().downloads.len(),
            1,
            "preview and export should reuse the same version of the Space media"
        );
        // Fill and speed are saved in the document. Split halfway using the timeline.
        click(&mut cx, window, 448.0, 67.0);
        click(&mut cx, window, 1190.0, 204.0);
        wait_for(&mut cx, window, "retimed project", |_| {
            let s = fixture.state.lock().unwrap();
            Project::parse(&s.project).is_ok_and(|p| p.fill_frame && p.frames() == 46)
        });
        click(&mut cx, window, 640.0, 730.0);
        snapshot(&mut cx, "04-cut.png");
        click(&mut cx, window, 104.0, 622.0);
        wait_for(&mut cx, window, "split saved", |_| {
            let s = fixture.state.lock().unwrap();
            Project::parse(&s.project).is_ok_and(|p| {
                p.clips.len() == 2 && p.clips[0].frames == 23 && p.clips[1].frames == 23
            })
        });
        click(&mut cx, window, 82., 259.);
        wait_for(&mut cx, window, "Vietnamese subtitles imported", |_| {
            let s = fixture.state.lock().unwrap();
            Project::parse(&s.project).is_ok_and(|p| {
                p.captions
                    .first()
                    .is_some_and(|c| c.text == "Xin chào Việt Nam")
            })
        });
        if std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT").is_some() {
            click(&mut cx, window, 86., 111.);
            cx.update_window(window, |_, w, app| {
                theme::apply_appearance(theme::AppearancePreference::Dark, Some(w), app);
            })
            .unwrap();
            wait_for(&mut cx, window, "refreshed landscape preview", |cx| {
                let image = cx.capture_screenshot(window).unwrap();
                let pixel = image.get_pixel(640, 320).0;
                pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80
            });
            snapshot(&mut cx, "05-landscape.png");
        }
        cx.update_window(window, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
        let reads = fixture.state.lock().unwrap().reads;
        cx.update(|app| state.update(app, |s, cx| s.open_file_window("space", "Demo.rdvideo", cx)));
        cx.run_until_parked();
        let reopened =
            cx.update(|app| state.read(app).file_windows[&("space".into(), "Demo.rdvideo".into())]);
        wait_for(&mut cx, reopened, "reopen saved timeline", |_| {
            fixture.state.lock().unwrap().reads > reads
        });
        let retimed = dir.path().join("retimed.mp4");
        rushdino_desktop::views::file_window::snapshot::set_next_video_export(retimed.clone());
        click(&mut cx, reopened, 1210.0, 67.0);
        wait_for(&mut cx, reopened, "retimed export", |_| retimed.exists());
        verify_video(&retimed, false, 46);
        // The red left-edge marker survives only when the square fills the frame.
        let corner = command(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-i",
                retimed.to_str().unwrap(),
                "-frames:v",
                "1",
                "-vf",
                "crop=2:2:2:2,scale=1:1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ],
        );
        assert!(corner.stdout[0] > 150);
        cx.update_window(reopened, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
        // Create the minimum supported window at its actual size. Native offscreen
        // resize events can be coalesced until after the test ends.
        let narrow: gpui::AnyWindowHandle = cx
            .open_offscreen_window(gpui::size(px(860.), px(520.)), move |w, app| {
                theme::apply_appearance(theme::AppearancePreference::Dark, Some(w), app);
                let view = rushdino_desktop::views::file_window::snapshot::video_window(
                    state,
                    ("space", "Demo.rdvideo"),
                    w,
                    app,
                );
                app.new(|cx| gpui_component::Root::new(view, w, cx))
            })
            .unwrap()
            .into();
        wait_for(&mut cx, narrow, "compact preview", |cx| {
            let image = cx.capture_screenshot(narrow).unwrap();
            let pixel = image.get_pixel(550, 190).0;
            let has_strip = (24..300).any(|x| image.get_pixel(x, 445).0[0] > 155);
            has_strip && pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80
        });
        let compact = cx.capture_screenshot(narrow).unwrap();
        assert_eq!(compact.dimensions(), (860, 520));
        click(&mut cx, narrow, 135., 110.);
        let inspector = cx.capture_screenshot(narrow).unwrap();
        assert!(compact.as_raw() != inspector.as_raw(), "clip tab must open");
        if let Some(path) = std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT") {
            let dir = std::path::PathBuf::from(path);
            compact.save(dir.with_file_name("06-compact.png")).unwrap();
            inspector.save(dir.with_file_name("07-clip.png")).unwrap();
        }
    }
}
#[cfg(target_os = "macos")]
fn main() {
    native::run();
}
#[cfg(not(target_os = "macos"))]
fn main() {}
