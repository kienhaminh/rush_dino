//! The WebKit half: a page's web view, what serves its files, and what listens to it.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use futures::channel::oneshot;
use gpui::{App, NativeView, Window};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, Message as _,
    define_class, msg_send,
};
use objc2_app_kit::{NSAppearance, NSAppearanceCustomization as _, NSImage};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSNumber, NSObject, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest, ns_string,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentWorld, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler, WKSnapshotConfiguration,
    WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{LookAt, MAX_PROBLEMS, PageEvent, Seen};
use crate::client::PageFiles;
use crate::frame_render::imp::{self, RuleList};

/// The app's own scheme. Each page has its own host, so each is its own origin.
const SCHEME: &str = "rushpage";
const AGENT: &str = include_str!("agent.js");
/// A bot's look waits this long for the page to load, settle and be drawn.
const LOOK_LIMIT: Duration = Duration::from_secs(9);

/// What a page may do, said to the page itself: its own scripts and what is beside it, no more.
const POLICY: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
media-src data: blob:; connect-src 'self' data: blob:; worker-src blob:; base-uri 'none'; \
form-action 'none'";

/// Every load but the page's own scheme and what is already in the page is refused.
const PAGE_RULES: RuleList = RuleList {
    name: "rushdino-pages",
    rules: r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^rushpage:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^blob:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}}
]"#,
};

/// The rules every page runs under. Without them no page runs.
pub fn with_rules(
    mtm: MainThreadMarker,
    callback: impl FnOnce(Result<Retained<WKContentRuleList>, String>) + 'static,
) {
    imp::with_rules(PAGE_RULES, mtm, callback);
}

type Task = ProtocolObject<dyn WKURLSchemeTask>;

pub struct Ivars {
    files: PageFiles,
    /// The page's name in its folder, and its text as last given.
    name: String,
    text: RefCell<Rc<str>>,
    kind: &'static str,
    /// The address the page is at.
    address: String,
    /// The next main-frame navigation is the app's own load.
    expected: Cell<bool>,
    loaded: Cell<bool>,
    /// Where the user has scrolled to, for the next load to go back to.
    scrolled: Cell<(f64, f64)>,
    problems: Cell<usize>,
    /// Requests still being answered. WebKit takes no answer to one it has given up.
    open: RefCell<HashMap<usize, Retained<Task>>>,
    told: Box<dyn Fn(PageEvent)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct RushPageBridge;

    unsafe impl NSObjectProtocol for RushPageBridge {}

    unsafe impl WKURLSchemeHandler for RushPageBridge {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &Task) {
            self.serve(task);
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, task: &Task) {
            self.ivars().open.borrow_mut().remove(&key(task));
        }
    }

    unsafe impl WKScriptMessageHandler for RushPageBridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let Some(said) = body.downcast_ref::<NSString>() else {
                return;
            };
            let said = said.to_string();
            let (kind, said) = said.split_once('\n').unwrap_or((said.as_str(), ""));
            let ivars = self.ivars();
            match kind {
                "problem" => {
                    let count = ivars.problems.get();
                    if count < MAX_PROBLEMS {
                        ivars.problems.set(count + 1);
                        (ivars.told)(PageEvent::Problem(said.to_owned()));
                    }
                }
                "scroll" => {
                    let mut at = said.split(' ').filter_map(|n| n.parse().ok());
                    if let (Some(x), Some(y)) = (at.next(), at.next()) {
                        ivars.scrolled.set((x, y));
                    }
                }
                "link" => (ivars.told)(PageEvent::Link(said.to_owned())),
                "page" => (ivars.told)(PageEvent::Page(said.to_owned())),
                _ => {}
            }
        }
    }

    unsafe impl WKNavigationDelegate for RushPageBridge {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let ivars = self.ivars();
            let url = unsafe { action.request() }
                .URL()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string())
                .unwrap_or_default();
            let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
            // The page stays where it is: it may jump within itself, and hold frames it wrote.
            let within = url
                .strip_prefix(&ivars.address)
                .is_some_and(|rest| rest.starts_with('#'));
            let allowed = if main {
                ivars.expected.replace(false) || within
            } else {
                url.starts_with("about:")
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let ivars = self.ivars();
            ivars.loaded.set(true);
            let (x, y) = ivars.scrolled.get();
            if (x, y) != (0., 0.)
                && let Some(mtm) = MainThreadMarker::new()
            {
                call(view, &format!("scrollTo({x}, {y})"), mtm, |_| ());
            }
            (ivars.told)(PageEvent::Loaded);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, _view: &WKWebView, _nav: Option<&WKNavigation>, error: &NSError) {
            (self.ivars().told)(PageEvent::Problem(error.localizedDescription().to_string()));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _view: &WKWebView) {
            self.ivars().loaded.set(false);
            (self.ivars().told)(PageEvent::Stopped);
        }
    }
);

