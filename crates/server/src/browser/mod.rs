//! The browser bots drive, through agent-browser (Vercel, Apache-2.0).
//!
//! The server owns every browser session: each bot gets its own agent-browser session pinned to
//! its own tab, by default in the operator's running Chrome so no second browser starts. The
//! first time a bot opens or reads a page on a site, and the first time it clicks, types or
//! picks there, the boundary reviewer checks it against the operator's request, since the page
//! shows what the operator sees signed in. Nobody is asked (the operator wants no approval
//! prompts, 2026-12-21): it goes ahead unless the reviewer finds it beyond the request, and a
//! yes for a site holds while the bot's tab stays open. Background sessions and turns from an
//! outside chat never use the browser. A page opened at a screen size the bot chose, to check
//! its own work, runs in a headless browser instead, without the operator's sign-ins or windows,
//! and tells what is wrong with it ([`BrowserService::problems`]). A tab unused
//! for [`BrowserConfig::idle_minutes`] closes, and so does every tab when the server stops.

pub(crate) mod install;

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use arc_swap::ArcSwap;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use rushdino_agent::{
    boundary_review::{self, Review},
    ToolContext,
};
use rushdino_common::{
    config::{BrowserConfig, BrowserMode},
    AppError, Result,
};

/// Characters of page text one call returns.
const MAX_PAGE_CHARS: u32 = 30_000;
const REVIEWER: &str = include_str!("../../../catalog/prompts/jobs/authorization/browser.md");
/// A command that must attach first waits for Chrome, which may be asking the operator to Allow.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(120);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(15);
/// The agent-browser session that owns the headless browser bots share.
const HEADLESS_HOST: &str = "rd-host";

/// The agent-browser commands RushDino sends, by the action names its policy checks. Anything
/// else is refused by agent-browser itself, whoever asks it on this install's sessions.
const ALLOWED_ACTIONS: &[&str] = &[
    "navigate",
    "tab_new",
    "tab_close",
    "snapshot",
    "gettext",
    "url",
    "title",
    "cdp_url",
    "scroll",
    "wait",
    "waitforloadstate",
    "screenshot",
    "click",
    "fill",
    "type",
    "press",
    "hover",
    "select",
    "check",
    "uncheck",
    "back",
    "forward",
    "reload",
    "viewport",
    "errors",
    "console",
    "close",
];

/// Problems of a page one look reports at most, and how much of each.
const MAX_PROBLEMS: usize = 10;
const MAX_PROBLEM_CHARS: usize = 300;

/// One browser step a bot asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum BrowserAction {
    Open {
        url: String,
        /// The screen to show the page on, in a private tab. `None` is the usual browser.
        screen: Option<Screen>,
    },
    /// Changes the screen of a private tab.
    Resize(Screen),
    Snapshot {
        interactive_only: bool,
    },
    Click {
        target: String,
    },
    Fill {
        target: String,
        text: String,
    },
    Type {
        target: String,
        text: String,
    },
    Press {
        key: String,
    },
    Select {
        target: String,
        values: Vec<String>,
    },
    Check {
        target: String,
        checked: bool,
    },
    Hover {
        target: String,
    },
    Scroll {
        direction: ScrollDirection,
        pixels: Option<u32>,
    },
    Back,
    Forward,
    Reload,
    Wait {
        text: Option<String>,
        ms: Option<u64>,
    },
    GetText {
        target: Option<String>,
    },
    Screenshot {
        full_page: bool,
        name: Option<String>,
    },
    Close,
}

/// The size of a private tab's window in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    width: u32,
    height: u32,
}

