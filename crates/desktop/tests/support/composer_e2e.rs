//! Isolated GPUI composer + production AppState/outbox against the local server fixture.
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, VisualTestAppContext, Window, div, px, size,
};
use gpui_component::Root;
use rushdino_desktop::{
    client::{
        ApiClient,
        cache::{composer::ComposerDraftStore, sources::DraftStore},
    },
    models::{ChatMessage, ChatRole},
    platform::fonts,
    state::AppState,
    theme,
    theme::assets::RushAssets,
    views::composer::{Composer, ComposerEvent},
};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(self.0.id().to_string())
            .status();
        let _ = self.0.wait();
    }
}
struct Host {
    composer: Entity<Composer>,
    _subscription: Subscription,
}
struct SourceLink {
    message: ChatMessage,
}
impl Render for SourceLink {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(rushdino_desktop::views::chat::fixture_reply(
                &self.message,
                cx,
            ))
    }
}
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.composer.clone())
    }
}
fn wait(cx: &mut VisualTestAppContext, test: impl Fn() -> bool, label: &str) {
    let end = Instant::now() + Duration::from_secs(35);
    while !test() {
        cx.run_until_parked();
        assert!(Instant::now() < end, "timed out waiting for {label}");
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.run_until_parked();
}
fn conversation(api: &ApiClient, runtime: &tokio::runtime::Runtime) -> Option<Vec<ChatMessage>> {
    let value: serde_json::Value = runtime
        .block_on(api.get("/api/conversations/desktop"))
        .ok()?;
    value
        .get("messages")?
        .as_array()?
        .iter()
        .cloned()
        .map(|message| serde_json::from_value(message).ok())
        .collect()
}
fn conversation_runs(
    api: &ApiClient,
    runtime: &tokio::runtime::Runtime,
) -> Option<Vec<serde_json::Value>> {
    let value: serde_json::Value = runtime
        .block_on(api.get("/api/runs?conversationId=desktop"))
        .ok()?;
    Some(value.get("items")?.as_array()?.clone())
}
fn phase(mode: &str, root: &Path) {
    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_platform::current_platform(false),
        Arc::new(RushAssets),
    );
    let state = cx.update(|app| {
        fonts::register_fonts(app).unwrap();
        gpui_component::init(app);
        theme::init_theme(app);
        app.bind_keys(rushdino_desktop::platform::menu::key_bindings());
        let state = app.new(AppState::new);
        rushdino_desktop::views::links::init(state.downgrade(), app);
        state
    });
    // A loopback URL is a discovery hint. Confirm the fixture on first launch.
    let end = Instant::now() + Duration::from_secs(35);
    if mode == "create" {
        let url = std::env::var("RUSHDINO_URL").unwrap();
        while !cx.update(|app| state.read(app).local_discovered.as_ref() == Some(&url)) {
            cx.run_until_parked();
            assert!(Instant::now() < end, "fixture server was not discovered");
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.update(|app| state.update(app, |s, cx| s.use_local_server(cx)));
    }
    while !cx.update(|app| state.read(app).server_status.is_ready()) {
        cx.run_until_parked();
        assert!(
            Instant::now() < end,
            "timed out waiting for server readiness"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let scope = cx.update(|app| {
        state
            .read(app)
            .fixture_chat_draft_scope()
            .expect("fixture chat identity")
    });
    let store = ComposerDraftStore::default();
    let slot = Arc::new(Mutex::new(None));
    let saved = slot.clone();
    let host_state = state.clone();
    let window: gpui::AnyWindowHandle = cx
        .open_offscreen_window(size(px(800.0), px(300.0)), move |window, app| {
            let composer = app.new(|cx| {
                Composer::new(host_state.clone(), "e2e-composer", "Message", window, cx)
                    .hold_until_sent()
            });
            *saved.lock().unwrap() = Some(composer.clone());
            let handle = window.window_handle();
            let host = app.new(|cx| {
                let state = host_state.clone();
                let composer_ref = composer.clone();
                let sub = cx.subscribe(&composer, move |_, _, event: &ComposerEvent, cx| {
                    if let ComposerEvent::Send(message) = event {
                        let id = message.request_id.clone();
                        let composer = composer_ref.clone();
                        state.update(cx, |state, cx| {
                            state.fixture_send_with_files(
                                message.clone(),
                                move |_, ok, cx| {
                                    cx.defer(move |cx| {
                                        let _ = handle.update(cx, |_, window, cx| {
                                            composer.update(cx, |view, cx| {
                                                view.finish_send_for(&id, ok, window, cx)
                                            })
                                        });
                                    });
                                },
                                cx,
                            )
                        });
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
    cx.update_window(window, |_, window, app| {
        composer.update(app, |view, cx| {
            view.set_draft_scope(Some(scope.clone()), window, cx);
            window.focus(&view.focus_handle(cx), cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    match mode {
        "create" => {
            std::fs::write(root.join("mode"), "offline").unwrap();
            cx.simulate_input(window, "Fixture draft A");
            cx.update(|app| {
                composer.update(app, |view, cx| {
                    view.add_attachments([root.join("attachment.txt")], cx)
                })
            });
            wait(
                &mut cx,
                || {
                    store
                        .load(&scope)
                        .unwrap()
                        .is_some_and(|d| d.attachments.len() == 1)
                },
                "saved draft",
            );
            assert!(
                DraftStore::default().list().unwrap().is_empty(),
                "unsent draft entered outbox"
            );
        }
        "send" => {
            std::fs::write(root.join("mode"), "offline").unwrap();
            let draft = store.load(&scope).unwrap().unwrap();
            assert_eq!(draft.text, "Fixture draft A");
            assert_eq!(
                std::fs::read(&draft.attachments[0]).unwrap(),
                b"ALPHA-731\n"
            );
            cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
                .unwrap();
            cx.simulate_click(
                window,
                gpui::point(px(775.0), px(102.0)),
                gpui::Modifiers::default(),
            );
            wait(
                &mut cx,
                || !DraftStore::default().list().unwrap().is_empty(),
                "outbox staging",
            );
            std::fs::write(root.join("mode"), "drop").unwrap();
            cx.update(|app| state.update(app, |state, cx| state.boot(cx)));
            wait(
                &mut cx,
                || {
                    std::fs::read_to_string(root.join("proxy-events.log"))
                        .unwrap_or_default()
                        .contains("dropped committed POST")
                },
                "lost acknowledgement",
            );
        }
        "retry" => {
            wait(
                &mut cx,
                || DraftStore::default().list().unwrap().is_empty(),
                "outbox acknowledgement",
            );
            wait(
                &mut cx,
                || {
                    std::fs::read_to_string(root.join("llm-events.log"))
                        .unwrap_or_default()
                        .lines()
                        .count()
                        >= 2
                },
                "model source read",
            );
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let api =
                ApiClient::new(std::env::var("RUSHDINO_URL").unwrap(), &"11".repeat(32)).unwrap();
            wait(
                &mut cx,
                || {
                    conversation_runs(&api, &runtime).is_some_and(|runs| {
                        !runs.is_empty()
                            && runs.iter().all(|run| {
                                matches!(
                                    run["state"].as_str(),
                                    Some("completed" | "failed" | "cancelled" | "aborted")
                                )
                            })
                    })
                },
                "terminal conversation runs",
            );
            let runs = conversation_runs(&api, &runtime).expect("signed run list");
            assert_eq!(runs.len(), 1, "replay admitted duplicate runs");
            assert_eq!(
                runs[0]["state"], "completed",
                "fixture run did not complete"
            );
            let visible = |messages: &[ChatMessage]| {
                messages
                    .iter()
                    // A fresh chat includes Dino's greeting before the first request.
                    .skip_while(|message| message.role != ChatRole::User)
                    .filter(|message| {
                        message.role == ChatRole::Assistant
                            && message.tool_calls.is_none()
                            && !rushdino_desktop::views::chat::fixture_reply_markdown(message)
                                .is_empty()
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            };
            wait(
                &mut cx,
                || {
                    conversation(&api, &runtime)
                        .is_some_and(|messages| !visible(&messages).is_empty())
                },
                "visible source answer",
            );
            let messages = conversation(&api, &runtime).expect("signed conversation history");
            let users = messages
                .iter()
                .filter(|message| message.role == ChatRole::User)
                .count();
            let replies = visible(&messages);
            assert_eq!(users, 1, "replay duplicated user message");
            assert_eq!(
                replies.len(),
                1,
                "replay duplicated visible assistant reply"
            );
            let reply = replies.into_iter().next().unwrap();
            let markdown = rushdino_desktop::views::chat::fixture_reply_markdown(&reply);
            assert!(
                markdown.contains("ALPHA-731"),
                "persisted reply did not cite original content"
            );
            let events = std::fs::read_to_string(root.join("llm-events.log")).unwrap();
            let source = events
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find_map(|item| item["source"].as_str().map(str::to_owned))
                .expect("source was read");
            let targets: Vec<_> = markdown
                .match_indices("rushdino://source/")
                .map(|(offset, _)| {
                    markdown[offset + "rushdino://source/".len()..]
                        .chars()
                        .take(64)
                        .collect::<String>()
                })
                .collect();
            assert!(
                !targets.is_empty() && targets.iter().all(|target| target == &source),
                "persisted reply links to a different source revision"
            );
            let link: gpui::AnyWindowHandle = cx
                .open_offscreen_window(size(px(500.0), px(200.0)), move |window, app| {
                    let view = app.new(|_| SourceLink { message: reply });
                    app.new(|cx| Root::new(view, window, cx))
                })
                .unwrap()
                .into();
            cx.update_window(link, |_, window, app| window.simulate_next_frame(app))
                .unwrap();
            cx.simulate_click(
                link,
                gpui::point(px(50.0), px(96.0)),
                gpui::Modifiers::default(),
            );
            wait(
                &mut cx,
                || {
                    std::fs::read_dir(root).unwrap().flatten().any(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("RushDino-source-")
                            && std::fs::read(entry.path().join("attachment.txt"))
                                .ok()
                                .as_deref()
                                == Some(b"ALPHA-731\n")
                    })
                },
                "historical source download",
            );
            use sha2::Digest as _;
            let downloaded = std::fs::read_dir(root)
                .unwrap()
                .flatten()
                .find_map(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("RushDino-source-")
                        .then(|| std::fs::read(entry.path().join("attachment.txt")).ok())
                        .flatten()
                })
                .expect("downloaded source");
            assert_eq!(
                hex::encode(sha2::Sha256::digest(downloaded)),
                "1c08c3df9752f839515abb6b291a7ce4713d2e2318aac72212c86785f5ed9e40"
            );
        }
        _ => unreachable!(),
    }
}

pub(super) fn run(root: &Path) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/composer_fixture.py");
    let server =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/rushdino-server-it");
    assert!(
        server.is_file(),
        "build the test server with cargo build -p rushdino-server --features test-support --bin rushdino-server-it first"
    );
    let fixture = Fixture(
        Command::new("python3")
            .arg("-B")
            .arg(script)
            .arg(root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + Duration::from_secs(20);
    while !root.join("ports").exists() {
        assert!(Instant::now() < end, "fixture did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let ports = std::fs::read_to_string(root.join("ports")).unwrap();
    let port = ports
        .split_whitespace()
        .find_map(|part| part.strip_prefix("proxy="))
        .unwrap();
    let exe = std::env::current_exe().unwrap();
    let run = |mode: &str| {
        let status = Command::new(&exe)
            .arg(format!("e2e-{mode}"))
            .arg(root)
            .env("RUSHDINO_HOME", root.join("home"))
            .env("RUSHDINO_DESKTOP_SERVERS_PATH", root.join("servers.json"))
            .env("RUSHDINO_DESKTOP_DEV_STATE", root.join("state.json"))
            .env("TMPDIR", root)
            .env("RUSHDINO_URL", format!("http://127.0.0.1:{port}"))
            .env("RUSH_DINO_API_SECRET", "11".repeat(32))
            .status()
            .unwrap();
        assert!(status.success(), "{mode} child failed");
    };
    run("create");
    std::fs::write(root.join("attachment.txt"), b"BETA-912\n").unwrap();
    std::fs::write(root.join("mode"), "online").unwrap();
    run("send");
    std::fs::write(root.join("mode"), "online").unwrap();
    run("retry");
    drop(fixture);
}
pub(super) fn child(mode: &str, root: &Path) {
    phase(mode, root);
}