fn key(task: &Task) -> usize {
    std::ptr::from_ref(task).cast::<()>() as usize
}

impl RushPageBridge {
    /// Answers with the page's own text, or reads a file beside it away from the main thread.
    fn serve(&self, task: &Task) {
        let ivars = self.ivars();
        let path = unsafe { task.request() }
            .URL()
            .and_then(|url| url.path())
            .map(|path| path.to_string())
            .unwrap_or_default();
        let path = path.trim_start_matches('/').to_owned();
        ivars.open.borrow_mut().insert(key(task), task.retain());
        if path == ivars.name {
            let text = ivars.text.borrow().clone();
            self.answer(key(task), Some((text.as_bytes(), ivars.kind)));
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (files, asked) = (ivars.files.clone(), key(task));
        let bridge = MainThreadBound::new(self.retain(), mtm);
        std::thread::spawn(move || {
            let found = files.read(&path);
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
                bridge
                    .into_inner(mtm)
                    .answer(asked, found.as_ref().map(|(b, k)| (b.as_slice(), *k)));
            });
        });
    }

    fn answer(&self, asked: usize, found: Option<(&[u8], &str)>) {
        let Some(task) = self.ivars().open.borrow_mut().remove(&asked) else {
            return;
        };
        let Some(url) = unsafe { task.request() }.URL() else {
            return;
        };
        let (status, (body, kind)) = match found {
            Some(found) => (200, found),
            None => (404, (&[][..], "text/plain")),
        };
        let headers = NSDictionary::from_retained_objects(
            &[
                ns_string!("Content-Type"),
                ns_string!("Content-Security-Policy"),
                ns_string!("Cache-Control"),
            ],
            &[
                NSString::from_str(kind),
                NSString::from_str(POLICY),
                NSString::from_str("no-store"),
            ],
        );
        let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
            NSHTTPURLResponse::alloc(),
            &url,
            status,
            Some(ns_string!("HTTP/1.1")),
            Some(&headers),
        );
        let Some(response) = response else { return };
        unsafe {
            task.didReceiveResponse(&response);
            task.didReceiveData(&NSData::with_bytes(body));
            task.didFinish();
        }
    }
}

fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(ns_string!("rushdino"), mtm) }
}

/// Runs an async function body in the app's own world of the page, for a string.
fn call(
    view: &WKWebView,
    body: &str,
    mtm: MainThreadMarker,
    then: impl FnOnce(Option<String>) + 'static,
) {
    let then = Cell::new(Some(then));
    let done = RcBlock::new(move |value: *mut AnyObject, _: *mut NSError| {
        let value = unsafe { value.as_ref() }
            .and_then(|value| value.downcast_ref::<NSString>())
            .map(|value| value.to_string());
        if let Some(then) = then.take() {
            then(value);
        }
    });
    unsafe {
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(body),
            None,
            None,
            &world(mtm),
            Some(&done),
        )
    };
}

/// A page running in its web view. Dropping it ends the page.
pub struct WebPage {
    view: Retained<WKWebView>,
    /// The view's delegate, which it holds weakly.
    bridge: Retained<RushPageBridge>,
    dark: Cell<Option<bool>>,
    quiet: Cell<bool>,
}