impl Screen {
    /// A desktop screen, unless a side is given. A narrow one is as high as a phone.
    pub fn new(width: Option<u32>, height: Option<u32>) -> Result<Self> {
        let width = width.unwrap_or(1440);
        let height = height.unwrap_or(if width < 600 { 812 } else { 900 });
        if [width, height]
            .iter()
            .any(|side| !(240..=2560).contains(side))
        {
            return Err(AppError::Validation(
                "width and height take 240 to 2560 pixels".into(),
            ));
        }
        Ok(Self { width, height })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl ScrollDirection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

impl BrowserAction {
    /// Reading the page shows the bot what the operator sees there, signed in.
    fn reads_page(&self) -> bool {
        matches!(
            self,
            Self::Snapshot { .. } | Self::GetText { .. } | Self::Screenshot { .. }
        )
    }

    /// Clicks, typing and picks change something on a site, so the first on a site is reviewed.
    fn acts_on_page(&self) -> bool {
        matches!(
            self,
            Self::Click { .. }
                | Self::Fill { .. }
                | Self::Type { .. }
                | Self::Press { .. }
                | Self::Select { .. }
                | Self::Check { .. }
        )
    }
}

pub struct BrowserService {
    data_dir: PathBuf,
    /// agent-browser namespace: this install's sessions never meet another install's.
    namespace: String,
    config: ArcSwap<BrowserConfig>,
    sessions: Mutex<HashMap<String, Arc<BotSession>>>,
    headless_host: tokio::sync::Mutex<Option<String>>,
    binary: tokio::sync::Mutex<Option<PathBuf>>,
}

struct BotSession {
    name: String,
    private_name: String,
    last_used: Mutex<Instant>,
    tab: tokio::sync::Mutex<TabState>,
}

/// Which browser holds a bot's tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    /// The configured one, by default the operator's Chrome.
    #[default]
    Usual,
    /// The headless one, for a bot's look at its own work.
    Private,
}

#[derive(Default)]
struct TabState {
    open: bool,
    place: Place,
    /// The screen of a private tab.
    screen: Option<Screen>,
    /// Sites this bot may open and read; forgotten when the tab closes.
    visit_sites: HashSet<String>,
    /// Sites this bot may also click, type and pick on; forgotten when the tab closes.
    act_sites: HashSet<String>,
    /// Element descriptions from the bot's last snapshot, by ref, for the reviewer.
    refs: HashMap<String, String>,
}

impl TabState {
    fn forget(&mut self) {
        self.open = false;
        self.screen = None;
        self.visit_sites.clear();
        self.act_sites.clear();
        self.refs.clear();
    }

    /// Whether the bot may look at pages on `site`.
    fn may_visit(&self, site: &str) -> bool {
        self.visit_sites.contains(site) || self.act_sites.contains(site)
    }

    /// Records the reviewer's yes for `ask` on `site`.
    fn allow(&mut self, ask: Ask, site: String) {
        match ask {
            Ask::Visit => self.visit_sites.insert(site),
            Ask::Act => self.act_sites.insert(site),
        };
    }
}

/// agent-browser's answer to one command.
#[derive(Debug)]
struct Reply {
    success: bool,
    data: Value,
    error: String,
    code: Option<String>,
}

/// What the reviewer checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// Opening or reading a page on a site.
    Visit,
    /// Clicking, typing or picking on a site.
    Act,
}

impl BrowserService {
    pub fn new(data_dir: PathBuf, config: BrowserConfig) -> Self {
        let digest = Sha256::digest(data_dir.to_string_lossy().as_bytes());
        let namespace = format!("rushdino-{}", hex::encode(&digest[..4]));
        Self {
            data_dir,
            namespace,
            config: ArcSwap::from_pointee(config),
            sessions: Mutex::new(HashMap::new()),
            headless_host: tokio::sync::Mutex::new(None),
            binary: tokio::sync::Mutex::new(None),
        }
    }

    /// Applies a reloaded `[browser]` section to sessions started from now on.
    pub fn set_config(&self, config: BrowserConfig) {
        if **self.config.load() != config {
            self.config.store(Arc::new(config));
        }
    }

    pub fn enabled(&self) -> bool {
        self.config.load().enabled
    }

