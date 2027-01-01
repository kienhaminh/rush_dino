//! Process-isolated production composer persistence. Run with
//! `cargo build -p rushdino-server --features test-support --bin rushdino-server-it`
//! from the repository root, then `cargo test --features visual-snapshot --test composer_restart`
//! from `crates/desktop`.
#[cfg(target_os = "macos")]
#[path = "support/composer_e2e.rs"]
mod composer_e2e;
#[cfg(target_os = "macos")]
mod native {
    use gpui::{
        AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
        Styled as _, Subscription, VisualTestAppContext, Window, div, px, size,
    };
    use gpui_component::Root;
    use rushdino_desktop::{
        client::cache::composer::ComposerDraftStore,
        platform::fonts,
        state::AppState,
        theme,
        theme::assets::RushAssets,
        views::composer::{Composer, ComposerEvent, ComposerMessage},
    };
    use std::{
        path::PathBuf,
        process::Command,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    struct Host {
        composer: Entity<Composer>,
        _subscription: Subscription,
    }
    fn events_for(events: &Arc<Mutex<Vec<ComposerMessage>>>, index: usize) -> ComposerMessage {
        events
            .lock()
            .unwrap()
            .get(index)
            .cloned()
            .expect("expected send")
    }
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.composer.clone())
        }
    }

    fn phase(root: PathBuf, mode: &str) {
        let optimistic = mode == "optimistic";
        let store = ComposerDraftStore::default();
        let _lease = store.open_session().unwrap();
        let events: Arc<Mutex<Vec<ComposerMessage>>> = Arc::new(Mutex::new(Vec::new()));
        let slot = Arc::new(Mutex::new(None));
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );
        let state = cx.update(|app| {
            fonts::register_fonts(app).unwrap();
            gpui_component::init(app);
            theme::init_theme(app);
            app.bind_keys(rushdino_desktop::platform::menu::key_bindings());
            app.new(|_| {
                let mut state = AppState::new_idle();
                if optimistic {
                    state.server_status = rushdino_desktop::state::ServerStatus::Ready(
                        serde_json::from_value(serde_json::json!({"status":"ok","chatReady":true}))
                            .unwrap(),
                    );
                }
                state
            })
        });
        let saved = slot.clone();
        let captured = events.clone();
        let window: gpui::AnyWindowHandle = cx
            .open_offscreen_window(size(px(800.0), px(300.0)), move |window, app| {
                let composer = app.new(|cx| {
                    let composer = Composer::new(state, "restart-composer", "Message", window, cx);
                    if optimistic {
                        composer.optimistic_text()
                    } else {
                        composer.hold_until_sent()
                    }
                });
                *saved.lock().unwrap() = Some(composer.clone());
                let host = app.new(|cx| {
                    let sub = cx.subscribe(&composer, move |_, _, event: &ComposerEvent, _| {
                        if let ComposerEvent::Send(message) = event {
                            captured.lock().unwrap().push(message.clone());
                        }
                    });
                    Host {
                        composer,
                        _subscription: sub,
                    }
                });
                app.new(|cx| Root::new(host, window, cx))
            })
            .unwrap()
            .into();
        let composer = slot.lock().unwrap().clone().unwrap();
        let set_scope = |cx: &mut VisualTestAppContext, key: &str| {
            cx.update_window(window, |_, window, app| {
                composer.update(app, |view, cx| {
                    view.set_draft_scope(Some(key.to_owned()), window, cx);
                    window.focus(&view.focus_handle(cx), cx);
                })
            })
            .unwrap();
            cx.run_until_parked();
        };
        if optimistic {
            set_scope(&mut cx, "instant");
            let send = |cx: &mut VisualTestAppContext| {
                cx.dispatch_action(
                    window,
                    gpui_component::input::Enter {
                        secondary: false,
                        shift: false,
                    },
                );
                cx.run_until_parked();
            };
            let finish = |cx: &mut VisualTestAppContext, index, ok| {
                let sent = events_for(&events, index);
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| {
                        view.finish_send_for(&sent.request_id, ok, window, cx)
                    })
                })
                .unwrap();
                cx.run_until_parked();
            };
            cx.simulate_input(window, "first");
            send(&mut cx);
            send(&mut cx);
            assert_eq!(
                events.lock().unwrap().len(),
                1,
                "Enter must clear the field before acknowledgement"
            );
            set_scope(&mut cx, "other");
            set_scope(&mut cx, "instant");
            cx.simulate_input(window, "second");
            send(&mut cx);
            assert_eq!(events_for(&events, 1).text, "second");
            finish(&mut cx, 0, true);
            finish(&mut cx, 1, false);
            send(&mut cx);
            assert_eq!(events_for(&events, 1), events_for(&events, 2));
            cx.simulate_input(window, "third");
            finish(&mut cx, 2, true);
            send(&mut cx);
            assert_eq!(events_for(&events, 3).text, "third");
            finish(&mut cx, 3, true);
            return;
        }
        set_scope(&mut cx, "chat-a");
        if mode == "create" {
            cx.simulate_input(window, "Bản nháp A");
            cx.update(|app| {
                composer.update(app, |view, cx| {
                    view.add_attachments([root.join("attachment.txt")], cx)
                })
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                cx.run_until_parked();
                if store
                    .load("chat-a")
                    .unwrap()
                    .is_some_and(|draft| !draft.attachments.is_empty())
                {
                    break;
                }
                assert!(Instant::now() < deadline, "attachment was not persisted");
                std::thread::sleep(Duration::from_millis(10));
            }
            set_scope(&mut cx, "chat-b");
            cx.simulate_input(window, "Draft B");
            cx.run_until_parked();
            assert!(
                events.lock().unwrap().is_empty(),
                "offline draft sent without action"
            );
        } else {
            let a = store.load("chat-a").unwrap().unwrap();
            let b = store.load("chat-b").unwrap().unwrap();
            assert_eq!(a.text, "Bản nháp A");
            assert_eq!(b.text, "Draft B");
            assert_eq!(std::fs::read(&a.attachments[0]).unwrap(), b"ALPHA-731\n");
            assert!(b.attachments.is_empty());
            cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
                .unwrap();
            if mode == "keyboard" {
                cx.dispatch_action(
                    window,
                    gpui_component::input::Enter {
                        secondary: false,
                        shift: false,
                    },
                );
            } else {
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
            }
            cx.run_until_parked();
            let first = events
                .lock()
                .unwrap()
                .first()
                .cloned()
                .expect("send from restored composer");
            assert_eq!(first.text, "Bản nháp A");
            assert_eq!(
                std::fs::read(&first.attachments[0].path).unwrap(),
                b"ALPHA-731\n"
            );
            cx.update_window(window, |_, window, app| {
                composer.update(app, |view, cx| {
                    view.finish_send_for(&first.request_id, false, window, cx)
                })
            })
            .unwrap();
            if mode == "keyboard" {
                cx.dispatch_action(
                    window,
                    gpui_component::input::Enter {
                        secondary: false,
                        shift: false,
                    },
                );
            } else {
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
            }
            cx.run_until_parked();
            let captured_events = events.lock().unwrap();
            assert_eq!(captured_events.len(), 2);
            assert_eq!(
                captured_events[0].text, captured_events[1].text,
                "retry changed message text"
            );
            assert_eq!(
                captured_events[0].attachments, captured_events[1].attachments,
                "retry changed attachments"
            );
            assert_eq!(captured_events[0].request_id, captured_events[1].request_id);
            drop(captured_events);
            if mode == "restore" {
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| {
                        view.finish_send_for(&first.request_id, false, window, cx);
                        window.focus(&view.focus_handle(cx), cx);
                    })
                })
                .unwrap();
                cx.simulate_keystrokes(window, "home");
                cx.simulate_input(window, "  ");
                cx.simulate_keystrokes(window, "end");
                cx.simulate_input(window, " ");
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
                cx.run_until_parked();
                assert_eq!(
                    events_for(&events, 2).request_id,
                    first.request_id,
                    "whitespace changed outgoing payload identity"
                );
                let text = store.load("chat-a").unwrap().unwrap().text;
                assert!(
                    text.starts_with("  ") && text.ends_with(' '),
                    "exact draft text was not preserved"
                );
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| {
                        view.finish_send_for(&first.request_id, false, window, cx);
                        window.focus(&view.focus_handle(cx), cx);
                    })
                })
                .unwrap();
                cx.simulate_input(window, "changed");
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
                cx.run_until_parked();
                let changed = events_for(&events, 3);
                assert_ne!(
                    changed.request_id, first.request_id,
                    "changed text reused request identity"
                );
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| {
                        view.finish_send_for(&changed.request_id, false, window, cx)
                    })
                })
                .unwrap();
                cx.update(|app| {
                    composer.update(app, |view, cx| {
                        view.add_attachments([root.join("attachment2.txt")], cx)
                    })
                });
                let deadline = Instant::now() + Duration::from_secs(10);
                while !store
                    .load("chat-a")
                    .unwrap()
                    .is_some_and(|draft| draft.attachments.len() == 2)
                {
                    cx.run_until_parked();
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(10));
                }
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
                cx.run_until_parked();
                let changed_file = events_for(&events, 4);
                assert_ne!(
                    changed_file.request_id, changed.request_id,
                    "changed file reused request identity"
                );
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| window.focus(&view.focus_handle(cx), cx))
                })
                .unwrap();
                cx.simulate_keystrokes(window, "end");
                cx.simulate_input(window, " ");
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| {
                        view.finish_send_for(&changed_file.request_id, true, window, cx)
                    })
                })
                .unwrap();
                let remaining = store.load("chat-a").unwrap().unwrap();
                assert!(remaining.text.ends_with(' '), "edits during send were lost");
                assert_ne!(
                    remaining.request_id, changed_file.request_id,
                    "accepted identity remained on edited draft"
                );
                cx.update_window(window, |_, window, app| {
                    composer.update(app, |view, cx| view.clear(window, cx))
                })
                .unwrap();
                cx.update(|app| {
                    composer.update(app, |view, cx| {
                        view.add_attachments([root.join("attachment2.txt")], cx)
                    })
                });
                let deadline = Instant::now() + Duration::from_secs(10);
                while !store
                    .load("chat-a")
                    .unwrap()
                    .is_some_and(|draft| draft.attachments.len() == 1)
                {
                    cx.run_until_parked();
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(10));
                }
                cx.simulate_click(
                    window,
                    gpui::point(px(775.0), px(102.0)),
                    gpui::Modifiers::default(),
                );
                cx.run_until_parked();
                assert_ne!(
                    events_for(&events, 5).request_id,
                    changed_file.request_id,
                    "fresh draft reused acknowledged identity"
                );
            }
        }
    }

    pub fn run() {
        let args: Vec<_> = std::env::args_os().collect();
        if args.len() == 3 {
            let mode = args[1].to_string_lossy();
            if let Some(mode) = mode.strip_prefix("e2e-") {
                super::composer_e2e::child(mode, &PathBuf::from(&args[2]));
            } else {
                phase(PathBuf::from(&args[2]), &mode);
            }
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "rushdino-composer-restart-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("attachment.txt"), b"ALPHA-731\n").unwrap();
        std::fs::write(root.join("attachment2.txt"), b"different file\n").unwrap();
        let exe = std::env::current_exe().unwrap();
        let run = |stage: &str| {
            let status = Command::new(&exe)
                .arg(stage)
                .arg(&root)
                .env("RUSHDINO_DESKTOP_SERVERS_PATH", root.join("servers.json"))
                .env("RUSHDINO_HOME", root.join("home"))
                .status()
                .unwrap();
            assert!(status.success(), "{stage} child failed");
        };
        run("optimistic");
        run("create");
        std::fs::write(root.join("attachment.txt"), b"BETA-912\n").unwrap();
        run("keyboard");
        run("restore");
        super::composer_e2e::run(&root.join("e2e"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[cfg(target_os = "macos")]
fn main() {
    native::run();
}
#[cfg(not(target_os = "macos"))]
fn main() {}
