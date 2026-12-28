//! Native editor export smoke test (macOS):
//! cargo test --features visual-snapshot --test space_video_editor -- --nocapture
#[cfg(target_os = "macos")]
#[path = "support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use crate::my_space::MySpace;
    use gpui::{AppContext as _, Entity, Modifiers, MouseButton, VisualTestAppContext, point, px};
    use rushdino_desktop::{
        assets::RushAssets, fonts, models::spaces::FileKind, state::AppState, theme,
        views::file_page::snapshot::page,
    };
    use rushdino_retouch::sample::{Pose, paint};
    use rushdino_video::{Edit, Project, Retouch, RetouchTool};
    use serde_json::Value;
    use std::{
        path::Path,
        process::Command,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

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
    /// The test clip's red square shows at this point of the page.
    fn is_red(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
        x: f32,
        y: f32,
    ) -> bool {
        let scale = cx
            .update_window(window, |_, w, _| w.scale_factor())
            .unwrap();
        let shot = cx.capture_screenshot(window).unwrap();
        let [r, g, b, _] = shot.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        r > 150 && g < 80 && b < 80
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
    /// The file's page alone in a window of `size`.
    fn open(
        cx: &mut VisualTestAppContext,
        state: &Entity<AppState>,
        file: &str,
        size: gpui::Size<gpui::Pixels>,
    ) -> gpui::AnyWindowHandle {
        cx.open_offscreen_window(size, |w, app| {
            let page = page(state, (MySpace::ID, file), FileKind::Video, w, app);
            app.new(|cx| gpui_component::Root::new(page, w, cx))
        })
        .unwrap()
        .into()
    }
    pub fn run() {
        let dir = tempfile::tempdir().unwrap();
        let space = MySpace::link();
        let source = space.root.join("source.mp4");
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
        std::fs::write(space.root.join("Demo.rdvideo"), project).unwrap();
        std::fs::write(
            space.root.join("words.srt"),
            "1\n00:00:00,000 --> 00:00:01,400\nXin chào Việt Nam\n",
        )
        .unwrap();
        let saved = || Project::parse(&space.read("Demo.rdvideo"));
        let output = dir.path().join("export.mp4");
        rushdino_desktop::views::file_page::snapshot::set_next_video_export(output.clone());
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );
        // FFmpeg, Tokio and the audio worker wake real tasks. Without this
        // the test dispatcher resolves a backtrace under its lock on each
        // cross-thread wake, blocking clock advancement and frame delivery.
        cx.background_executor.allow_parking();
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
        let size = gpui::size(px(1280.0), px(800.0));
        let window = open(&mut cx, &state, "Demo.rdvideo", size);
        // The library lists the Space's media beside the empty stage.
        let loading = cx.capture_screenshot(window).unwrap();
        wait_for(&mut cx, window, "the Space's media", |cx| {
            cx.capture_screenshot(window).unwrap() != loading
        });
        assert!(saved().unwrap().clips.is_empty());
        let snapshot = |cx: &mut VisualTestAppContext, name: &str| {
            if let Some(path) = std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT") {
                let path = std::path::PathBuf::from(path).with_file_name(name);
                cx.capture_screenshot(window).unwrap().save(path).unwrap();
            }
        };
        snapshot(&mut cx, "01-empty.png");
        click(&mut cx, window, 77.0, 160.0);
        wait_for(&mut cx, window, "source persisted", |_| {
            saved().is_ok_and(|p| p.clips.len() == 1)
        });
        let project = saved().unwrap();
        assert_eq!(project.clips[0].path, "source.mp4");
        assert!(project.frames() >= 59 && project.frames() <= 60);
        // Sample inside the video frame, away from loading text and controls.
        wait_for(&mut cx, window, "rendered preview frame", |cx| {
            is_red(cx, window, 640.0, 310.0)
        });
        snapshot(&mut cx, "02-preview.png");
        // Two pointer positions in the same frame. The handle must follow both,
        // including when the mouse strays above the timeline during a drag.
        let scale = cx
            .update_window(window, |_, w, _| w.scale_factor())
            .unwrap();
        let handle = |cx: &mut VisualTestAppContext, x: f32| {
            cx.capture_screenshot(window)
                .unwrap()
                .get_pixel((x * scale) as u32, (696.0 * scale) as u32)
                .0
        };
        let start = point(px(26.), px(696.));
        cx.simulate_mouse_move(window, start, None, Modifiers::default());
        cx.simulate_mouse_down(window, start, MouseButton::Left, Modifiers::default());
        for (x, y) in [(650., 696.), (659., 620.)] {
            let before = handle(&mut cx, x);
            cx.simulate_mouse_move(
                window,
                point(px(x), px(y)),
                MouseButton::Left,
                Modifiers::default(),
            );
            pump(&mut cx, window);
            assert_ne!(handle(&mut cx, x), before, "playhead missed {x}");
        }
        cx.simulate_mouse_up(window, start, MouseButton::Left, Modifiers::default());
        pump(&mut cx, window);
        click(&mut cx, window, 1100.0, 26.0);
        // The renderer publishes the destination atomically only after successful completion.
        wait_for(&mut cx, window, "export completion", |_| output.exists());
        verify_video(&output, true, 60);
        pump(&mut cx, window);
        snapshot(&mut cx, "03-export.png");

        // Switch the shape through its menu and render a second file.
        click(&mut cx, window, 951.0, 602.0);
        click(&mut cx, window, 1000.0, 637.0);
        let landscape = dir.path().join("youtube.mp4");
        rushdino_desktop::views::file_page::snapshot::set_next_video_export(landscape.clone());
        click(&mut cx, window, 1100.0, 26.0);
        wait_for(&mut cx, window, "landscape export", |_| landscape.exists());
        verify_video(&landscape, false, 60);
        // Fill and speed are saved in the document. Split halfway using the timeline.
        click(&mut cx, window, 951.0, 602.0);
        click(&mut cx, window, 1000.0, 756.0);
        wait_for(&mut cx, window, "filled frame", |_| {
            saved().is_ok_and(|p| p.fill_frame)
        });
        click(&mut cx, window, 1174.0, 155.0);
        wait_for(&mut cx, window, "retimed project", |_| {
            saved().is_ok_and(|p| p.frames() == 46)
        });
        click(&mut cx, window, 642.0, 678.0);
        snapshot(&mut cx, "04-cut.png");
        click(&mut cx, window, 107.0, 646.0);
        wait_for(&mut cx, window, "split saved", |_| {
            saved().is_ok_and(|p| {
                p.clips.len() == 2 && p.clips[0].frames == 23 && p.clips[1].frames == 23
            })
        });
        click(&mut cx, window, 77.0, 216.0);
        wait_for(&mut cx, window, "Vietnamese subtitles imported", |_| {
            saved().is_ok_and(|p| {
                p.captions
                    .first()
                    .is_some_and(|c| c.text == "Xin chào Việt Nam")
            })
        });
        if std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT").is_some() {
            cx.update_window(window, |_, w, app| {
                theme::apply_appearance(theme::AppearancePreference::Dark, Some(w), app);
            })
            .unwrap();
            wait_for(&mut cx, window, "refreshed landscape preview", |cx| {
                is_red(cx, window, 640.0, 310.0)
            });
            snapshot(&mut cx, "05-landscape.png");
        }
        cx.update_window(window, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
        let reopened = open(&mut cx, &state, "Demo.rdvideo", size);
        wait_for(&mut cx, reopened, "reopen saved timeline", |cx| {
            is_red(cx, reopened, 640.0, 310.0)
        });
        let retimed = dir.path().join("retimed.mp4");
        rushdino_desktop::views::file_page::snapshot::set_next_video_export(retimed.clone());
        click(&mut cx, reopened, 1100.0, 26.0);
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
        cx.update(|app| {
            state.update(app, |s, cx| {
                s.set_appearance(theme::AppearancePreference::Dark, None, cx)
            });
        });
        let narrow = open(
            &mut cx,
            &state,
            "Demo.rdvideo",
            gpui::size(px(860.), px(520.)),
        );
        wait_for(&mut cx, narrow, "compact preview", |cx| {
            is_red(cx, narrow, 550.0, 190.0)
                && (24..300).any(|x| is_red(cx, narrow, x as f32, 481.0))
        });
        let compact = cx.capture_screenshot(narrow).unwrap();
        click(&mut cx, narrow, 190.0, 78.0);
        let inspector = cx.capture_screenshot(narrow).unwrap();
        assert!(compact.as_raw() != inspector.as_raw(), "clip tab must open");
        if let Some(path) = std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT") {
            let dir = std::path::PathBuf::from(path);
            compact.save(dir.with_file_name("06-compact.png")).unwrap();
            inspector.save(dir.with_file_name("07-clip.png")).unwrap();
        }
        cx.update_window(narrow, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
        retouch(&mut cx, &state, &space);
        long_timeline(&mut cx, &state, &space);
        // Visual tests drive the dispatcher manually. Surface any scheduling
        // violations a regular GPUI test would have reported at teardown.
        cx.background_executor
            .scheduler_executor()
            .scheduler()
            .as_test()
            .unwrap()
            .end_test();
    }

    /// A project over the automatic preview limit. Check a cut before building
    /// the movie, then swap clips on disk the way a second editor would.
    fn long_timeline(cx: &mut VisualTestAppContext, state: &Entity<AppState>, space: &MySpace) {
        let source = space.root.join("long.mp4");
        command(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=160x90:r=30:d=64,drawbox=c=blue:t=fill:enable='gte(t,32)'",
                "-preset",
                "ultrafast",
                source.to_str().unwrap(),
            ],
        );
        let mut project = Project::new("Long");
        project
            .apply(Edit::Append {
                path: "long.mp4".into(),
                duration_us: 64_000_000,
            })
            .unwrap();
        project.apply(Edit::Split { at: 960 }).unwrap();
        let path = space.root.join("Long.rdvideo");
        std::fs::write(&path, serde_json::to_vec(&project).unwrap()).unwrap();
        let window = open(cx, state, "Long.rdvideo", gpui::size(px(1280.), px(800.)));
        wait_for(cx, window, "first frame without a movie", |cx| {
            is_red(cx, window, 640., 310.)
        });
        click(cx, window, 948., 696.);
        let scale = cx
            .update_window(window, |_, w, _| w.scale_factor())
            .unwrap();
        let blue = |cx: &mut VisualTestAppContext, x: f32, y: f32| {
            let image = cx.capture_screenshot(window).unwrap();
            let [r, _, b, _] = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
            r < 150 && b > 190
        };
        wait_for(cx, window, "the blue clip", |cx| blue(cx, 640., 310.));
        project.clips.swap(0, 1);
        std::fs::write(&path, serde_json::to_vec(&project).unwrap()).unwrap();
        cx.advance_clock(Duration::from_secs(3));
        wait_for(cx, window, "selection follows the reordered clip", |cx| {
            blue(cx, 332., 696.) && blue(cx, 640., 310.)
        });
        cx.update_window(window, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();

        // A missing final source makes a complete preview impossible. Play
        // must still cross a cut in the available footage, starting mid-clip.
        project
            .apply(Edit::Append {
                path: "offline.mp4".into(),
                duration_us: 32_000_000,
            })
            .unwrap();
        std::fs::write(
            space.root.join("Early.rdvideo"),
            serde_json::to_vec(&project).unwrap(),
        )
        .unwrap();
        let window = open(cx, state, "Early.rdvideo", gpui::size(px(1280.), px(800.)));
        wait_for(cx, window, "opening blue clip", |cx| {
            let shot = cx.capture_screenshot(window).unwrap();
            let [r, _, b, _] = shot
                .get_pixel((640. * scale) as u32, (310. * scale) as u32)
                .0;
            r < 150 && b > 190
        });
        click(cx, window, 396., 696.); // 29 seconds into the 96-second edit
        click(cx, window, 645., 607.);
        wait_for(
            cx,
            window,
            "play across a cut without a complete preview",
            |cx| is_red(cx, window, 640., 310.),
        );
        click(cx, window, 645., 607.);
        cx.update_window(window, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
    }

    /// Drags a retouch slider over a painted face: the frame follows the hand, the project
    /// changes when it lets go, and undo brings the filmed face back.
    fn retouch(cx: &mut VisualTestAppContext, state: &Entity<AppState>, space: &MySpace) {
        let (width, height) = (540, 960);
        let face = paint(width, height, Pose::default());
        let still = space.root.join("face.png");
        image::RgbImage::from_raw(width as u32, height as u32, face)
            .unwrap()
            .save(&still)
            .unwrap();
        let film = space.root.join("face.mp4");
        command(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-loop",
                "1",
                "-framerate",
                "30",
                "-i",
                still.to_str().unwrap(),
                "-t",
                "1",
                "-pix_fmt",
                "yuv420p",
                film.to_str().unwrap(),
            ],
        );
        let mut project = Project::new("Face");
        project
            .apply(Edit::Append {
                path: "face.mp4".into(),
                duration_us: 1_000_000,
            })
            .unwrap();
        std::fs::write(
            space.root.join("Face.rdvideo"),
            serde_json::to_string(&project).unwrap(),
        )
        .unwrap();
        let saved = || {
            let project = Project::parse(&space.read("Face.rdvideo")).ok()?;
            Some(project.clips[0].retouch)
        };
        let window = open(
            cx,
            state,
            "Face.rdvideo",
            gpui::size(px(1280.0), px(1100.0)),
        );
        // The part of the page the face is in, without the note at the foot of the stage.
        let picture = |cx: &mut VisualTestAppContext| {
            let scale = cx
                .update_window(window, |_, w, _| w.scale_factor())
                .unwrap();
            let at = |n: f32| (n * scale) as u32;
            let shot = cx.capture_screenshot(window).unwrap();
            image::imageops::crop_imm(&shot, at(450.0), at(150.0), at(390.0), at(500.0)).to_image()
        };
        // Compression moves pixels by a little; a slimmer face moves many by a lot.
        let changed = |a: &image::RgbaImage, b: &image::RgbaImage| {
            a.pixels()
                .zip(b.pixels())
                .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 40))
                .count()
        };
        let loading = picture(cx);
        wait_for(cx, window, "the filmed face", |cx| {
            changed(&picture(cx), &loading) > 50_000
        });
        let filmed = picture(cx);
        let snapshot = |cx: &mut VisualTestAppContext, name: &str| {
            if let Some(path) = std::env::var_os("RUSHDINO_VIDEO_TEST_SCREENSHOT") {
                let path = std::path::PathBuf::from(path).with_file_name(name);
                cx.capture_screenshot(window).unwrap().save(path).unwrap();
            }
        };

        click(cx, window, 1227.0, 565.0);
        let at = |x: f32| point(px(x), px(613.0));
        cx.simulate_mouse_move(window, at(1158.0), None, Modifiers::default());
        cx.simulate_mouse_down(window, at(1158.0), MouseButton::Left, Modifiers::default());
        for x in [1170.0, 1200.0, 1234.0] {
            cx.simulate_mouse_move(window, at(x), MouseButton::Left, Modifiers::default());
            pump(cx, window);
        }
        wait_for(cx, window, "the frame to follow the slider", |cx| {
            changed(&picture(cx), &filmed) > 2_000
        });
        let dragged = picture(cx);
        snapshot(cx, "08-retouch-drag.png");
        assert_eq!(
            saved(),
            Some(Retouch::default()),
            "nothing is saved while it moves"
        );
        cx.simulate_mouse_up(window, at(1234.0), MouseButton::Left, Modifiers::default());
        wait_for(cx, window, "the retouch to be saved", |cx| {
            // The face never leaves the stage while the new preview is made.
            assert!(changed(&picture(cx), &dragged) < 2_000);
            saved() == Some(Retouch::default().with(RetouchTool::Slim, 40.0))
        });
        // Past the pause and the render, so what shows is the new preview.
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            pump(cx, window);
            thread::sleep(Duration::from_millis(20));
            assert!(changed(&picture(cx), &dragged) < 2_000);
        }
        snapshot(cx, "09-retouched.png");

        click(cx, window, 1036.0, 26.0);
        wait_for(cx, window, "undo", |_| saved() == Some(Retouch::default()));
        wait_for(cx, window, "the filmed face again", |cx| {
            changed(&picture(cx), &filmed) < 500
        });
        click(cx, window, 1083.0, 529.0);
        wait_for(cx, window, "the preset", |_| {
            saved() == Some(Retouch::NATURAL)
        });
        snapshot(cx, "10-natural.png");
    }
}
#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}
#[cfg(not(target_os = "macos"))]
fn main() {}