    /// Runs `action` in the calling bot's tab.
    pub async fn run(&self, ctx: &ToolContext, action: BrowserAction) -> Result<Value> {
        if ctx.turn == rushdino_agent::caller::TurnAuthority::Background {
            return Err(AppError::forbidden(
                "background_turn_read_only",
                "a background session cannot use the browser",
            ));
        }
        if rushdino_agent::channel_turn::channel_of_context(ctx).is_some() {
            return Err(AppError::forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot use the operator's browser",
            ));
        }
        let session = self.session_for(ctx.actor_or_main());
        session.touch();
        let mut tab = session.tab.lock().await;
        let result = self.run_in_tab(ctx, &session, &mut tab, action).await;
        session.touch();
        result
    }

    async fn run_in_tab(
        &self,
        ctx: &ToolContext,
        session: &BotSession,
        tab: &mut TabState,
        action: BrowserAction,
    ) -> Result<Value> {
        if action == BrowserAction::Close {
            if tab.open {
                self.close_tab(session, tab).await;
            }
            return Ok(json!({ "closed": true }));
        }
        if let BrowserAction::Open { url, screen } = &action {
            let url = web_url(url)?;
            let site = site_of(&url);
            let place = match screen {
                Some(_) => Place::Private,
                None => Place::Usual,
            };
            let moves = tab.place != place;
            let checked = moves || !tab.may_visit(&site);
            if checked {
                self.review(ctx, Ask::Visit, &site, &url, "open this page")
                    .await?;
            }
            if moves {
                // A bot has one tab.
                if tab.open {
                    self.close_tab(session, tab).await;
                }
                tab.place = place;
            }
            let opened = match screen {
                Some(screen) => self.open_private(session, tab, &url, *screen).await?,
                None => self.open(session, tab, &url).await?,
            };
            // After the open, which forgets a closed tab's sites and binds a new tab.
            if checked {
                tab.allow(Ask::Visit, site);
            }
            return Ok(opened);
        }
        if !tab.open {
            return Err(AppError::Validation(
                "no page is open in your tab; call browser with action `open` and a url first"
                    .into(),
            ));
        }
        let private = tab.place == Place::Private;
        if matches!(action, BrowserAction::Resize(_)) && !private {
            return Err(AppError::Validation(
                "only a private tab changes its screen; open the page with a width".into(),
            ));
        }
        if action.acts_on_page() {
            self.review_act(ctx, session, tab, &action).await?;
        } else if action.reads_page() {
            self.review_reading(ctx, session, tab).await?;
        }
        let shot = match &action {
            BrowserAction::Screenshot { name, .. } => {
                Some(self.screenshot_path(ctx, name.as_deref())?)
            }
            _ => None,
        };
        if private && action == BrowserAction::Reload {
            self.clear_problems(session, tab).await;
        }
        let picture = shot.as_ref().map(|(path, _)| path.clone());
        let args = command_args(&action, picture.as_deref());
        let reply = self
            .exec(session.name(tab.place), &args, COMMAND_TIMEOUT)
            .await?;
        let reply = self.check_tab(tab, reply)?;
        if let BrowserAction::Resize(screen) = action {
            tab.screen = Some(screen);
        }
        let mut result = shape(&action, tab, reply.data, shot);
        if private && action.reads_page() {
            let problems = self.problems(session, tab, &action, picture).await;
            if !problems.is_empty() {
                result["problems"] = json!(problems);
            }
        }
        Ok(result)
    }

    /// Opens `url` in a private tab that has its screen before the page loads.
    async fn open_private(
        &self,
        session: &BotSession,
        tab: &mut TabState,
        url: &str,
        screen: Screen,
    ) -> Result<Value> {
        if !tab.open {
            self.open(session, tab, "about:blank").await?;
        }
        let resize = command_args(&BrowserAction::Resize(screen), None);
        let reply = self
            .exec(session.name(tab.place), &resize, COMMAND_TIMEOUT)
            .await?;
        self.check_tab(tab, reply)?;
        tab.screen = Some(screen);
        self.clear_problems(session, tab).await;
        self.open(session, tab, url).await
    }

    /// Forgets what earlier pages of this tab reported.
    async fn clear_problems(&self, session: &BotSession, tab: &TabState) {
        for log in ["errors", "console"] {
            let _ = self
                .exec(
                    session.name(tab.place),
                    &args([log, "--clear"]),
                    COMMAND_TIMEOUT,
                )
                .await;
        }
    }

    /// What a look at a private page finds wrong: its script errors, what it logged as errors,
    /// and a page wider than its screen. A failed look for problems is no problem of the page.
    async fn problems(
        &self,
        session: &BotSession,
        tab: &TabState,
        action: &BrowserAction,
        picture: Option<PathBuf>,
    ) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        if let (Some(picture), Some(screen)) = (picture, tab.screen) {
            let full = matches!(action, BrowserAction::Screenshot { full_page, .. } if *full_page);
            let width = if full {
                picture_width(&picture)
            } else {
                self.page_width(session, tab).await
            };
            if let Some(width) = width.filter(|width| *width > screen.width) {
                found.push(format!(
                    "the page is {width} px wide on a screen of {} px, so it scrolls sideways",
                    screen.width
                ));
            }
        }
        for log in ["errors", "console"] {
            let Ok(reply) = self
                .exec(session.name(tab.place), &args([log]), COMMAND_TIMEOUT)
                .await
            else {
                continue;
            };
            for problem in logged_problems(&reply.data) {
                if !found.contains(&problem) {
                    found.push(problem);
                }
            }
        }
        found.truncate(MAX_PROBLEMS);
        found
    }

    /// How wide the whole page is, from a picture of it that is not kept.
    async fn page_width(&self, session: &BotSession, tab: &TabState) -> Option<u32> {
        let path = self
            .state_dir()
            .ok()?
            .join(format!("{}.png", uuid::Uuid::new_v4()));
        let whole = BrowserAction::Screenshot {
            full_page: true,
            name: None,
        };
        let command = command_args(&whole, Some(&path));
        let taken = self
            .exec(session.name(tab.place), &command, COMMAND_TIMEOUT)
            .await;
        let width = taken.ok().and_then(|_| picture_width(&path));
        let _ = std::fs::remove_file(&path);
        width
    }

    async fn open(&self, session: &BotSession, tab: &mut TabState, url: &str) -> Result<Value> {
        // A pinned session attaching afresh opens a tab of its own; it never takes one of the
        // operator's tabs.
        let (mut command, timeout) = if tab.open {
            (Vec::new(), COMMAND_TIMEOUT)
        } else {
            (self.connect_args(tab.place).await?, ATTACH_TIMEOUT)
        };
        command.extend(args(["open", url]));
        let name = session.name(tab.place);
        let mut reply = self.exec(name, &command, timeout).await?;
        if reply.code.as_deref() == Some("tab_gone") {
            // Its tab was closed (by the operator, or when the session last closed): bind a new
            // one on the attached session.
            tab.forget();
            reply = self
                .exec(name, &args(["tab", "new", url]), COMMAND_TIMEOUT)
                .await?;
        }
        if !reply.success {
            return Err(failure(reply));
        }
        tab.open = true;
        tab.refs.clear();
        let mut data = strip(reply.data);
        if let Some(object) = data.as_object_mut() {
            for noise in ["targetId", "tabId", "label", "total"] {
                object.remove(noise);
            }
        }
        Ok(data)
    }

    /// The page the bot's tab shows now.
    async fn current_url(&self, session: &BotSession, tab: &mut TabState) -> Result<String> {
        let reply = self
            .exec(
                session.name(tab.place),
                &args(["get", "url"]),
                COMMAND_TIMEOUT,
            )
            .await?;
        let reply = self.check_tab(tab, reply)?;
        Ok(reply.data["url"].as_str().unwrap_or_default().to_owned())
    }

    /// Reviews a read of a page on a site the bot may not visit yet: a click or a redirect can
    /// take its tab to a site nobody asked about.
    async fn review_reading(
        &self,
        ctx: &ToolContext,
        session: &BotSession,
        tab: &mut TabState,
    ) -> Result<()> {
        let url = self.current_url(session, tab).await?;
        let site = site_of(&url);
        if tab.may_visit(&site) {
            return Ok(());
        }
        self.review(ctx, Ask::Visit, &site, &url, "read the page its tab shows")
            .await?;
        tab.allow(Ask::Visit, site);
        Ok(())
    }

    /// Reviews the bot's first click, typing or pick on a site.
    async fn review_act(
        &self,
        ctx: &ToolContext,
        session: &BotSession,
        tab: &mut TabState,
        action: &BrowserAction,
    ) -> Result<()> {
        let url = self.current_url(session, tab).await?;
        let site = site_of(&url);
        if tab.act_sites.contains(&site) {
            return Ok(());
        }
        let what = describe(action, &tab.refs);
        self.review(ctx, Ask::Act, &site, &url, &what).await?;
        tab.allow(Ask::Act, site);
        Ok(())
    }

    /// The boundary reviewer's check of the bot's first visit or act on `site`; only a clear no
    /// is an error.
    async fn review(
        &self,
        ctx: &ToolContext,
        ask: Ask,
        site: &str,
        url: &str,
        what: &str,
    ) -> Result<()> {
        let outside: Vec<String> = ctx.source_reads.outside().into_iter().collect();
        let action = json!({
            "browser": match ask {
                Ask::Visit => "visit",
                Ask::Act => "act",
            },
            "site": site,
            "url": url,
            "wants_to": what,
            "outside_content_read": outside,
        });
        match boundary_review::review(ctx, REVIEWER, action, 120).await {
            Review::Deny(why) => Err(AppError::Validation(format!(
                "the reviewer did not let you {what} on {site}{}; do not try it another way",
                if why.is_empty() {
                    String::new()
                } else {
                    format!(": {why}")
                }
            ))),
            Review::Allow | Review::Uncertain => Ok(()),
        }
    }

    /// Turns a closed tab into a clear error and forgets it.
    fn check_tab(&self, tab: &mut TabState, reply: Reply) -> Result<Reply> {
        if reply.code.as_deref() == Some("tab_gone") {
            tab.forget();
            return Err(AppError::Validation(
                "your browser tab was closed (perhaps by the operator); open a page again".into(),
            ));
        }
        if !reply.success {
            return Err(failure(reply));
        }
        Ok(reply)
    }

    fn screenshot_path(&self, ctx: &ToolContext, name: Option<&str>) -> Result<(PathBuf, String)> {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let file = format!(
            "{stamp}-{}-{}.png",
            uuid::Uuid::new_v4(),
            file_stem(name.unwrap_or("page"))
        );
        let (dir, relative) = match ctx.workspace_override.as_deref() {
            Some(workspace) => (workspace.join("screenshots"), format!("screenshots/{file}")),
            None => (
                self.data_dir.join("documents").join("screenshots"),
                format!("documents/screenshots/{file}"),
            ),
        };
        std::fs::create_dir_all(&dir)?;
        Ok((dir.join(&file), relative))
    }

    /// Closes the tabs of bots idle longer than `idle_minutes`, and the headless browser once no
    /// bot has a tab.
    pub async fn close_idle(&self) {
        self.close_idle_after(idle_after(&self.config.load())).await;
    }

    async fn close_idle_after(&self, idle: Duration) {
        for session in self.all_sessions() {
            if session.idle_for() < idle {
                continue;
            }
            let Ok(mut tab) = session.tab.try_lock() else {
                continue;
            };
            if tab.open {
                self.close_tab(&session, &mut tab).await;
            }
        }
        self.keep_or_close_host().await;
    }

    /// Closes every bot's tab and the headless browser; the server is stopping.
    pub async fn shutdown(&self) {
        for session in self.all_sessions() {
            let mut tab = session.tab.lock().await;
            if tab.open {
                self.close_tab(&session, &mut tab).await;
            }
        }
        self.close_host().await;
    }

    /// Closes tabs a previous server run left open (it stopped without closing them), when the
    /// browser was ever used here. Starts nothing that was not already running.
    pub async fn close_leftovers(&self) {
        let path = self.configured_binary();
        if !path.is_file() {
            return;
        }
        let Ok(reply) = self
            .exec_with(
                &path,
                "default",
                &args(["session", "list"]),
                CLEANUP_TIMEOUT,
            )
            .await
        else {
            return;
        };
        for name in session_names(&reply.data) {
            if name.starts_with("bot-") || name.starts_with("own-") {
                let _ = self
                    .exec(&name, &args(["tab", "close"]), CLEANUP_TIMEOUT)
                    .await;
            }
            let _ = self.exec(&name, &args(["close"]), CLEANUP_TIMEOUT).await;
        }
    }

    async fn close_tab(&self, session: &BotSession, tab: &mut TabState) {
        // Closing the session alone would leave the tab open in the operator's Chrome.
        let name = session.name(tab.place);
        let _ = self
            .exec(name, &args(["tab", "close"]), CLEANUP_TIMEOUT)
            .await;
        let _ = self.exec(name, &args(["close"]), CLEANUP_TIMEOUT).await;
        tab.forget();
    }

    fn session_for(&self, bot: &str) -> Arc<BotSession> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .entry(bot.to_owned())
            .or_insert_with(|| {
                Arc::new(BotSession {
                    name: session_name("bot", bot),
                    private_name: session_name("own", bot),
                    last_used: Mutex::new(Instant::now()),
                    tab: tokio::sync::Mutex::new(TabState::default()),
                })
            })
            .clone()
    }

    fn all_sessions(&self) -> Vec<Arc<BotSession>> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.values().cloned().collect()
    }

    /// How a bot session reaches the browser: the operator's Chrome, or the shared headless one.
    async fn connect_args(&self, place: Place) -> Result<Vec<OsString>> {
        let config = self.config.load_full();
        let mode = match place {
            Place::Usual => config.mode,
            Place::Private => BrowserMode::Headless,
        };
        let target = match mode {
            BrowserMode::Chrome => match config.cdp.as_deref().map(str::trim) {
                Some(cdp) if !cdp.is_empty() => vec!["--cdp".into(), cdp.into()],
                _ => vec!["--auto-connect".into()],
            },
            BrowserMode::Headless => vec!["--cdp".into(), self.headless_host().await?.into()],
        };
        let mut command = target;
        command.push("--pin-tab".into());
        Ok(command)
    }

    /// The DevTools URL of the one headless browser every bot shares, launching it if needed.
    async fn headless_host(&self) -> Result<String> {
        let mut host = self.headless_host.lock().await;
        if let Some(url) = host.as_ref() {
            let alive = self
                .exec(HEADLESS_HOST, &args(["get", "cdp-url"]), COMMAND_TIMEOUT)
                .await
                .is_ok_and(|reply| reply.success);
            if alive {
                return Ok(url.clone());
            }
        }
        let launched = self
            .exec(
                HEADLESS_HOST,
                &args(["open", "about:blank"]),
                ATTACH_TIMEOUT,
            )
            .await?;
        if !launched.success {
            return Err(AppError::Agent(format!(
                "the server could not start a browser without a window; it needs Google Chrome or \
                 Chromium installed: {}",
                launched.error
            )));
        }
        let reply = self
            .exec(HEADLESS_HOST, &args(["get", "cdp-url"]), COMMAND_TIMEOUT)
            .await?;
        let url = cdp_url(&reply.data)
            .ok_or_else(|| AppError::Agent("headless browser reported no DevTools URL".into()))?;
        *host = Some(url.clone());
        Ok(url)
    }

    async fn keep_or_close_host(&self) {
        let headless = self.config.load().mode == BrowserMode::Headless;
        let any_open = self.all_sessions().iter().any(|session| {
            session.tab.try_lock().map_or(true, |tab| {
                tab.open && (headless || tab.place == Place::Private)
            })
        });
        if any_open {
            // A command resets the headless daemon's idle timer while bots still use it.
            if self.headless_host.lock().await.is_some() {
                let _ = self
                    .exec(HEADLESS_HOST, &args(["get", "cdp-url"]), CLEANUP_TIMEOUT)
                    .await;
            }
        } else {
            self.close_host().await;
        }
    }

    async fn close_host(&self) {
        let mut host = self.headless_host.lock().await;
        if host.take().is_some() {
            let _ = self
                .exec(HEADLESS_HOST, &args(["close"]), CLEANUP_TIMEOUT)
                .await;
        }
    }

    fn configured_binary(&self) -> PathBuf {
        self.config
            .load()
            .binary
            .clone()
            .unwrap_or_else(|| install::managed_path(&self.data_dir))
    }

    async fn binary(&self) -> Result<PathBuf> {
        if let Some(path) = self.config.load().binary.clone() {
            return Ok(path);
        }
        let mut cached = self.binary.lock().await;
        if let Some(path) = cached.as_ref().filter(|path| path.is_file()) {
            return Ok(path.clone());
        }
        let path = install::ensure_installed(&self.data_dir).await?;
        *cached = Some(path.clone());
        Ok(path)
    }

    async fn exec(&self, session: &str, command: &[OsString], timeout: Duration) -> Result<Reply> {
        let binary = self.binary().await?;
        self.exec_with(&binary, session, command, timeout).await
    }

    async fn exec_with(
        &self,
        binary: &Path,
        session: &str,
        command: &[OsString],
        timeout: Duration,
    ) -> Result<Reply> {
        let dir = self.state_dir()?;
        let config = self.config.load_full();
        let idle = idle_after(&config) + Duration::from_secs(5 * 60);
        let mut cmd = tokio::process::Command::new(binary);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AGENT_BROWSER_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&dir)
            .arg("--namespace")
            .arg(&self.namespace)
            .arg("--session")
            .arg(session)
            .arg("--json")
            .arg("--config")
            .arg(dir.join("agent-browser.json"))
            .arg("--action-policy")
            .arg(dir.join("policy.json"))
            .arg("--max-output")
            .arg(MAX_PAGE_CHARS.to_string())
            .arg("--idle-timeout")
            .arg(format!("{}s", idle.as_secs()))
            .args(command)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let child = cmd
            .spawn()
            .map_err(|e| AppError::Agent(format!("could not start agent-browser: {e}")))?;
        let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(output) => output?,
            Err(_) => {
                return Err(AppError::Agent(format!(
                    "the browser did not answer within {}s; if the operator's Chrome is asking \
                     to allow remote debugging, the operator must click Allow",
                    timeout.as_secs()
                )))
            }
        };
        parse_reply(&output.stdout).ok_or_else(|| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let tail: String = stderr.trim().chars().rev().take(600).collect();
            let tail: String = tail.chars().rev().collect();
            AppError::Agent(format!("agent-browser failed: {tail}"))
        })
    }

    /// agent-browser's own config and action policy for this install.
    fn state_dir(&self) -> Result<PathBuf> {
        let dir = self.data_dir.join("browser");
        std::fs::create_dir_all(&dir)?;
        let config = dir.join("agent-browser.json");
        if !config.is_file() {
            rushdino_common::fs_atomic::write_atomic(&config, b"{}\n")?;
        }
        let policy = dir.join("policy.json");
        let body = serde_json::to_vec_pretty(&json!({
            "default": "deny",
            "allow": ALLOWED_ACTIONS,
        }))
        .map_err(|e| AppError::Agent(e.to_string()))?;
        if std::fs::read(&policy).ok().as_deref() != Some(body.as_slice()) {
            rushdino_common::fs_atomic::write_atomic(&policy, &body)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&policy, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        Ok(dir)
    }
}

