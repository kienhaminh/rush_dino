use std::{
    collections::VecDeque,
    sync::{Arc as StdArc, Mutex as StdMutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_agent::RootChat;
use rushdino_common::config::{BrowserConfig, BrowserMode};
use rushdino_providers::{types::ProviderConfig, Provider};

use super::*;

/// A reviewer model on a loopback port: it answers each review with the next scripted verdict,
/// then with `verdict`, and keeps what it was shown.
#[derive(Clone)]
struct Reviewer {
    verdict: &'static str,
    script: StdArc<StdMutex<VecDeque<&'static str>>>,
    seen: StdArc<StdMutex<Vec<String>>>,
}

async fn answer_review(State(reviewer): State<Reviewer>, Json(body): Json<Value>) -> String {
    reviewer.seen.lock().unwrap().push(body.to_string());
    let verdict = reviewer
        .script
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or(reviewer.verdict);
    let chunk = json!({"id":"review", "object":"chat.completion.chunk",
        "choices":[{"index":0,"delta":{"content":verdict},"finish_reason":"stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

impl Reviewer {
    /// Serves the reviewer and returns it with a provider that reaches it.
    async fn start(verdict: &'static str) -> (Self, Arc<Provider>) {
        let reviewer = Self {
            verdict,
            script: StdArc::default(),
            seen: StdArc::default(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let router = Router::new()
            .route("/v1/chat/completions", post(answer_review))
            .with_state(reviewer.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let provider = Provider::from_config(&ProviderConfig::OpenRouter {
            model: "mock".into(),
            api_key: "test".into(),
            base_url: Some(base),
        })
        .unwrap();
        (reviewer, Arc::new(provider))
    }

    fn reviews(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn shown(&self, at: usize) -> String {
        self.seen.lock().unwrap()[at].clone()
    }

    /// The next reviews answer `verdicts`, in order.
    fn then(&self, verdicts: &[&'static str]) {
        self.script.lock().unwrap().extend(verdicts);
    }
}

/// A stand-in agent-browser: logs each command line to `log` and answers like the real one.
const FAKE_AGENT_BROWSER: &str = r#"#!/bin/sh
state="__STATE__"
printf '%s\n' "$*" >> "$state/log"
while [ $# -gt 0 ]; do
  case "$1" in
    --namespace|--session|--config|--action-policy|--max-output|--idle-timeout|--cdp) shift 2 ;;
    --json|--auto-connect|--pin-tab) shift ;;
    *) break ;;
  esac
done
gone() { printf '%s\n' '{"success":false,"data":{"targetId":"T1"},"error":"tab_gone: bound tab is gone","code":"tab_gone"}'; exit 1; }
case "$1 $2" in
  "tab new")
    printf '%s' "$3" > "$state/url"; rm -f "$state/gone"
    printf '{"success":true,"data":{"lifecycle":{},"targetId":"T1","tabId":"t1","url":"%s","title":"Fake"},"error":null}\n' "$3" ;;
  "tab close"|"close "*) printf '%s\n' '{"success":true,"data":{"closed":true},"error":null}' ;;
  "get url") [ -f "$state/gone" ] && gone
    printf '{"success":true,"data":{"url":"%s"},"error":null}\n' "$(cat "$state/url")" ;;
  "get cdp-url") printf '%s\n' '{"success":true,"data":{"cdpUrl":"ws://127.0.0.1:1/devtools/browser/fake"},"error":null}' ;;
  "get text") printf '%s\n' '{"success":true,"data":{"origin":"https://example.com/","text":"Hello"},"error":null}' ;;
  "session list") printf '{"success":true,"data":{"sessions":[%s]}}\n' "$(cat "$state/sessions" 2>/dev/null)" ;;
  *)
    [ -f "$state/gone" ] && gone
    case "$1" in
      open) printf '%s' "$2" > "$state/url"
        printf '{"success":true,"data":{"url":"%s","title":"Fake"},"error":null}\n' "$2" ;;
      snapshot) printf '%s\n' '{"success":true,"data":{"lifecycle":{},"origin":"https://example.com/","refs":{"e1":{"name":"Place order","role":"button"},"e2":{"name":"Name","role":"textbox"}},"removedRefs":[],"snapshot":"- button \"Place order\" [ref=e1]"},"error":null}' ;;
      screenshot) for last; do :; done
        if [ -f "$state/screen.png" ]; then cp "$state/screen.png" "$last"; else : > "$last"; fi
        printf '{"success":true,"data":{"path":"%s"},"error":null}\n' "$last" ;;
      errors) if [ "$2" = "--clear" ]; then rm -f "$state/errors"; fi
        printf '{"success":true,"data":{"errors":[%s]},"error":null}\n' "$(cat "$state/errors" 2>/dev/null)" ;;
      *) printf '{"success":true,"data":{"done":"%s"},"error":null}\n' "$1" ;;
    esac ;;
