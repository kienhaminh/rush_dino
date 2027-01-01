//! Native GPUI file-page regression. Run on macOS with
//! `cargo test --features visual-snapshot --test space_rich_editor -- --nocapture`.
#[cfg(target_os = "macos")]
#[path = "support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use crate::my_space::MySpace;
    use gpui::{AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px, size};
    use rushdino_desktop::{
        models::spaces::FileKind, platform::fonts, state::AppState, theme,
        theme::assets::RushAssets, views::file_page::snapshot::page,
    };
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    fn pump(cx: &mut VisualTestAppContext, window: gpui::AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
            .unwrap();
        cx.run_until_parked();
    }
    fn wait_for(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
        what: &str,
        mut condition: impl FnMut(&mut VisualTestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition(cx) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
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

    /// The page of `path` alone in a window, once its text is drawn.
    fn open(
        cx: &mut VisualTestAppContext,
        state: &Entity<AppState>,
        path: &str,
    ) -> gpui::AnyWindowHandle {
        let window = cx
            .open_offscreen_window(size(px(1280.0), px(800.0)), |w, app| {
                let page = page(state, (MySpace::ID, path), FileKind::Doc, w, app);
                app.new(|cx| gpui_component::Root::new(page, w, cx))
            })
            .unwrap()
            .into();
        let loading = body_pixels(cx, window);
        wait_for(cx, window, "the text", |cx| {
            body_pixels(cx, window) != loading
        });
        window
    }

    /// The page under its header, so a pressed header button does not count as a change.
    fn body_pixels(
        cx: &mut VisualTestAppContext,
        window: gpui::AnyWindowHandle,
    ) -> image::RgbaImage {
        let shot = cx.capture_screenshot(window).unwrap();
        let top = shot.height() * 90 / 800;
        image::imageops::crop_imm(&shot, 0, top, shot.width(), shot.height() - top).to_image()
    }

    pub fn run() {
        let header = "---\r\ntype: note\r\nx-team: [한글, dữ liệu] # preserve\r\n---\r\n";
        let formatted = format!("{header}# Title\r\n\r\n- **One**\r\n- Two\r\n");
        // The block editor doesn't write MDX, so it opens for reading.
        let reading = format!("{header}# Title\r\n\r\n* __One__\r\n* Two\r\n");
        let space = MySpace::link();
        std::fs::write(space.root.join("Note.md"), &formatted).unwrap();
        std::fs::write(space.root.join("Guide.mdx"), &reading).unwrap();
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

        let window = open(&mut cx, &state, "Guide.mdx");
        // Each click must visibly change the page, so a moved hit target cannot give a false pass.
        let read = body_pixels(&mut cx, window);
        click(&mut cx, window, 1075.0, 26.0);
        let source = body_pixels(&mut cx, window);
        assert!(read != source, "Edit source must open the Markdown source");
        click(&mut cx, window, 1075.0, 26.0);
        assert!(
            source != body_pixels(&mut cx, window),
            "Reading view must reopen"
        );
        cx.simulate_keystrokes(window, "cmd-s");
        pump(&mut cx, window);
        assert_eq!(
            space.read("Guide.mdx"),
            reading,
            "looking must not rewrite it"
        );
        cx.update_window(window, |_, w, _| w.remove_window())
            .unwrap();

        let window = open(&mut cx, &state, "Note.md");
        cx.simulate_keystrokes(window, "cmd-s");
        pump(&mut cx, window);
        assert_eq!(space.read("Note.md"), formatted, "nothing was edited yet");
        // Replace the text of the title, select it, and use the standard bold shortcut.
        click(&mut cx, window, 400.0, 207.0);
        cx.simulate_keystrokes(window, "cmd-a cmd-a");
        cx.simulate_input(window, "Typed phrase");
        cx.simulate_keystrokes(window, "cmd-a cmd-b cmd-s");
        wait_for(&mut cx, window, "the save", |_| {
            space.read("Note.md") != formatted
        });
        let saved = space.read("Note.md");
        assert!(saved.starts_with(header), "front matter stays: {saved}");
        assert!(saved.contains("**Typed phrase**"), "{saved}");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    my_space::in_own_home(native::run);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