impl BotSession {
    /// The agent-browser session of this bot's tab in `place`.
    fn name(&self, place: Place) -> &str {
        match place {
            Place::Usual => &self.name,
            Place::Private => &self.private_name,
        }
    }

    fn touch(&self) {
        *self.last_used.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed()
    }
}

fn idle_after(config: &BrowserConfig) -> Duration {
    Duration::from_secs(u64::from(config.idle_minutes.max(1)) * 60)
}

fn args<const N: usize>(parts: [&str; N]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

/// The agent-browser command for one action; values follow `--` so text never reads as a flag.
fn command_args(action: &BrowserAction, screenshot: Option<&Path>) -> Vec<OsString> {
    let mut out: Vec<OsString> = Vec::new();
    let mut push = |part: &str| out.push(part.into());
    match action {
        BrowserAction::Resize(screen) => {
            push("set");
            push("viewport");
            push(&screen.width.to_string());
            push(&screen.height.to_string());
        }
        BrowserAction::Snapshot { interactive_only } => {
            push("snapshot");
            if *interactive_only {
                push("-i");
            }
        }
        BrowserAction::Click { target } => {
            push("click");
            push(&element(target));
        }
        BrowserAction::Fill { target, text } => {
            push("fill");
            push(&element(target));
            push("--");
            push(text);
        }
        BrowserAction::Type { target, text } => {
            push("type");
            push(&element(target));
            push("--");
            push(text);
        }
        BrowserAction::Press { key } => {
            push("press");
            push("--");
            push(key);
        }
        BrowserAction::Select { target, values } => {
            push("select");
            push(&element(target));
            push("--");
            for value in values {
                push(value);
            }
        }
        BrowserAction::Check { target, checked } => {
            push(if *checked { "check" } else { "uncheck" });
            push(&element(target));
        }
        BrowserAction::Hover { target } => {
            push("hover");
            push(&element(target));
        }
        BrowserAction::Scroll { direction, pixels } => {
            push("scroll");
            push(direction.as_str());
            if let Some(pixels) = pixels {
                push(&pixels.to_string());
            }
        }
        BrowserAction::Back => push("back"),
        BrowserAction::Forward => push("forward"),
        BrowserAction::Reload => push("reload"),
        BrowserAction::Wait { text, ms } => {
            push("wait");
            match (text, ms) {
                (Some(text), _) => {
                    push("--text");
                    push(text);
                }
                (None, Some(ms)) => push(&ms.min(&30_000).to_string()),
                (None, None) => {
                    push("--load");
                    push("load");
                }
            }
        }
        BrowserAction::GetText { target } => {
            push("get");
            push("text");
            push(&target.as_deref().map_or_else(|| "body".to_owned(), element));
        }
        BrowserAction::Screenshot { full_page, .. } => {
            push("screenshot");
            if *full_page {
                push("--full");
            }
            if let Some(path) = screenshot {
                out.push("--".into());
                out.push(path.as_os_str().to_owned());
            }
        }
        BrowserAction::Open { .. } | BrowserAction::Close => {}
    }
    out
}

/// A snapshot ref (`e3`, `@e3`) as agent-browser expects it; anything else is a selector.
fn element(target: &str) -> String {
    let target = target.trim();
    let bare = target.strip_prefix('@').unwrap_or(target);
    let is_ref =
        bare.len() > 1 && bare.starts_with('e') && bare[1..].chars().all(|c| c.is_ascii_digit());
    if is_ref {
        format!("@{bare}")
    } else {
        target.to_owned()
    }
}

/// The page a bot may open: http(s) only. A bare host gets `https://`, and one on the machine
/// itself `http://`, which is what a server under development speaks.
fn web_url(url: &str) -> Result<String> {
    let url = url.trim();
    let candidate = if url.contains("://") {
        url.to_owned()
    } else {
        let local = url::Url::parse(&format!("http://{url}"))
            .ok()
            .filter(|u| match u.host() {
                Some(url::Host::Domain(host)) => {
                    host == "localhost" || host.ends_with(".localhost")
                }
                Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            });
        format!("{}://{url}", if local.is_some() { "http" } else { "https" })
    };
    let parsed = url::Url::parse(&candidate)
        .map_err(|_| AppError::Validation(format!("not a web address: {url}")))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::Validation(
            "the browser opens only http and https pages".into(),
        ));
    }
    Ok(parsed.to_string())
}