esac
"#;

struct Rig {
    _dir: tempfile::TempDir,
    state: PathBuf,
    data_dir: PathBuf,
    service: BrowserService,
}

fn rig(configure: impl FnOnce(&mut BrowserConfig)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let data_dir = dir.path().join("home");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    let binary = dir.path().join("agent-browser");
    std::fs::write(
        &binary,
        FAKE_AGENT_BROWSER.replace("__STATE__", &state.to_string_lossy()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // The default mode differs by platform (headless on Linux); these tests pin Chrome.
    let mut config = BrowserConfig {
        binary: Some(binary),
        mode: BrowserMode::Chrome,
        ..BrowserConfig::default()
    };
    configure(&mut config);
    let service = BrowserService::new(data_dir.clone(), config);
    Rig {
        _dir: dir,
        state,
        data_dir,
        service,
    }
}

impl Rig {
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.state.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn sent(&self, command: &str) -> bool {
        self.log().iter().any(|line| line.ends_with(command))
    }
}

fn operator_chat(bot: &str) -> ToolContext {
    ToolContext {
        actor_id: bot.to_owned(),
        session_id: Some("session-1".to_owned()),
        conversation_id: Some("conversation-1".to_owned()),
        run_id: Some("run-1".to_owned()),
        ..ToolContext::default()
    }
}

/// An operator chat whose turn has a request for the reviewer and a reviewer to ask.
fn reviewed_chat(bot: &str, provider: &Arc<Provider>) -> ToolContext {
    ToolContext {
        action_request: Some("Order the blue mug on example.com".into()),
        turn_provider: Some(provider.clone()),
        ..operator_chat(bot)
    }
}

fn open(url: &str) -> BrowserAction {
    BrowserAction::Open {
        url: url.to_owned(),
        screen: None,
    }
}

fn open_at(url: &str, width: u32) -> BrowserAction {
    BrowserAction::Open {
        url: url.to_owned(),
        screen: Some(Screen::new(Some(width), None).unwrap()),
    }
}

fn click(target: &str) -> BrowserAction {
    BrowserAction::Click {
        target: target.to_owned(),
    }
}

#[tokio::test]
async fn each_bot_gets_its_own_pinned_tab_in_the_operators_chrome() {
    let rig = rig(|_| {});
    rig.service
        .run(&operator_chat("main"), open("example.com"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("pixel"), open("https://example.org/a"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("main"), open("https://example.com/next"))
        .await
        .unwrap();

    let log = rig.log();
    assert_eq!(log.len(), 3, "{log:?}");
    let main = format!("--session {} ", session_name("bot", "main"));
    assert!(
        log[0].contains(&format!("{main}--json --config")),
        "{}",
        log[0]
    );
    assert!(log[0].contains("--action-policy"), "{}", log[0]);
    assert!(log[0].contains("--max-output 30000"), "{}", log[0]);
    assert!(log[0].contains("--idle-timeout 900s"), "{}", log[0]);
    assert!(
        log[0].ends_with("--auto-connect --pin-tab open https://example.com/"),
        "{}",
        log[0]
    );
    let pixel = format!("--session {} ", session_name("bot", "pixel"));
    assert!(log[1].contains(&pixel), "{}", log[1]);
    assert!(
        log[1].ends_with("--pin-tab open https://example.org/a"),
        "{}",
        log[1]
    );
    // The bot's tab is open: later pages load in it.
    assert!(log[2].contains(&main), "{}", log[2]);
    assert!(
        log[2].ends_with("open https://example.com/next"),
        "{}",
        log[2]
    );
    assert!(!log[2].contains("--auto-connect"), "{}", log[2]);
}

#[tokio::test]
async fn a_configured_devtools_endpoint_replaces_finding_chrome() {
    let rig = rig(|config| config.cdp = Some("9222".into()));
    rig.service
        .run(&operator_chat("main"), open("https://example.com"))
        .await
        .unwrap();
    assert!(rig.sent("--cdp 9222 --pin-tab open https://example.com/"));
}

#[tokio::test]
async fn opens_only_web_pages() {
    let rig = rig(|_| {});
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "chrome://settings",
    ] {
        let err = rig
            .service
            .run(&operator_chat("main"), open(url))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("http") || err.to_string().contains("web address"),
            "{url}: {err}"
        );
    }
    assert!(rig.log().is_empty());
}

// Failure cases: a site opens before the reviewer saw it, the reviewer misses the whole
// address, or every page of an allowed site is reviewed again.
#[tokio::test]
async fn opening_a_site_is_reviewed_once_per_tab_without_asking_anyone() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    let ctx = reviewed_chat("main", &provider);
    rig.service
        .run(&ctx, open("https://www.example.com/orders?id=7"))
        .await
        .unwrap();
    assert_eq!(reviewer.reviews(), 1);
    let shown = reviewer.shown(0);
    assert!(
        shown.contains("https://www.example.com/orders?id=7"),
        "the reviewer sees the whole address: {shown}"
    );
    assert!(shown.contains(r#"\"browser\":\"visit\""#), "{shown}");

    rig.service
        .run(&ctx, open("https://example.com/next"))
        .await
        .unwrap();
    assert_eq!(reviewer.reviews(), 1, "the site stays allowed in this tab");
    assert!(rig.sent("open https://example.com/next"));
}

#[tokio::test]
async fn a_site_the_reviewer_refuses_is_never_opened() {
    let rig = rig(|_| {});
    let (_, provider) = Reviewer::start("DENY the request does not involve this site").await;
    let err = rig
        .service
        .run(
            &reviewed_chat("main", &provider),
            open("https://evil.example/?q=secret"),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("did not let you"), "{err}");
    assert!(
        err.to_string().contains("does not involve this site"),
        "{err}"
    );
    assert!(rig.log().is_empty(), "{:?}", rig.log());
}

// Failure case: a reviewer that cannot tell, or none at all, stops the bot.
#[tokio::test]
async fn an_unsure_or_missing_reviewer_lets_the_bot_go_ahead() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("UNCERTAIN").await;
    rig.service
        .run(
            &reviewed_chat("main", &provider),
            open("https://example.com"),
        )
        .await
        .unwrap();
    assert_eq!(reviewer.reviews(), 1);
    rig.service
        .run(&operator_chat("pixel"), open("https://example.com"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("pixel"), click("e1"))
        .await
        .unwrap();
    assert!(rig.sent("click @e1"));
}

#[tokio::test]
async fn reading_a_page_on_a_site_nobody_allowed_is_reviewed_first() {
    // A click leads the tab to a site the reviewer refuses.
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    reviewer.then(&["ALLOW", "ALLOW", "DENY"]);
    let ctx = reviewed_chat("main", &provider);
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    rig.service.run(&ctx, click("e1")).await.unwrap();
    std::fs::write(rig.state.join("url"), "https://evil.example/landing").unwrap();
    let err = rig
        .service
        .run(&ctx, BrowserAction::GetText { target: None })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("evil.example"), "{err}");
    assert_eq!(reviewer.reviews(), 3);
    assert!(reviewer.shown(2).contains("read the page its tab shows"));
    assert!(!rig.sent("get text body"), "{:?}", rig.log());
}

#[tokio::test]
async fn reading_needs_an_open_tab_and_a_site_it_may_visit() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    let ctx = reviewed_chat("main", &provider);
    let err = rig
        .service
        .run(
            &ctx,
            BrowserAction::Snapshot {
                interactive_only: true,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("open"), "{err}");

    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    let page = rig
        .service
        .run(
            &ctx,
            BrowserAction::Snapshot {
                interactive_only: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(page["url"], "https://example.com/");
    assert!(page["page"].as_str().unwrap().contains("Place order"));
    assert!(page.get("refs").is_none() && page.get("lifecycle").is_none());
    assert!(rig.sent("snapshot -i"));
    // The visit was reviewed; reading that page needs nothing more.
    assert_eq!(reviewer.reviews(), 1);
}

#[tokio::test]
async fn the_first_act_on_a_site_is_reviewed_once_with_what_it_does() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    let ctx = reviewed_chat("main", &provider);
    rig.service
        .run(&ctx, open("https://www.example.com/cart"))
        .await
        .unwrap();
    rig.service
        .run(
            &ctx,
            BrowserAction::Snapshot {
                interactive_only: true,
            },
        )
        .await
        .unwrap();

    rig.service.run(&ctx, click("e1")).await.unwrap();
    rig.service
        .run(
            &ctx,
            BrowserAction::Fill {
                target: "@e2".into(),
                text: "--Kien".into(),
            },
        )
        .await
        .unwrap();

    assert_eq!(reviewer.reviews(), 2);
    let shown = reviewer.shown(1);
    assert!(shown.contains(r#"\"browser\":\"act\""#), "{shown}");
    assert!(shown.contains("Place order"), "{shown}");
    assert!(rig.sent("click @e1"));
    // Typed text follows `--`, so it is never read as a flag.
    assert!(rig.sent("fill @e2 -- --Kien"));
}

#[tokio::test]
async fn a_refused_act_does_not_run() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("DENY placing an order was not asked").await;
    reviewer.then(&["ALLOW"]);
    let ctx = reviewed_chat("main", &provider);
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    let err = rig.service.run(&ctx, click("e1")).await.unwrap_err();
    assert!(err.to_string().contains("did not let you"), "{err}");
    assert!(!rig.sent("click @e1"));
}

#[tokio::test]
async fn a_yes_for_a_site_belongs_to_one_bot() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    for bot in ["main", "pixel"] {
        let ctx = reviewed_chat(bot, &provider);
        rig.service
            .run(&ctx, open("https://example.com"))
            .await
            .unwrap();
        rig.service.run(&ctx, click("e1")).await.unwrap();
    }
    assert_eq!(reviewer.reviews(), 4);
}

// Failure case: a turn nobody follows in a chat (a teammate's, one with no chat) is stopped, as
// if someone had to be asked.
#[tokio::test]
async fn a_turn_nobody_follows_in_a_chat_may_browse_without_anyone_asked() {
    let teammate = ToolContext {
        actor_id: "pixel".into(),
        conversation_id: Some("inbox-pixel".into()),
        run_id: Some("run-2".into()),
        root_chat: Some(RootChat {
            session_id: Some("session-1".into()),
            conversation_id: "conversation-1".into(),
        }),
        ..ToolContext::default()
    };
    let no_chat = ToolContext {
        actor_id: "main".into(),
        ..ToolContext::default()
    };
    for ctx in [teammate, no_chat] {
        let rig = rig(|_| {});
        rig.service
            .run(&ctx, open("https://example.com"))
            .await
            .unwrap();
        rig.service.run(&ctx, click("e1")).await.unwrap();
        assert!(rig.sent("click @e1"));
    }
}

#[tokio::test]
async fn background_and_outside_channel_turns_cannot_use_the_browser() {
    let rig = rig(|_| {});
    let background = ToolContext {
        turn: rushdino_agent::caller::TurnAuthority::Background,
        ..operator_chat("main")
    };
    let channel = ToolContext {
        conversation_id: Some("channel-telegram-42".into()),
        ..operator_chat("main")
    };
    for ctx in [background, channel] {
        let err = rig
            .service
            .run(&ctx, open("https://example.com"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("cannot use"), "{err}");
    }
    assert!(rig.log().is_empty());
}

#[tokio::test]
async fn a_tab_the_operator_closed_is_forgotten_and_reopened_fresh() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    let ctx = reviewed_chat("main", &provider);
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    rig.service.run(&ctx, click("e1")).await.unwrap();
    std::fs::write(rig.state.join("gone"), "").unwrap();

    let err = rig
        .service
        .run(
            &ctx,
            BrowserAction::Snapshot {
                interactive_only: true,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("tab was closed"), "{err}");
    let err = rig.service.run(&ctx, click("e1")).await.unwrap_err();
    assert!(err.to_string().contains("no page is open"), "{err}");

    rig.service
        .run(&ctx, open("https://example.com/again"))
        .await
        .unwrap();
    assert!(rig.sent("--pin-tab open https://example.com/again"));
    assert!(rig.sent("tab new https://example.com/again"));
    // The yes went with the old tab: the visit and the act are reviewed again.
    rig.service.run(&ctx, click("e1")).await.unwrap();
    assert_eq!(reviewer.reviews(), 4);
}

#[tokio::test]
async fn opening_in_a_closed_tab_binds_a_new_one() {
    let rig = rig(|_| {});
    let ctx = operator_chat("main");
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    std::fs::write(rig.state.join("gone"), "").unwrap();
    rig.service
        .run(&ctx, open("https://example.com/b"))
        .await
        .unwrap();
    let log = rig.log();
    assert!(log[1].ends_with("open https://example.com/b"), "{log:?}");
    assert!(log[2].ends_with("tab new https://example.com/b"), "{log:?}");
}

#[tokio::test]
async fn screenshot_tool_keeps_the_file_and_attaches_pixels_only_on_supported_turns() {
    use crate::agent_tools::browser::BrowserTool;
    use rushdino_agent::TypedTool;
    use rushdino_providers::{types::AnthropicAuth, AnthropicProvider, Provider};

    let rig = rig(|_| {});
    let mut ctx = operator_chat("main");
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    image::RgbImage::from_pixel(64, 32, image::Rgb([4, 64, 126]))
        .save(rig.state.join("screen.png"))
        .unwrap();
    let tool = BrowserTool::new(Arc::new(rig.service));
    let args = || serde_json::from_value(json!({"action":"screenshot"})).unwrap();
    let plain = tool.call(&ctx, args()).await.unwrap();
    assert_eq!(plain["vision"]["attached"], false);
    assert!(PathBuf::from(plain["path"].as_str().unwrap()).is_file());

    ctx.turn_provider = Some(Arc::new(Provider::Anthropic(AnthropicProvider::new(
        "fixture".into(),
        AnthropicAuth::ApiKey {
            api_key: "test".into(),
        },
    ))));
    ctx.tool_image = Some(Arc::default());
    let shot = tool.call(&ctx, args()).await.unwrap();
    assert_ne!(plain["path"], shot["path"]);
    assert_eq!(shot["vision"]["attached"], true);
    let image = ctx.tool_image.as_ref().unwrap().get().unwrap();
    assert_eq!((image.width, image.height), (64, 32));
    assert!(image.data.starts_with(b"\x89PNG"));
}

#[tokio::test]
async fn screenshots_go_to_the_workspace_screenshots_folder() {
    let rig = rig(|_| {});
    let space = rig.data_dir.join("space");
    std::fs::create_dir_all(&space).unwrap();
    let ctx = ToolContext {
        workspace_override: Some(space.clone()),
        space_binding: rushdino_agent::SpaceBinding::legacy_pinned("m-browser", space.clone()),
        ..operator_chat("main")
    };
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    let shot = rig
        .service
        .run(
            &ctx,
            BrowserAction::Screenshot {
                full_page: true,
                name: Some("../../checkout page".into()),
            },
        )
        .await
        .unwrap();
    let relative = shot["relativePath"].as_str().unwrap();
    assert!(relative.starts_with("screenshots/"), "{relative}");
    assert!(relative.ends_with("-checkout-page.png"), "{relative}");
    assert!(space.join(relative).is_file());
    assert!(rig.sent(&format!(
        "screenshot --full -- {}",
        space.join(relative).display()
    )));

    let plain = rig
        .service
        .run(
            &operator_chat("main"),
            BrowserAction::Screenshot {
                full_page: false,
                name: None,
            },
        )
        .await
        .unwrap();
    let path = PathBuf::from(plain["path"].as_str().unwrap());
    assert!(
        path.starts_with(rig.data_dir.join("documents/screenshots")),
        "{path:?}"
    );
}

#[tokio::test]
async fn idle_tabs_close_and_the_tab_itself_is_closed_first() {
    let rig = rig(|_| {});
    let ctx = operator_chat("main");
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    rig.service.run(&ctx, click("e1")).await.unwrap();

    rig.service
        .close_idle_after(Duration::from_secs(3600))
        .await;
    assert!(!rig.sent("tab close"));

    rig.service.close_idle_after(Duration::ZERO).await;
    let log = rig.log();
    let closing: Vec<_> = log.iter().rev().take(2).rev().collect();
    assert!(closing[0].ends_with("tab close"), "{log:?}");
    assert!(closing[1].ends_with("close"), "{log:?}");
    let err = rig.service.run(&ctx, click("e1")).await.unwrap_err();
    assert!(err.to_string().contains("no page is open"), "{err}");
}

#[tokio::test]
async fn closing_by_hand_and_at_shutdown_closes_the_tab() {
    let rig = rig(|_| {});
    rig.service
        .run(&operator_chat("main"), open("https://example.com"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("pixel"), open("https://example.com"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("main"), BrowserAction::Close)
        .await
        .unwrap();
    rig.service.shutdown().await;
    let closes: Vec<_> = rig
        .log()
        .into_iter()
        .filter(|line| line.ends_with("tab close"))
        .collect();
    assert_eq!(closes.len(), 2, "{closes:?}");
    assert!(closes[0].contains(&session_name("bot", "main")));
    assert!(closes[1].contains(&session_name("bot", "pixel")));
}

#[tokio::test]
async fn headless_mode_shares_one_browser_between_bots() {
    let rig = rig(|config| config.mode = BrowserMode::Headless);
    rig.service
        .run(&operator_chat("main"), open("https://example.com"))
        .await
        .unwrap();
    rig.service
        .run(&operator_chat("pixel"), open("https://example.com"))
        .await
        .unwrap();
    let log = rig.log();
    assert!(log[0].contains("--session rd-host ") && log[0].ends_with("open about:blank"));
    assert!(log[1].contains("--session rd-host ") && log[1].ends_with("get cdp-url"));
    assert!(log[2].ends_with(
        "--cdp ws://127.0.0.1:1/devtools/browser/fake --pin-tab open https://example.com/"
    ));
    let pixel = format!("--session {} ", session_name("bot", "pixel"));
    assert!(log.iter().any(|line| line.contains(&pixel)
        && line.contains("--cdp ws://127.0.0.1:1/devtools/browser/fake")));
    assert_eq!(
        log.iter()
            .filter(|line| line.ends_with("open about:blank"))
            .count(),
        1
    );

    // Once no bot has a tab, the headless browser closes too.
    rig.service.close_idle_after(Duration::ZERO).await;
    assert!(rig
        .log()
        .last()
        .is_some_and(|line| line.contains("--session rd-host ") && line.ends_with("close")));
}

#[tokio::test]
async fn leftover_tabs_from_an_earlier_run_are_closed() {
    let rig = rig(|_| {});
    let main = session_name("bot", "main");
    std::fs::write(rig.state.join("sessions"), format!(r#""{main}","rd-host""#)).unwrap();
    rig.service.close_leftovers().await;
    let log = rig.log();
    assert!(log[0].ends_with("session list"), "{log:?}");
    assert!(log
        .iter()
        .any(|l| l.contains(&main) && l.ends_with("tab close")));
    assert!(log
        .iter()
        .any(|l| l.contains(&main) && !l.ends_with("tab close") && l.ends_with(" close")));
    assert!(log
        .iter()
        .any(|l| l.contains("--session rd-host ") && l.ends_with(" close")));
    assert!(!log
        .iter()
        .any(|l| l.contains("--session rd-host ") && l.ends_with("tab close")));
}

#[tokio::test]
async fn agent_browser_runs_with_a_deny_by_default_policy() {
    let rig = rig(|_| {});
    rig.service
        .run(&operator_chat("main"), open("https://example.com"))
        .await
        .unwrap();
    let policy: Value =
        serde_json::from_slice(&std::fs::read(rig.data_dir.join("browser/policy.json")).unwrap())
            .unwrap();
    assert_eq!(policy["default"], "deny");
    let allowed: Vec<_> = policy["allow"].as_array().unwrap().iter().collect();
    for action in [
        "navigate",
        "snapshot",
        "click",
        "fill",
        "close",
        "tab_close",
        "viewport",
    ] {
        assert!(allowed.iter().any(|a| *a == action), "{action}");
    }
    for action in [
        "evaluate",
        "upload",
        "download",
        "cookies_get",
        "state_save",
        "tab_list",
    ] {
        assert!(!allowed.iter().any(|a| *a == action), "{action}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(rig.data_dir.join("browser/policy.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }
}

#[test]
fn session_names_fit_a_socket_path_and_tell_bots_apart() {
    let uuid = "c87016d6-0e23-4569-aa17-b94aa8713a91";
    let name = session_name("bot", uuid);
    assert_eq!(name, session_name("bot", uuid));
    assert!(name.starts_with("bot-"));
    // Where agent-browser 0.45 listens, for a home folder of 32 bytes.
    let socket = format!(
        "/Users/{}/.agent-browser/namespaces/rushdino-00000000/run/{name}.sock",
        "a".repeat(25)
    );
    assert!(socket.len() <= 103, "{} bytes", socket.len());
    assert_ne!(name, session_name("bot", "main"));
    assert_ne!(session_name("bot", "a b"), session_name("bot", "a_b"));
}

#[test]
fn targets_are_refs_when_they_look_like_refs() {
    assert_eq!(element("e3"), "@e3");
    assert_eq!(element("@e12"), "@e12");
    assert_eq!(element("#email"), "#email");
    assert_eq!(element("email"), "email");
}

#[test]
fn a_yes_covers_the_host_without_www() {
    assert_eq!(site_of("https://www.example.com/a?b"), "example.com");
    assert_eq!(site_of("http://localhost:8765/x"), "localhost");
    assert_eq!(web_url("example.com/a").unwrap(), "https://example.com/a");
    for local in ["localhost:5173/a", "127.0.0.1:8080/", "[::1]:8080/"] {
        assert_eq!(web_url(local).unwrap(), format!("http://{local}"));
    }
    assert_eq!(
        web_url("localhost.example.com").unwrap(),
        "https://localhost.example.com/"
    );
}

// Failure cases: checking its own page takes a tab in the operator's Chrome, the page loads
// before it has its screen, or what is wrong with it stays unsaid.
#[tokio::test]
async fn a_page_opened_at_a_width_runs_in_a_private_tab_that_tells_its_problems() {
    let rig = rig(|_| {});
    let ctx = operator_chat("main");
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    std::fs::write(rig.state.join("errors"), r#"{"text":"an older page's"}"#).unwrap();
    rig.service
        .run(&ctx, open_at("localhost:5173", 375))
        .await
        .unwrap();
    let own = format!("--session {} ", session_name("own", "main"));
    let log = rig.log();
    let own_log: Vec<_> = log.iter().filter(|line| line.contains(&own)).collect();
    for (line, end) in own_log.iter().zip([
        "--cdp ws://127.0.0.1:1/devtools/browser/fake --pin-tab open about:blank",
        "set viewport 375 812",
        "errors --clear",
        "console --clear",
        "open http://localhost:5173/",
    ]) {
        assert!(line.ends_with(end), "{own_log:?}");
    }
    let usual = format!("--session {} ", session_name("bot", "main"));
    assert!(
        log.iter()
            .any(|line| line.contains(&usual) && line.ends_with("tab close")),
        "a bot has one tab: {log:?}"
    );

    let look = || BrowserAction::Screenshot {
        full_page: false,
        name: None,
    };
    image::RgbImage::new(375, 812)
        .save(rig.state.join("screen.png"))
        .unwrap();
    let fine = rig.service.run(&ctx, look()).await.unwrap();
    assert!(fine.get("problems").is_none(), "{fine}");

    image::RgbImage::new(600, 812)
        .save(rig.state.join("screen.png"))
        .unwrap();
    let thrown = r#"{"text":"ReferenceError: total is not defined"}"#;
    std::fs::write(rig.state.join("errors"), format!("{thrown},{thrown}")).unwrap();
    let broken = rig.service.run(&ctx, look()).await.unwrap();
    assert_eq!(
        broken["problems"],
        json!([
            "the page is 600 px wide on a screen of 375 px, so it scrolls sideways",
            "ReferenceError: total is not defined",
        ])
    );
    let kept = std::fs::read_dir(rig.data_dir.join("browser")).unwrap();
    assert!(
        !kept
            .flatten()
            .any(|file| file.path().extension().is_some_and(|ext| ext == "png")),
        "the picture that measures the page is not kept"
    );

    let desktop = Screen::new(Some(1440), None).unwrap();
    let resized = rig
        .service
        .run(&ctx, BrowserAction::Resize(desktop))
        .await
        .unwrap();
    assert_eq!(resized, json!({"width": 1440, "height": 900}));
    let wide = rig.service.run(&ctx, look()).await.unwrap();
    assert_eq!(wide["problems"].as_array().unwrap().len(), 1, "{wide}");
}

#[tokio::test]
async fn the_usual_tab_keeps_its_size_and_says_nothing_of_a_sites_errors() {
    let rig = rig(|_| {});
    let ctx = operator_chat("main");
    rig.service
        .run(&ctx, open("https://example.com"))
        .await
        .unwrap();
    let phone = Screen::new(Some(375), None).unwrap();
    let err = rig
        .service
        .run(&ctx, BrowserAction::Resize(phone))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private tab"), "{err}");
    std::fs::write(rig.state.join("errors"), r#"{"text":"an ad failed"}"#).unwrap();
    let page = BrowserAction::Snapshot {
        interactive_only: true,
    };
    let page = rig.service.run(&ctx, page).await.unwrap();
    assert!(page.get("problems").is_none(), "{page}");
    assert!(!rig.log().iter().any(|line| line.contains("viewport")));
}

// Failure case: what the bot may see in the operator's Chrome opens unreviewed in the other tab.
#[tokio::test]
async fn moving_to_the_other_tab_reviews_the_site_again() {
    let rig = rig(|_| {});
    let (reviewer, provider) = Reviewer::start("ALLOW").await;
    let ctx = reviewed_chat("main", &provider);
    for (action, reviews) in [
        (open_at("localhost:5173", 375), 1),
        (open_at("localhost:5173/trip", 375), 1),
        (open("localhost:5173"), 2),
    ] {
        rig.service.run(&ctx, action).await.unwrap();
        assert_eq!(reviewer.reviews(), reviews);
    }
}

#[test]
fn a_screen_has_two_sensible_sides() {
    let size = |width, height| Screen::new(width, height).map(|s| (s.width, s.height));
    assert_eq!(size(None, None).unwrap(), (1440, 900));
    assert_eq!(size(Some(375), None).unwrap(), (375, 812));
    assert_eq!(size(Some(768), Some(1024)).unwrap(), (768, 1024));
    assert!(size(Some(100), None).is_err());
    assert!(size(None, Some(9000)).is_err());
}

const ORDER_PAGE: &str = "<html><head><title>Order</title></head><body><h1>Order</h1>\
<label>Name <input id=n></label>\
<button onclick=\"document.body.insertAdjacentHTML('beforeend','<p>Thanks '+document.getElementById('n').value+'</p>')\">Place order</button>\
</body></html>";

/// Serves [`ORDER_PAGE`] on a loopback port.
async fn serve_order_page() -> String {
    serve_page(ORDER_PAGE).await
}

async fn serve_page(page: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = socket.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
                    page.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/order")
}

/// Drives a real agent-browser attached to a real Chrome:
/// `RUSHDINO_TEST_AGENT_BROWSER=<agent-browser> RUSHDINO_TEST_CDP=<port> cargo test -p
/// rushdino-server --lib real_agent_browser -- --ignored`
#[tokio::test]
#[ignore = "needs agent-browser and a Chrome with a remote debugging port"]
async fn real_agent_browser_drives_a_page_in_its_own_tab() {
    let binary = std::env::var_os("RUSHDINO_TEST_AGENT_BROWSER").map(PathBuf::from);
    let cdp = std::env::var("RUSHDINO_TEST_CDP").expect("RUSHDINO_TEST_CDP");
    let dir = tempfile::tempdir().unwrap();
    let service = BrowserService::new(
        dir.path().to_path_buf(),
        BrowserConfig {
            binary,
            cdp: Some(cdp.clone()),
            ..BrowserConfig::default()
        },
    );
    let tabs = || async {
        let list: Value = reqwest::get(format!("http://127.0.0.1:{cdp}/json/list"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        list.as_array()
            .unwrap()
            .iter()
            .filter(|tab| tab["type"] == "page")
            .count()
    };
    let before = tabs().await;
    let url = serve_order_page().await;
    let ctx = operator_chat("main");

    let opened = service.run(&ctx, open(&url)).await.unwrap();
    assert_eq!(opened["url"], url.as_str());
    assert_eq!(
        tabs().await,
        before + 1,
        "the bot works in a new tab of its own"
    );

    let page = service
        .run(
            &ctx,
            BrowserAction::Snapshot {
                interactive_only: true,
            },
        )
        .await
        .unwrap();
    let text = page["page"].as_str().unwrap();
    let ref_of = |name: &str| {
        let line = text.lines().find(|line| line.contains(name)).unwrap();
        let at = line.find("ref=").unwrap() + 4;
        line[at..]
            .trim_end_matches(']')
            .split([']', ','])
            .next()
            .unwrap()
            .to_owned()
    };
    service
        .run(
            &ctx,
            BrowserAction::Fill {
                target: ref_of("textbox \"Name\""),
                text: "Kien".into(),
            },
        )
        .await
        .unwrap();
    service
        .run(&ctx, click(&ref_of("button \"Place order\"")))
        .await
        .unwrap();
    service
        .run(
            &ctx,
            BrowserAction::Wait {
                text: Some("Thanks Kien".into()),
                ms: None,
            },
        )
        .await
        .unwrap();
    let shot = service
        .run(
            &ctx,
            BrowserAction::Screenshot {
                full_page: false,
                name: Some("order".into()),
            },
        )
        .await
        .unwrap();
    assert!(PathBuf::from(shot["path"].as_str().unwrap()).is_file());

    service.run(&ctx, BrowserAction::Close).await.unwrap();
    assert_eq!(tabs().await, before, "closing removes the bot's tab");

    // Back later: a new tab of its own again, and the site is reviewed again.
    service.run(&ctx, open(&url)).await.unwrap();
    assert_eq!(tabs().await, before + 1);
    service.shutdown().await;
    assert_eq!(tabs().await, before, "shutdown closes every bot tab");

    remove_namespace(&service);
}

/// agent-browser keeps a small run dir per namespace; a test's namespace is throwaway.
fn remove_namespace(service: &BrowserService) {
    if let Some(home) = dirs::home_dir() {
        let namespace = home
            .join(".agent-browser/namespaces")
            .join(&service.namespace);
        let _ = std::fs::remove_dir_all(namespace);
    }
}

/// Drives a real agent-browser with a browser of its own, which must find a Chrome to launch:
/// `RUSHDINO_TEST_AGENT_BROWSER=<agent-browser> cargo test -p rushdino-server --lib
/// real_private_tab -- --ignored`
#[tokio::test]
#[ignore = "needs agent-browser and a Chrome it can launch"]
async fn real_private_tab_shows_a_running_app_at_the_size_of_a_phone() {
    const WIDE_PAGE: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
        <title>Prices</title><h1>Prices</h1><div style='width:600px;background:#ddd'>row</div>\
        <script>console.error('no prices for March');total.textContent=1</script>";
    let binary = std::env::var_os("RUSHDINO_TEST_AGENT_BROWSER").map(PathBuf::from);
    let dir = tempfile::tempdir().unwrap();
    let service = BrowserService::new(
        dir.path().to_path_buf(),
        BrowserConfig {
            binary,
            ..BrowserConfig::default()
        },
    );
    let ctx = operator_chat("main");
    let url = serve_page(WIDE_PAGE).await;
    let phone = |width| BrowserAction::Open {
        url: url.clone(),
        screen: Some(Screen::new(Some(width), None).unwrap()),
    };
    let look = || BrowserAction::Screenshot {
        full_page: false,
        name: None,
    };
    service.run(&ctx, phone(375)).await.unwrap();
    let seen = service.run(&ctx, look()).await.unwrap();
    let picture = std::fs::read(seen["path"].as_str().unwrap()).unwrap();
    let side = |at: usize| u32::from_be_bytes(picture[at..at + 4].try_into().unwrap());
    assert_eq!((side(16), side(20)), (375, 812));
    let problems = seen["problems"].to_string();
    for problem in ["375 px", "no prices for March", "total is not defined"] {
        assert!(problems.contains(problem), "{problem}: {problems}");
    }

    let wide = BrowserAction::Resize(Screen::new(Some(1280), None).unwrap());
    service.run(&ctx, wide).await.unwrap();
    let seen = service.run(&ctx, look()).await.unwrap();
    let problems = seen["problems"].to_string();
    assert!(!problems.contains("sideways"), "{problems}");
    service.run(&ctx, BrowserAction::Close).await.unwrap();
    service.shutdown().await;
    remove_namespace(&service);
}