impl WebPage {
    /// An empty view for the page called `name`; [`WebPage::show`] gives it its text. `told`
    /// hears what the page says, on the main thread.
    pub fn new(
        files: PageFiles,
        name: &str,
        (width, height): (f64, f64),
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let id = uuid::Uuid::new_v4();
        let path: String = name
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect();
        let svg = name.to_ascii_lowercase().ends_with(".svg");
        let bridge = RushPageBridge::alloc(mtm).set_ivars(Ivars {
            files,
            name: name.to_owned(),
            text: RefCell::new("".into()),
            kind: if svg {
                "image/svg+xml; charset=utf-8"
            } else {
                "text/html; charset=utf-8"
            },
            address: format!("{SCHEME}://{id}/{path}"),
            expected: Cell::new(false),
            loaded: Cell::new(false),
            scrolled: Cell::new((0., 0.)),
            problems: Cell::new(0),
            open: RefCell::default(),
            told: Box::new(told),
        });
        let bridge: Retained<RushPageBridge> = unsafe { msg_send![super(bridge), init] };
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(width, height));
        // Never give a page a file or server address, the user's profile or a native channel.
        let view = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*bridge)),
                &NSString::from_str(SCHEME),
            );
            let controller = config.userContentController();
            controller.addContentRuleList(rules);
            controller.addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(AGENT),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                    &world(mtm),
                ),
            );
            controller.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*bridge),
                &world(mtm),
                ns_string!("rushPage"),
            );
            let view =
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*bridge)));
            view
        };
        Self {
            view,
            bridge,
            dark: Cell::new(None),
            quiet: Cell::new(false),
        }
    }

    /// Runs `text` as the page, where the user had scrolled to if it was already running.
    pub fn show(&self, text: &str) {
        let ivars = self.bridge.ivars();
        *ivars.text.borrow_mut() = text.into();
        ivars.problems.set(0);
        ivars.expected.set(true);
        let Some(url) = NSURL::URLWithString(&NSString::from_str(&ivars.address)) else {
            return;
        };
        unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
    }

    /// What `prefers-color-scheme` says to the page.
    pub fn set_dark(&self, dark: bool) {
        if self.dark.replace(Some(dark)) == Some(dark) {
            return;
        }
        let name = unsafe {
            if dark {
                objc2_app_kit::NSAppearanceNameDarkAqua
            } else {
                objc2_app_kit::NSAppearanceNameAqua
            }
        };
        self.view
            .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    }

    /// Stops what the page plays while nobody sees it, or lets it go on.
    pub fn quiet(&self, quiet: bool) {
        if self.quiet.replace(quiet) != quiet {
            unsafe {
                self.view
                    .setAllMediaPlaybackSuspended_completionHandler(quiet, None)
            };
        }
    }

    /// The view as an element of `window`, which the page then stays in.
    pub fn attach(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<NativeView> {
        // SAFETY: a live NSView that has never been in another view.
        unsafe { NativeView::new(NonNull::from(&*self.view).cast(), window, cx) }
    }

    /// The view's area as a PNG.
    fn snapshot(
        &self,
        width: f64,
        mtm: MainThreadMarker,
        then: impl FnOnce(Result<Vec<u8>, String>) + 'static,
    ) {
        let config = unsafe { WKSnapshotConfiguration::new(mtm) };
        unsafe { config.setSnapshotWidth(Some(&NSNumber::new_f64(width))) };
        let then = Cell::new(Some(then));
        let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let result = match unsafe { image.as_ref() } {
                Some(image) => imp::png(image),
                None => Err(unsafe { error.as_ref() }.map_or_else(
                    || "The page could not be drawn".to_owned(),
                    |e| e.localizedDescription().to_string(),
                )),
            };
            if let Some(then) = then.take() {
                then(result);
            }
        });
        unsafe {
            self.view
                .takeSnapshotWithConfiguration_completionHandler(Some(&config), &done)
        };
    }
}

impl Drop for WebPage {
    fn drop(&mut self) {
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.stopLoading();
            let controller = self.view.configuration().userContentController();
            controller.removeAllScriptMessageHandlers();
            controller.removeAllUserScripts();
        }
        self.bridge.ivars().open.borrow_mut().clear();
    }
}

/// A page out of sight, kept until its picture is taken.
struct Looking {
    page: WebPage,
    at: LookAt,
    problems: Rc<RefCell<Vec<String>>>,
    reply: oneshot::Sender<Result<Seen, String>>,
}

thread_local! {
    static LOOKS: RefCell<HashMap<uuid::Uuid, Looking>> = RefCell::new(HashMap::new());
}