/// The site a review covers: the page's host without `www.`.
fn site_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .map(|host| host.trim_start_matches("www.").to_owned())
        .unwrap_or_else(|| url.to_owned())
}

/// A short name whatever the bot's ID: agent-browser puts it into the path of a socket under the
/// home folder, and macOS takes 103 bytes for the whole path. A bot's UUID alone is too long.
fn session_name(kind: &str, bot: &str) -> String {
    let digest = Sha256::digest(bot.as_bytes());
    format!("{kind}-{}", hex::encode(&digest[..6]))
}

fn file_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .trim_end_matches(".png")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let stem = stem.trim_matches('-');
    if stem.is_empty() {
        "page".to_owned()
    } else {
        stem.to_owned()
    }
}

/// What the bot is about to do, in words the operator can judge.
fn describe(action: &BrowserAction, refs: &HashMap<String, String>) -> String {
    let named = |target: &str| {
        let key = element(target);
        refs.get(key.trim_start_matches('@'))
            .cloned()
            .unwrap_or(key)
    };
    let quoted = |text: &str| {
        let short: String = text.chars().take(80).collect();
        if short.len() < text.len() {
            format!("\"{short}…\"")
        } else {
            format!("\"{short}\"")
        }
    };
    match action {
        BrowserAction::Click { target } => format!("click {}", named(target)),
        BrowserAction::Fill { target, text } | BrowserAction::Type { target, text } => {
            format!("type {} into {}", quoted(text), named(target))
        }
        BrowserAction::Press { key } => format!("press {key}"),
        BrowserAction::Select { target, values } => {
            format!("choose {} in {}", quoted(&values.join(", ")), named(target))
        }
        BrowserAction::Check { target, checked } => format!(
            "{} {}",
            if *checked { "tick" } else { "untick" },
            named(target)
        ),
        _ => "act on the page".to_owned(),
    }
}

