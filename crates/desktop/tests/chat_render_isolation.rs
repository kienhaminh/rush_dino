//! Regression test verifying that typing in the chat composer does not re-render the
//! transcript, inspector, or app sidebar, and that inspector mascot animation frames do not
//! re-render the transcript or app sidebar.
//!
//! Run from `crates/desktop/` with:
//! `cargo test --features visual-snapshot --test chat_render_isolation`
#[cfg(target_os = "macos")]
mod native {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px, size};
    use gpui_component::Root;
    use rushdino_desktop::{
        client::profiles::ServerKind,
        models::{AgentSummary, ChatMessage, ChatRole, HealthResponse},
        platform::fonts,
        shell::{
            RootShell,
            app_sidebar::{reset_sidebar_render_count, sidebar_render_count},
        },
        state::{ActiveServerInfo, AppState, NavSection, ServerStatus},
        theme::{self, assets::RushAssets},
        views::chat::{inspector_render_count, reset_chat_render_counts, transcript_render_count},
    };

    fn make_message(id: &str, role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.to_owned(),
            role,
            content: content.to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some("2026-12-21T02:00:00Z".to_owned()),
            trace_id: None,
        }
    }

    pub fn run() {
        let root = std::env::temp_dir().join(format!(
            "rushdino-chat-render-isolation-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // SAFETY: integration test runs single-threaded before spawning GPUI workers.
        unsafe {
            std::env::set_var("RUSHDINO_DESKTOP_SERVERS_PATH", root.join("servers.json"));
            std::env::set_var("RUSHDINO_HOME", root.join("home"));
        }

        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );
        let app_state = cx.update(|app| {
            fonts::register_fonts(app).unwrap();
            gpui_component::init(app);
            theme::init_theme(app);
            app.bind_keys(rushdino_desktop::platform::menu::key_bindings());
            app.new(|_| {
                let mut state = AppState::new_idle();
                state.show_server_connect = false;
                state.active_server = Some(ActiveServerInfo {
                    profile_id: Some("local".to_owned()),
                    name: "This computer".to_owned(),
                    kind: ServerKind::Local,
                    api_url: None,
                    from_env: false,
                });
                state.active_section = NavSection::Chat;
                let health = HealthResponse {
                    status: "ok".to_owned(),
                    version: Some("0.1.6".to_owned()),
                    provider: Some("openai".to_owned()),
                    chat_ready: Some(true),
                    connection_required: Some(false),
                    uptime_secs: Some(120),
                    effective_profile_id: Some("default".to_owned()),
                    runtime_unavailable_error: None,
                    service: Some("rushdino".to_owned()),
                    server_name: Some("Local".to_owned()),
                    api_version: Some(2),
                    min_client_api_version: Some(2),
                    api_level: Some(rushdino_desktop::client::backend::DESKTOP_API_LEVEL),
                };
                state.health = Some(health.clone());
                state.server_status = ServerStatus::Ready(health);
                state.agents_loaded = true;
                state.messages_loaded = true;
                state.active_conversation_id = "conv-isolation".to_owned();
                state.active_bot_id = Some("main".to_owned());
                state.agents = vec![
                    serde_json::from_value::<AgentSummary>(serde_json::json!({
                        "id": "main",
                        "name": "Dino",
                        "slug": "dino",
                        "description": "Main assistant",
                        "isMain": true,
                    }))
                    .expect("valid main agent"),
                ];
                state.messages = Arc::new(vec![
                    make_message("m1", ChatRole::User, "Hello Dino"),
                    make_message(
                        "m2",
                        ChatRole::Assistant,
                        "Here is a reply with **markdown** and `code`.",
                    ),
                ]);
                state.messages_version = 1;
                state.agents_version = 1;
                state
            })
        });

        let (width, height) = (1280.0, 800.0);
        let shell_slot: Arc<Mutex<Option<Entity<RootShell>>>> = Arc::new(Mutex::new(None));
        let shell_capture = shell_slot.clone();
        let window: gpui::AnyWindowHandle = cx
            .open_offscreen_window(size(px(width), px(height)), move |window, app| {
                let shell = app.new(|cx| RootShell::new(app_state.clone(), window, cx));
                *shell_capture.lock().unwrap() = Some(shell.clone());
                app.new(|cx| Root::new(shell, window, cx))
            })
            .expect("open offscreen window")
            .into();
        let shell = shell_slot.lock().unwrap().clone().expect("shell created");

        // Settle initial layout and first paint.
        reset_chat_render_counts();
        reset_sidebar_render_count();
        cx.update_window(window, |_, window, app| {
            window.draw(app).clear(app);
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        })
        .unwrap();
        cx.run_until_parked();

        assert!(
            transcript_render_count() > 0,
            "transcript did not render initially"
        );
        assert!(
            inspector_render_count() > 0,
            "inspector did not render initially"
        );
        assert!(
            sidebar_render_count() > 0,
            "sidebar did not render initially"
        );

        // Click into the composer text area to focus it, then settle that focus ring frame.
        let at = point(px(width / 2.0 - 40.0), px(height - 85.0));
        cx.simulate_mouse_move(window, at, None, Modifiers::default());
        cx.simulate_click(window, at, Modifiers::default());
        cx.update_window(window, |_, window, app| window.draw(app).clear(app))
            .unwrap();
        cx.run_until_parked();

        // Check 1: typing 10 single characters (starting with non-empty text) must not
        // re-render the transcript, inspector, or sidebar.
        cx.simulate_input(window, "x");
        cx.update_window(window, |_, window, app| window.draw(app).clear(app))
            .unwrap();
        reset_chat_render_counts();
        reset_sidebar_render_count();

        let t0 = Instant::now();
        for ch in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
            cx.simulate_input(window, ch);
            cx.update_window(window, |_, window, app| window.draw(app).clear(app))
                .unwrap();
        }
        let typing_elapsed = t0.elapsed();
        let typed = cx.update(|app| shell.read(app).chat_composer_text(app));
        assert_eq!(
            typed.as_deref(),
            Some("xabcdefghij"),
            "keystrokes did not reach the chat composer"
        );
        assert_eq!(
            transcript_render_count(),
            0,
            "typing in composer re-rendered the transcript"
        );
        assert_eq!(
            inspector_render_count(),
            0,
            "typing in composer re-rendered the inspector"
        );
        assert_eq!(
            sidebar_render_count(),
            0,
            "typing in composer re-rendered the app sidebar"
        );
        eprintln!("10 keystrokes + draws took {typing_elapsed:?}");

        // Check 2: mascot animation frames must tick the inspector avatar without
        // re-rendering transcript or sidebar.
        reset_chat_render_counts();
        reset_sidebar_render_count();
        for _ in 0..5 {
            cx.advance_clock(Duration::from_millis(16));
            cx.update_window(window, |_, window, app| {
                window.simulate_next_frame(app);
                window.draw(app).clear(app);
            })
            .unwrap();
        }
        assert!(
            inspector_render_count() > 0,
            "mascot animation frames did not tick the inspector"
        );
        assert_eq!(
            transcript_render_count(),
            0,
            "mascot animation frame re-rendered the transcript"
        );
        assert_eq!(
            sidebar_render_count(),
            0,
            "mascot animation frame re-rendered the app sidebar"
        );
        eprintln!(
            "chat_render_isolation passed (inspector ticks: {})",
            inspector_render_count()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