pub(super) async fn look(
    files: PageFiles,
    name: String,
    text: String,
    at: LookAt,
) -> Result<Seen, String> {
    let (reply, seen) = oneshot::channel();
    let id = uuid::Uuid::new_v4();
    DispatchQueue::main().exec_async(move || {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        with_rules(mtm, move |rules| match rules {
            Ok(rules) => begin_look(id, files, &name, &text, at, &rules, reply, mtm),
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        });
    });
    match tokio::time::timeout(LOOK_LIMIT, seen).await {
        Ok(seen) => seen.map_err(|_| "The page stopped before it was drawn".to_owned())?,
        Err(_) => {
            DispatchQueue::main().exec_async(move || {
                LOOKS.with(|looks| looks.borrow_mut().remove(&id));
            });
            Err(format!(
                "The page did not finish loading in {} seconds; one of its scripts may never end",
                LOOK_LIMIT.as_secs()
            ))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn begin_look(
    id: uuid::Uuid,
    files: PageFiles,
    name: &str,
    text: &str,
    at: LookAt,
    rules: &WKContentRuleList,
    reply: oneshot::Sender<Result<Seen, String>>,
    mtm: MainThreadMarker,
) {
    let problems = Rc::new(RefCell::new(Vec::new()));
    let heard = problems.clone();
    let page = WebPage::new(
        files,
        name,
        (f64::from(at.width), f64::from(at.height)),
        rules,
        move |event| match event {
            PageEvent::Loaded => settle(id),
            PageEvent::Problem(problem) => heard.borrow_mut().push(problem),
            PageEvent::Stopped => finish(id, Err("The page's process stopped".to_owned())),
            PageEvent::Link(_) | PageEvent::Page(_) => {}
        },
        mtm,
    );
    // A page out of sight is never told to draw a frame, so its animations would not start.
    unsafe {
        page.view
            .configuration()
            .userContentController()
            .addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    ns_string!(
                        "window.requestAnimationFrame = (draw) => setTimeout(() => draw(performance.now()), 16);\
                         window.cancelAnimationFrame = clearTimeout;"
                    ),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                ),
            );
    }
    page.set_dark(false);
    page.show(text);
    LOOKS.with(|looks| {
        looks.borrow_mut().insert(
            id,
            Looking {
                page,
                at,
                problems,
                reply,
            },
        )
    });
}

/// Lets the page's fonts and first scripts finish, then takes its picture.
fn settle(id: uuid::Uuid) {
    LOOKS.with(|looks| {
        let looks = looks.borrow();
        let (Some(looking), Some(mtm)) = (looks.get(&id), MainThreadMarker::new()) else {
            return;
        };
        let body = format!(
            "const pause = (ms) => new Promise((done) => setTimeout(done, ms));\
             if (document.fonts) await Promise.race([document.fonts.ready, pause(1500)]);\
             await pause(500);\
             scrollTo(0, {});\
             await pause(200);\
             const root = document.scrollingElement || document.documentElement;\
             return String(root.scrollHeight);",
            looking.at.top
        );
        call(&looking.page.view, &body, mtm, move |height| {
            let height = height.and_then(|h| h.parse::<f64>().ok()).unwrap_or(0.);
            picture(id, height as u32);
        });
    });
}

fn picture(id: uuid::Uuid, page_height: u32) {
    LOOKS.with(|looks| {
        let looks = looks.borrow();
        let (Some(looking), Some(mtm)) = (looks.get(&id), MainThreadMarker::new()) else {
            return;
        };
        let problems = looking.problems.clone();
        looking
            .page
            .snapshot(f64::from(looking.at.width), mtm, move |picture| {
                let problems = problems.borrow().clone();
                finish(
                    id,
                    picture.map(|picture| Seen {
                        picture,
                        page_height,
                        problems,
                    }),
                );
            });
    });
}

/// Replies once and ends the page, after WebKit's callback has returned.
fn finish(id: uuid::Uuid, seen: Result<Seen, String>) {
    DispatchQueue::main().exec_async(move || {
        if let Some(looking) = LOOKS.with(|looks| looks.borrow_mut().remove(&id)) {
            let _ = looking.reply.send(seen);
        }
    });
}