/// The last JSON object agent-browser printed (warnings go to stderr, the answer to stdout).
fn parse_reply(stdout: &[u8]) -> Option<Reply> {
    let text = String::from_utf8_lossy(stdout);
    let value = text
        .lines()
        .rev()
        .filter(|line| line.trim_start().starts_with('{'))
        .find_map(|line| serde_json::from_str::<Value>(line).ok())?;
    let object = value.as_object()?;
    Some(Reply {
        success: object.get("success").and_then(Value::as_bool)?,
        data: object.get("data").cloned().unwrap_or(Value::Null),
        error: object
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        code: object
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn failure(reply: Reply) -> AppError {
    let message = if reply.error.is_empty() {
        "the browser command failed".to_owned()
    } else {
        reply.error
    };
    let hint = if message.contains("No running Chrome") || message.contains("Auto-launch failed") {
        " Ask the operator to open Chrome (version 144 or newer) and turn on remote debugging \
         once at chrome://inspect/#remote-debugging; Chrome then asks them to Allow."
    } else {
        ""
    };
    AppError::Agent(format!("{message}{hint}"))
}

/// Drops agent-browser's launch bookkeeping from an answer.
fn strip(mut data: Value) -> Value {
    if let Some(object) = data.as_object_mut() {
        object.remove("lifecycle");
    }
    data
}

/// The tool's answer for `action`, keeping what the bot needs and remembering snapshot refs.
fn shape(
    action: &BrowserAction,
    tab: &mut TabState,
    data: Value,
    shot: Option<(PathBuf, String)>,
) -> Value {
    let data = strip(data);
    match action {
        BrowserAction::Snapshot { .. } => {
            tab.refs = refs_of(&data);
            json!({
                "url": data["origin"],
                "page": data["snapshot"],
            })
        }
        BrowserAction::GetText { .. } => json!({
            "url": data["origin"],
            "text": data["text"],
        }),
        BrowserAction::Resize(screen) => json!({
            "width": screen.width,
            "height": screen.height,
        }),
        BrowserAction::Screenshot { .. } => {
            let (path, relative) = shot.unwrap_or_default();
            json!({
                "path": path,
                "relativePath": relative,
            })
        }
        _ => {
            let mut object = data.as_object().cloned().unwrap_or_else(Map::new);
            object.remove("origin");
            Value::Object(object)
        }
    }
}

fn picture_width(path: &Path) -> Option<u32> {
    image::image_dimensions(path).ok().map(|(width, _)| width)
}

/// The errors in an answer of agent-browser's `errors` or `console`, each cut to a line or two.
fn logged_problems(data: &Value) -> Vec<String> {
    let thrown = data["errors"].as_array().into_iter().flatten();
    let logged = data["messages"].as_array().into_iter().flatten();
    thrown
        .chain(logged.filter(|message| message["type"] == "error"))
        .filter_map(|entry| entry["text"].as_str())
        .map(|text| text.trim().chars().take(MAX_PROBLEM_CHARS).collect())
        .filter(|text: &String| !text.is_empty())
        .collect()
}

fn refs_of(data: &Value) -> HashMap<String, String> {
    data["refs"]
        .as_object()
        .map(|refs| {
            refs.iter()
                .map(|(key, entry)| {
                    let name = entry["name"].as_str().unwrap_or_default();
                    let role = entry["role"].as_str().unwrap_or_default();
                    (key.clone(), format!("{role} \"{name}\""))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn session_names(data: &Value) -> Vec<String> {
    data["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .as_str()
                .or_else(|| entry["name"].as_str())
                .map(str::to_owned)
        })
        .collect()
}

fn cdp_url(data: &Value) -> Option<String> {
    ["cdpUrl", "url", "cdp_url"]
        .iter()
        .find_map(|key| data[*key].as_str())
        .map(str::to_owned)
}

#[cfg(test)]
#[path = "browser_tests.rs"]
mod tests;
