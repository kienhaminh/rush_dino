//! The WebKit half: a page's web view, what serves its files, and what listens to it.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime, MainThreadBound};
use futures::channel::oneshot;
use gpui::{App, NativeView, Window};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, Message as _,
    define_class, msg_send, sel,
};
use objc2_app_kit::{NSAppearance, NSAppearanceCustomization as _, NSImage};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSNumber, NSObject, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest, ns_string,
};
use objc2_pdf_kit::{PDFDisplayBox, PDFDocument, PDFPage};
use objc2_web_kit::{
    WKContentRuleList, WKContentWorld, WKFrameInfo, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKPDFConfiguration, WKScriptMessage,
    WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKSnapshotConfiguration,
    WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{LookAt, MAX_PROBLEMS, PAPER, PageEvent, PageSource, Seen, Take, encoded};
use crate::client::{PageFiles, PageHost};
use crate::render::frame::imp::{self, RuleList};

/// The app's own scheme. Each page has its own host, so each is its own origin.
const SCHEME: &str = "rushpage";
const AGENT: &str = include_str!("agent.js");
/// What a page of My Space gets, in its own world, and what tells the app of the user's clicks in
/// it.
const PAGE: &str = include_str!("page.js");
const ACTS: &str = include_str!("acts.js");
/// Where `page.js` finds what the page keeps. No file has such a name.
const DATA: &str = ".data";
/// The canvas board's page, its script, and what works for it inside each frame. None of the
/// frames can see `%KEY%`, which tells the board's own messages from theirs.
const BOARD_PAGE: &str = include_str!("board.html");
const BOARD: &str = include_str!("board.js");
const FRAME: &str = include_str!("frame.js");

/// What lays out and mends the page of an Office file.
const OFFICE: &str = include_str!("office.js");
/// What reads the words of a slide, and what lays a document out as sheets of paper.
const WORDS: &str = include_str!("words.js");
const SHEETS: &str = include_str!("paper.js");
/// The room around the text of a sheet, in points.
const MARGIN: f64 = 72.0;
/// A bot's look waits this long for the page to load, settle and be drawn.
const LOOK_LIMIT: Duration = Duration::from_secs(9);
/// A long document has more pages to draw.
const PAPER_LIMIT: Duration = Duration::from_secs(60);
/// And this long for what the page asked the app for.
const LOOK_ANSWERS: Duration = Duration::from_secs(6);
/// A page that is closed has this long to say that it can hear it.
const CLOSING_LIMIT: Duration = Duration::from_secs(2);

/// What a page may do, said to the page itself: its own scripts and files, no more.
const POLICY: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
media-src data: blob:; connect-src 'self' data: blob:; worker-src blob:; base-uri 'none'; \
form-action 'none'";

/// The board's own page runs nothing and shows only frames and pictures the app serves.
const BOARD_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src rushpage:; \
frame-src rushpage:; base-uri 'none'; form-action 'none'";

/// An Office file's page runs nothing. It shows the pictures made with it.
const OFFICE_POLICY: &str = "default-src 'none'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data:; font-src data:; base-uri 'none'; form-action 'none'";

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

/// The look a view of the platform takes from the app's theme.
pub fn appearance(dark: bool) -> Option<Retained<NSAppearance>> {
    // SAFETY: AppKit exports both names as immutable, process-lifetime NSString constants.
    let name = unsafe {
        if dark {
            objc2_app_kit::NSAppearanceNameDarkAqua
        } else {
            objc2_app_kit::NSAppearanceNameAqua
        }
    };
    NSAppearance::appearanceNamed(name)
}

type Task = ProtocolObject<dyn WKURLSchemeTask>;
/// Settles the promise a page holds: with a value, or with what went wrong.
type Reply = dyn Fn(*mut AnyObject, *mut NSString);

/// Text the app gives a web view to run, at a host of its own.
struct Document {
    /// Its name in the folder, which other files beside it are found from.
    name: String,
    text: Rc<[u8]>,
    kind: &'static str,
    policy: &'static str,
}

pub struct Ivars {
    files: RefCell<PageFiles>,
    /// What the app does for a page of My Space.
    host: Option<PageHost>,
    /// The files the page, or each frame of a board, asked for since it started, by its host.
    /// Those that were not there count too.
    asked_for: RefCell<HashMap<String, HashSet<String>>>,
    /// Files the frames of a board get from the app, not from the Space.
    made: RefCell<HashMap<String, Rc<[u8]>>>,
    documents: RefCell<HashMap<String, Document>>,
    /// The address the page is at.
    address: String,
    /// Where the user has scrolled to, for the next load to go back to.
    scrolled: Cell<(f64, f64)>,
    /// How many problems each frame has told of since it got its text.
    problems: RefCell<HashMap<String, usize>>,
    /// Requests still being answered. WebKit takes no answer to one it has given up.
    open: RefCell<HashSet<usize>>,
    told: Box<dyn Fn(PageEvent)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct RushPageBridge;

    // SAFETY: The bridge inherits NSObject's implementation without overriding its methods.
    unsafe impl NSObjectProtocol for RushPageBridge {}

    // SAFETY: Both selectors match WKURLSchemeHandler. WebKit serializes start and stop on
    // the main thread, where removing a task from open cancels any pending reply.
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

    // SAFETY: The selector takes WebKit's controller and message on the main thread.
    // Only owned Rust strings escape the callback.
    unsafe impl WKScriptMessageHandler for RushPageBridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let Some(said) = message_text(message) else {
                return;
            };
            let (kind, said) = said.split_once('\n').unwrap_or((said.as_str(), ""));
            let ivars = self.ivars();
            match kind {
                "problem" => {
                    // SAFETY: The main-thread callback supplies a live message with a retained frame.
                    let frame = unsafe { message.frameInfo() };
                    let (host, said) = match self.frame_of(&frame) {
                        Some((host, name)) => (host, format!("{name}: {said}")),
                        None => (String::new(), said.to_owned()),
                    };
                    let count = {
                        let mut problems = ivars.problems.borrow_mut();
                        let count = problems.entry(host).or_default();
                        *count += 1;
                        *count
                    };
                    if count <= MAX_PROBLEMS {
                        (ivars.told)(PageEvent::Problem(said));
                    }
                }
                // Only the board's page says this; a frame's script world has no such word.
                "board" => {
                    if from_main_frame(message) {
                        (ivars.told)(PageEvent::Board(said.to_owned()));
                    }
                }
                "scroll" => {
                    let mut at = said.split(' ').filter_map(|n| n.parse().ok());
                    if let (Some(x), Some(y)) = (at.next(), at.next()) {
                        ivars.scrolled.set((x, y));
                    }
                }
                "act" => {
                    if let Some(host) = &ivars.host {
                        host.acted(said);
                    }
                }
                "link" => (ivars.told)(PageEvent::Link(said.to_owned())),
                "file" => (ivars.told)(PageEvent::File(said.to_owned())),
                _ => {}
            }
        }
    }

    // SAFETY: Reply matches WebKit's (id, NSString *) block. We copy it before returning
    // and remove its one entry from ASKED on the main thread before invoking it.
    unsafe impl WKScriptMessageHandlerWithReply for RushPageBridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn asked(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
            reply: &block2::DynBlock<Reply>,
        ) {
            // A frame the page wrote gets no answer: WebKit fails its promise.
            if from_main_frame(message)
                && let Some(body) = message_text(message)
            {
                self.ask(body, reply.copy());
            }
        }
    }

    // SAFETY: The selectors use WKNavigationDelegate's nullable navigation arguments
    // and main-thread callbacks. Each policy decision is called once before returning.
    unsafe impl WKNavigationDelegate for RushPageBridge {
        #[unsafe(method(webView:didCommitNavigation:))]
        fn started(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let ivars = self.ivars();
            ivars.asked_for.borrow_mut().clear();
            if ivars.host.is_some() {
                ivars.problems.borrow_mut().clear();
            }
            (ivars.told)(PageEvent::Started);
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let ivars = self.ivars();
            // SAFETY: WebKit lends the action on the main thread. A new window has no
            // target frame, so query isMainFrame only on a retained, present frame.
            let (request, main) = unsafe {
                (
                    action.request(),
                    action
                        .targetFrame()
                        .is_some_and(|frame| frame.isMainFrame()),
                )
            };
            let address = request.URL();
            let url = address
                .as_ref()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string())
                .unwrap_or_default();
            // The page stays where it is: it may load again, jump within itself, and hold frames it
            // wrote. A board's frames stay at the documents they were given.
            let allowed = if main {
                url.strip_prefix(&ivars.address)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['#', '?']))
            } else {
                url.starts_with("about:") || address.is_some_and(|url| self.document_at(&url))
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
            (self.ivars().told)(PageEvent::Stopped);
        }
    }
);

fn message_text(message: &WKScriptMessage) -> Option<String> {
    // SAFETY: The message is live on WebKit's main thread. Its body can have several
    // Foundation types, so check the class before reading it as a string.
    let body = unsafe { message.body() };
    body.downcast_ref::<NSString>().map(ToString::to_string)
}

fn from_main_frame(message: &WKScriptMessage) -> bool {
    // SAFETY: Both getters run on the main thread while the message and frame are live.
    unsafe { message.frameInfo().isMainFrame() }
}

/// A page's request the app is working on.
struct Asked {
    bridge: Retained<RushPageBridge>,
    reply: RcBlock<Reply>,
}

thread_local! {
    /// Kept on the main thread, where the answers are given.
    static ASKED: RefCell<HashMap<uuid::Uuid, Asked>> = RefCell::default();
}

fn key(task: &Task) -> usize {
    std::ptr::from_ref(task).cast::<()>() as usize
}

impl RushPageBridge {
    /// The host and path an address names.
    fn parts(url: &NSURL) -> (String, String) {
        let host = url.host().map(|host| host.to_string()).unwrap_or_default();
        let path = url.path().map(|path| path.to_string()).unwrap_or_default();
        (host, path.trim_start_matches('/').to_owned())
    }

    fn document_at(&self, url: &NSURL) -> bool {
        let (host, path) = Self::parts(url);
        let documents = self.ivars().documents.borrow();
        documents.get(&host).is_some_and(|doc| doc.name == path)
    }

    /// The board's frame a message came from: its host and its name. The one page of a view has
    /// no need of them.
    fn frame_of(&self, frame: &WKFrameInfo) -> Option<(String, String)> {
        // SAFETY: The script handler retains this frame throughout the main-thread lookup.
        if unsafe { frame.isMainFrame() } {
            return None;
        }
        // SAFETY: The same live frame returns a retained request, whose URL may be absent.
        let request = unsafe { frame.request() };
        let url = request.URL()?;
        let (host, _) = Self::parts(&url);
        let documents = self.ivars().documents.borrow();
        let name = documents.get(&host)?.name.clone();
        Some((host, name))
    }

    /// Has the app do what the page asks, and settles its promise.
    fn ask(&self, request: String, reply: RcBlock<Reply>) {
        let Some(host) = self.ivars().host.clone() else {
            return;
        };
        let id = uuid::Uuid::new_v4();
        let bridge = self.retain();
        ASKED.with_borrow_mut(|asked| asked.insert(id, Asked { bridge, reply }));
        let page = host.clone();
        host.spawn(async move {
            let answer = page.answer(&request).await;
            DispatchQueue::main().exec_async(move || {
                let Some(asked) = ASKED.with_borrow_mut(|asked| asked.remove(&id)) else {
                    return;
                };
                match answer {
                    Ok(value) => {
                        let value = NSString::from_str(&value);
                        let value = Retained::as_ptr(&value).cast_mut().cast::<AnyObject>();
                        asked.reply.call((value, std::ptr::null_mut()));
                    }
                    Err(problem) => {
                        let error = NSString::from_str(&problem);
                        let error = Retained::as_ptr(&error).cast_mut();
                        asked.reply.call((std::ptr::null_mut(), error));
                    }
                }
            });
        });
    }

    /// Whether the page still waits for an answer of the app.
    fn waits(&self) -> bool {
        ASKED.with_borrow(|asked| asked.values().any(|one| std::ptr::eq(&*one.bridge, self)))
    }

    /// Answers with the page's own text, or reads a file or what the page keeps away from the main
    /// thread.
    fn serve(&self, task: &Task) {
        let ivars = self.ivars();
        ivars.open.borrow_mut().insert(key(task));
        // SAFETY: WebKit lends this live task to its main-thread start callback.
        let Some(url) = unsafe { task.request() }.URL() else {
            return self.fail(task);
        };
        let (host, path) = Self::parts(&url);
        let document = ivars.documents.borrow().get(&host).map(|doc| {
            let own = (doc.name == path).then(|| (doc.text.clone(), doc.kind));
            (own, doc.policy)
        });
        let policy = match document {
            Some((Some((text, kind)), policy)) => {
                // A frame starts over.
                if ivars.host.is_none() {
                    ivars.asked_for.borrow_mut().remove(&host);
                }
                self.answer(task, &url, Some((&text, kind)), policy);
                return;
            }
            Some((None, policy)) => policy,
            None => {
                self.answer(task, &url, None, POLICY);
                return;
            }
        };
        let files = ivars.files.borrow().clone();
        let from = host;
        let host = ivars.host.clone().filter(|_| path == DATA);
        if host.is_none() {
            let mut asked_for = ivars.asked_for.borrow_mut();
            asked_for.entry(from).or_default().insert(path.clone());
        }
        let made = ivars.made.borrow().get(&path).cloned();
        if let Some(made) = made {
            let kind = "text/javascript; charset=utf-8";
            self.answer(task, &url, Some((&made, kind)), policy);
            return;
        }
        // Retain even a cancelled task until this read returns. Otherwise a new task could
        // reuse its address in open and receive the previous task's bytes.
        let pending = MainThreadBound::new((self.retain(), task.retain(), url), self.mtm());
        let worker = std::thread::Builder::new().spawn(move || {
            let (found, problem) = match host {
                Some(host) => {
                    let (data, problem) = host.data();
                    (Some((data.into_bytes(), "application/json")), problem)
                }
                None => (files.read(&path), None),
            };
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
                let (bridge, task, url) = pending.into_inner(mtm);
                if let Some(problem) = problem {
                    (bridge.ivars().told)(PageEvent::Problem(problem));
                }
                let found = found.as_ref().map(|(b, k)| (b.as_slice(), *k));
                bridge.answer(&task, &url, found, policy);
            });
        });
        if worker.is_err() {
            self.fail(task);
        }
    }

    fn fail(&self, task: &Task) {
        if self.ivars().open.borrow_mut().remove(&key(task)) {
            // SAFETY: Removing a still-open task gives this main-thread callback its sole
            // completion. The error has no userInfo dictionary and lives through the call.
            unsafe {
                let error = NSError::errorWithDomain_code_userInfo(ns_string!("RushPage"), 1, None);
                task.didFailWithError(&error);
            }
        }
    }

    fn answer(&self, task: &Task, url: &NSURL, found: Option<(&[u8], &str)>, policy: &str) {
        let open = &self.ivars().open;
        let asked = key(task);
        if !open.borrow().contains(&asked) {
            return;
        }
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
                NSString::from_str(policy),
                NSString::from_str("no-store"),
            ],
        );
        let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
            NSHTTPURLResponse::alloc(),
            url,
            status,
            Some(ns_string!("HTTP/1.1")),
            Some(&headers),
        );
        let Some(response) = response else {
            return self.fail(task);
        };
        // SAFETY: The caller holds the task alive on the main thread. Deliver response,
        // copied bytes and completion in order, checking for a reentrant stop between calls.
        unsafe {
            task.didReceiveResponse(&response);
            if open.borrow().contains(&asked) {
                task.didReceiveData(&NSData::with_bytes(body));
            }
            if open.borrow_mut().remove(&asked) {
                task.didFinish();
            }
        }
    }
}

/// What the page's own text is served as.
fn kind(name: &str) -> &'static str {
    if name.to_ascii_lowercase().ends_with(".svg") {
        "image/svg+xml; charset=utf-8"
    } else {
        "text/html; charset=utf-8"
    }
}

fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    // SAFETY: The main-thread marker and a stable nonempty name select our isolated world.
    unsafe { WKContentWorld::worldWithName(ns_string!("rushdino"), mtm) }
}

fn page_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    // SAFETY: mtm proves main-thread access to WebKit's retained page-world singleton.
    unsafe { WKContentWorld::pageWorld(mtm) }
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
        // SAFETY: WebKit lends a nullable Objective-C result for this callback only.
        // Check its class and copy the string before handing it to Rust.
        let value = unsafe { value.as_ref() }
            .and_then(|value| value.downcast_ref::<NSString>())
            .map(|value| value.to_string());
        if let Some(then) = then.take() {
            then(value);
        }
    });
    // SAFETY: No arguments dictionary or frame is supplied. WebKit copies this block
    // with owned captures and invokes it on the main thread, as required by Cell.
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
    /// The host its own text is served at.
    place: String,
    attached: Cell<bool>,
    dark: Cell<Option<bool>>,
    quiet: Cell<bool>,
}

impl WebPage {
    /// An empty view for a page; [`WebPage::show`] gives it its text. `told` hears what the page
    /// says, on the main thread.
    pub fn new(
        source: PageSource,
        size: (f64, f64),
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let PageSource { files, name, host } = source;
        let document = Document {
            text: Rc::from([]),
            kind: kind(&name),
            name,
            policy: POLICY,
        };
        let own = host.is_some();
        let scripts = [AGENT.to_owned()];
        let page = Self::with(files, document, host, &scripts, size, rules, told, mtm);
        if own {
            let pages = page_world(mtm);
            page.add(PAGE, &pages, true, mtm);
            page.add(ACTS, &world(mtm), true, mtm);
            // SAFETY: This fresh controller has no "rush" handler in the page world.
            // It retains our main-thread bridge implementing the reply protocol.
            unsafe {
                page.controller()
                    .addScriptMessageHandlerWithReply_contentWorld_name(
                        ProtocolObject::from_ref(&*page.bridge),
                        &pages,
                        ns_string!("rush"),
                    );
            }
        }
        page
    }

    fn controller(&self) -> Retained<WKUserContentController> {
        // SAFETY: The main-thread view owns its configuration and returns a retained controller.
        unsafe { self.view.configuration().userContentController() }
    }

    /// Runs `script` in `world` before anything of the page, each time it loads.
    fn add(&self, script: &str, world: &WKContentWorld, only_main: bool, mtm: MainThreadMarker) {
        // SAFETY: Initialize a fresh script on the main thread with a valid injection time.
        // The script copies its source and the controller retains the initialized script.
        unsafe {
            self.controller().addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(script),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    only_main,
                    world,
                ),
            );
        }
    }

    /// A canvas board, which runs the frames [`WebPage::serve`] gives it. `files` are those they
    /// may load.
    pub fn board(
        files: PageFiles,
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let document = Document {
            name: String::new(),
            text: BOARD_PAGE.as_bytes().into(),
            kind: "text/html; charset=utf-8",
            policy: BOARD_POLICY,
        };
        let secret = uuid::Uuid::new_v4().to_string();
        let scripts = [
            AGENT.to_owned(),
            BOARD.replace("%KEY%", &secret),
            FRAME.replace("%KEY%", &secret),
        ];
        let size = (960., 640.);
        let board = Self::with(files, document, None, &scripts, size, rules, told, mtm);
        board.load();
        board
    }

    /// The page macOS made of an Office file (`models/media/office.rs`), with what mends it.
    /// [`WebPage::show_made`] gives it its text.
    pub fn office(
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let name = crate::models::media::office::PAGE;
        let document = Document {
            name: name.to_owned(),
            text: Rc::from([]),
            kind: kind(name),
            policy: OFFICE_POLICY,
        };
        let files = PageFiles::new(std::path::PathBuf::new(), "");
        let scripts = [AGENT.to_owned(), OFFICE.to_owned()];
        let size = (960., 640.);
        Self::with(files, document, None, &scripts, size, rules, told, mtm)
    }

    #[allow(clippy::too_many_arguments)]
    fn with(
        files: PageFiles,
        document: Document,
        host: Option<PageHost>,
        scripts: &[String],
        (width, height): (f64, f64),
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let place = uuid::Uuid::new_v4().to_string();
        let bridge = RushPageBridge::alloc(mtm).set_ivars(Ivars {
            files: RefCell::new(files),
            host,
            asked_for: RefCell::default(),
            made: RefCell::default(),
            address: format!("{SCHEME}://{place}/{}", encoded(&document.name)),
            documents: RefCell::new(HashMap::from([(place.clone(), document)])),
            scrolled: Cell::new((0., 0.)),
            problems: RefCell::default(),
            open: RefCell::default(),
            told: Box::new(told),
        });
        // SAFETY: All ivars are set. NSObject's init consumes the fresh allocation and
        // returns the initialized bridge at +1 for Retained.
        let bridge: Retained<RushPageBridge> = unsafe { msg_send![super(bridge), init] };
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(width, height));
        // Never give a page a file or server address, the user's profile or a native channel.
        // SAFETY: On the main thread, register the custom scheme and handler name once
        // on a fresh configuration. The view copies it at init. WebPage keeps the bridge
        // implementing all three protocols alive for the weak navigation delegate.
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
        let page = Self {
            view,
            bridge,
            place,
            attached: Cell::new(false),
            dark: Cell::new(None),
            quiet: Cell::new(false),
        };
        for script in scripts {
            page.add(script, &world(mtm), false, mtm);
        }
        page
    }

    /// Puts a frame of a board, or a picture for it, at a host of its own.
    pub fn serve(&self, host: &str, name: &str, content: &[u8]) {
        let ivars = self.bridge.ivars();
        ivars.problems.borrow_mut().remove(host);
        ivars.documents.borrow_mut().insert(
            host.to_owned(),
            Document {
                name: name.to_owned(),
                text: content.into(),
                // A drawing is served inside a page.
                kind: if name.to_ascii_lowercase().ends_with(".png") {
                    "image/png"
                } else {
                    "text/html; charset=utf-8"
                },
                policy: POLICY,
            },
        );
    }

    /// Runs a script in the app's own world of the page.
    pub fn run(&self, script: &str) {
        if let Some(mtm) = MainThreadMarker::new() {
            call(&self.view, script, mtm, |_| ());
        }
    }

    /// Tells `page.js` something, as an event of the document.
    fn tell(&self, kind: &str, detail: &str) {
        let [kind, detail] = [kind, detail].map(|text| serde_json::json!(text));
        self.run(&format!(
            "document.dispatchEvent(new CustomEvent({kind}, {{ detail: {detail} }}))"
        ));
    }

    /// Someone else changed what the page keeps.
    pub fn data_changed(&self, changes: &str) {
        self.tell("rush-data", changes);
    }

    /// Loads the page again when it asked for `file`, which has changed.
    pub fn file_changed(&self, file: &str) {
        if self.asked_for(&self.place, file) {
            self.tell("rush-again", "");
        }
    }

    /// Whether what runs at `host` asked for `file` since it started.
    pub fn asked_for(&self, host: &str, file: &str) -> bool {
        let asked_for = self.bridge.ivars().asked_for.borrow();
        asked_for
            .get(host)
            .is_some_and(|files| files.contains(file))
    }

    /// The files the page asked for since it started, by their path in My Space.
    pub fn files(&self) -> Vec<String> {
        let asked_for = self.bridge.ivars().asked_for.borrow();
        let files = asked_for.get(&self.place).into_iter().flatten();
        files.cloned().collect()
    }

    /// Gives the frames of a board a script at `path` other than the one of the Space, or that
    /// one again.
    pub fn serve_file(&self, path: &str, script: Option<&[u8]>) {
        let mut made = self.bridge.ivars().made.borrow_mut();
        match script {
            Some(script) => made.insert(path.to_owned(), script.into()),
            None => made.remove(path),
        };
    }

    fn load(&self) {
        let address = NSString::from_str(&self.bridge.ivars().address);
        if let Some(url) = NSURL::URLWithString(&address) {
            // SAFETY: The live main-thread view has a handler for this parsed rushpage URL.
            unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        }
    }

    /// Runs `text` as the page, where the user had scrolled to if it was already running.
    pub fn show(&self, text: &str) {
        let ivars = self.bridge.ivars();
        if let Some(host) = &ivars.host {
            host.runs(text);
        }
        if let Some(document) = ivars.documents.borrow_mut().get_mut(&self.place) {
            document.text = text.as_bytes().into();
        }
        ivars.problems.borrow_mut().clear();
        self.load();
    }

    /// Shows `text` with the files in `folder`: where the user had scrolled to, or at its top
    /// when it is `another` page than the one before.
    pub fn show_made(&self, folder: &std::path::Path, text: &str, another: bool) {
        let ivars = self.bridge.ivars();
        *ivars.files.borrow_mut() = PageFiles::new(folder.to_owned(), "");
        if another {
            ivars.scrolled.set((0., 0.));
        }
        self.show(text);
    }

    /// What `prefers-color-scheme` says to the page.
    pub fn set_dark(&self, dark: bool) {
        if self.dark.replace(Some(dark)) == Some(dark) {
            return;
        }
        self.view.setAppearance(appearance(dark).as_deref());
    }

    /// Stops what the page plays while nobody sees it, or lets it go on.
    pub fn quiet(&self, quiet: bool) {
        if self.quiet.replace(quiet) != quiet {
            // SAFETY: The flag pairs suspension with resumption on this main-thread view.
            // WebKit accepts a nil completion handler.
            unsafe {
                self.view
                    .setAllMediaPlaybackSuspended_completionHandler(quiet, None)
            };
        }
    }

    /// The view as an element of `window`, which the page then stays in.
    pub fn attach(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<NativeView> {
        anyhow::ensure!(!self.attached.replace(true), "Page is already attached");
        // SAFETY: This private WKWebView is a retained NSView. Only this method attaches
        // it, once even on reentry. GPUI retains it and controls its frame and hierarchy.
        let view = unsafe { NativeView::new(NonNull::from(&*self.view).cast(), window, cx) };
        if view.is_err() {
            self.attached.set(false);
        }
        view
    }

    /// The view's area as a PNG.
    fn snapshot(
        &self,
        at: LookAt,
        mtm: MainThreadMarker,
        then: impl FnOnce(Result<Vec<u8>, String>) + 'static,
    ) {
        if !at.exact {
            return snapshot(&self.view, at.across(), mtm, then);
        }
        // WebKit counts in points, which a sharper screen has more pixels for.
        let view = self.view.clone();
        call(
            &self.view,
            "return String(devicePixelRatio)",
            mtm,
            move |sharp| {
                let sharp = sharp.and_then(|sharp| sharp.parse().ok()).unwrap_or(1.0);
                snapshot(&view, at.across() / sharp, mtm, then);
            },
        );
    }
}

fn snapshot(
    view: &WKWebView,
    width: f64,
    mtm: MainThreadMarker,
    then: impl FnOnce(Result<Vec<u8>, String>) + 'static,
) {
    // SAFETY: mtm permits constructing the configuration. The setter copies the NSNumber
    // before the temporary is dropped.
    let config = unsafe {
        let config = WKSnapshotConfiguration::new(mtm);
        config.setSnapshotWidth(Some(&NSNumber::new_f64(width)));
        config
    };
    let then = Cell::new(Some(then));
    let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        // SAFETY: WebKit lends both nullable objects during this callback. Only owned
        // PNG bytes or an error string leave it.
        let (image, error) = unsafe { (image.as_ref(), error.as_ref()) };
        let result = match image {
            Some(image) => imp::png(image),
            None => Err(undrawn(error)),
        };
        if let Some(then) = then.take() {
            then(result);
        }
    });
    // SAFETY: The main-thread view receives a live configuration and copies the block
    // with its owned completion for later invocation on the main thread.
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&config), &done) };
}

impl WebPage {
    /// All of the page as it is now on one page of a PDF.
    pub fn sheet(
        &self,
        mtm: MainThreadMarker,
        then: impl FnOnce(Result<Vec<u8>, String>) + 'static,
    ) {
        self.print(None, mtm, then);
    }

    /// `part` of the page, or all of it, as a page of a PDF, with its text as text.
    fn print(
        &self,
        part: Option<NSRect>,
        mtm: MainThreadMarker,
        then: impl FnOnce(Result<Vec<u8>, String>) + 'static,
    ) {
        let then = Cell::new(Some(then));
        let done = RcBlock::new(move |pdf: *mut NSData, error: *mut NSError| {
            // SAFETY: WebKit lends nullable NSData and NSError pointers for the callback
            // duration. Copy the bytes or description before returning.
            let (pdf, error) = unsafe { (pdf.as_ref(), error.as_ref()) };
            let result = match pdf {
                Some(pdf) => Ok(pdf.to_vec()),
                None => Err(undrawn(error)),
            };
            if let Some(then) = then.take() {
                then(result);
            }
        });
        // SAFETY: Create a fresh main-thread configuration and pass the sheet rect by value.
        let config = part.map(|part| unsafe {
            let config = WKPDFConfiguration::new(mtm);
            config.setRect(part);
            config
        });
        // SAFETY: WebKit accepts nil for the whole view and copies the completion block.
        // Its owned captures are accessed only on WebKit's main-thread callback.
        unsafe {
            self.view
                .createPDFWithConfiguration_completionHandler(config.as_deref(), &done)
        };
    }
}

/// Why WebKit drew nothing.
fn undrawn(error: Option<&NSError>) -> String {
    error.map_or_else(
        || "The page could not be drawn".to_owned(),
        |e| e.localizedDescription().to_string(),
    )
}

/// Binds PDFs of a page each into one.
pub(super) fn bind(pages: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    bind_with(pages, |_| ())
}

/// The same, where `each` may change a page before.
fn bind_with(pages: &[Vec<u8>], each: impl Fn(&PDFPage)) -> Result<Vec<u8>, String> {
    // SAFETY: PDFDocument's default initializer returns an owned empty document,
    // accessed exclusively on this thread.
    let bound = unsafe { PDFDocument::new() };
    for page in pages {
        let page = NSData::with_bytes(page);
        // SAFETY: The fresh allocation is initialized once from NSData's own byte copy.
        // Invalid PDF data can return nil.
        let source = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &page) }
            .ok_or("A page of the PDF could not be read")?;
        let page = take_first_page(&source).ok_or("A page of the PDF could not be read")?;
        each(&page);
        // SAFETY: The page is detached from its source. Appending at the current count
        // is in bounds and no other code can mutate this local document.
        unsafe { bound.insertPage_atIndex(&page, bound.pageCount()) };
    }
    // SAFETY: All insertions are complete. Copy the retained data before releasing the document.
    unsafe { bound.dataRepresentation() }
        .map(|pdf| pdf.to_vec())
        .ok_or_else(|| "The PDF could not be written".to_owned())
}

fn take_first_page(source: &PDFDocument) -> Option<Retained<PDFPage>> {
    // SAFETY: PDFKit raises an exception for an out-of-range index. The source stays
    // on this thread. The retained page outlives removal from its single owning
    // document, so we can transfer it without redrawing its text and annotations.
    unsafe {
        if source.pageCount() == 0 {
            return None;
        }
        let page = source.pageAtIndex(0)?;
        source.removePageAtIndex(0);
        Some(page)
    }
}

/// Puts the text of a sheet of paper within its margins.
fn on_paper(page: &PDFPage) {
    // SAFETY: bind_with owns this live page and MediaBox is a valid PDF display box.
    let NSRect { origin, size } = unsafe { page.boundsForBox(PDFDisplayBox::MediaBox) };
    let sheet = NSRect::new(
        NSPoint::new(origin.x - MARGIN, origin.y + size.height + MARGIN - PAPER.1),
        NSSize::new(PAPER.0, PAPER.1),
    );
    for kind in [PDFDisplayBox::MediaBox, PDFDisplayBox::CropBox] {
        // SAFETY: Both boxes are writable. Set the positive A4 bounds on the private
        // page before inserting it into the destination.
        unsafe { page.setBounds_forBox(sheet, kind) };
    }
}

impl Drop for WebPage {
    fn drop(&mut self) {
        // SAFETY: The main-thread page still retains the view and bridge. Clear the weak
        // delegate before stopping the load and unregistering the controller's handlers.
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.stopLoading();
            let controller = self.controller();
            controller.removeAllScriptMessageHandlers();
            controller.removeAllUserScripts();
        }
        self.bridge.ivars().open.borrow_mut().clear();
        close(self.view.clone());
    }
}

thread_local! {
    /// Views of closed pages that have not answered yet.
    static CLOSING: RefCell<HashMap<uuid::Uuid, Retained<WKWebView>>> = RefCell::default();
}

/// Lets go of a page's view. A page one of whose scripts never ends does not hear that it was
/// closed, and would keep a processor busy for as long as the app runs, so its process is ended.
fn close(view: Retained<WKWebView>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // While the app quits, a page kept until now goes with the process, and there is nobody left
    // to remember it.
    if CLOSING.try_with(|_| ()).is_err() {
        return;
    }
    let id = uuid::Uuid::new_v4();
    let take = move || CLOSING.with_borrow_mut(|closing| closing.remove(&id));
    call(&view, "return ''", mtm, move |_| {
        // Once WebKit's callback has returned.
        DispatchQueue::main().exec_async(move || drop(take()));
    });
    CLOSING.with_borrow_mut(|closing| closing.insert(id, view));
    let late = move || {
        let Some(view) = take() else { return };
        // WebKit has no public way to end a page's process.
        let selector = sel!(_killWebContentProcessAndResetState);
        if view.respondsToSelector(selector) && view.class().verify_sel::<(), ()>(selector).is_ok()
        {
            // SAFETY: The retained view is on the main queue. Verify the private method's
            // no-argument, void ABI at runtime since WebKit can change it between releases.
            let _: () = unsafe { msg_send![&view, _killWebContentProcessAndResetState] };
        }
    };
    let limit = DispatchTime::try_from(CLOSING_LIMIT).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(limit, late);
}

/// A page out of sight, kept until its picture is taken.
struct Looking {
    page: WebPage,
    at: LookAt,
    started: Instant,
    problems: Rc<RefCell<Vec<String>>>,
    reply: oneshot::Sender<Result<Seen, String>>,
}

thread_local! {
    static LOOKS: RefCell<HashMap<uuid::Uuid, Looking>> = RefCell::new(HashMap::new());
}

pub(super) async fn look(source: PageSource, text: String, at: LookAt) -> Result<Seen, String> {
    let (reply, seen) = oneshot::channel();
    let id = uuid::Uuid::new_v4();
    DispatchQueue::main().exec_async(move || {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        with_rules(mtm, move |rules| match rules {
            Ok(rules) => begin_look(id, source, &text, at, &rules, reply, mtm),
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        });
    });
    let limit = match at.take {
        Take::Paper => PAPER_LIMIT,
        _ => LOOK_LIMIT,
    };
    match tokio::time::timeout(limit, seen).await {
        Ok(seen) => seen.map_err(|_| "The page stopped before it was drawn".to_owned())?,
        Err(_) => {
            DispatchQueue::main().exec_async(move || {
                LOOKS.with(|looks| looks.borrow_mut().remove(&id));
            });
            Err(format!(
                "The page did not finish loading in {} seconds; one of its scripts may never end",
                limit.as_secs()
            ))
        }
    }
}

fn begin_look(
    id: uuid::Uuid,
    source: PageSource,
    text: &str,
    at: LookAt,
    rules: &WKContentRuleList,
    reply: oneshot::Sender<Result<Seen, String>>,
    mtm: MainThreadMarker,
) {
    let problems = Rc::new(RefCell::new(Vec::new()));
    let heard = problems.clone();
    let page = WebPage::new(
        source,
        (f64::from(at.width), f64::from(at.height)),
        rules,
        move |event| match event {
            PageEvent::Loaded => settle(id),
            PageEvent::Problem(problem) => heard.borrow_mut().push(problem),
            PageEvent::Stopped => finish(id, Err("The page's process stopped".to_owned())),
            PageEvent::Started | PageEvent::Link(_) | PageEvent::File(_) | PageEvent::Board(_) => {}
        },
        mtm,
    );
    // A page out of sight is never told to draw a frame, so its animations would not start.
    page.add(
        "window.requestAnimationFrame = (draw) => setTimeout(() => draw(performance.now()), 16);\
         window.cancelAnimationFrame = clearTimeout;",
        &page_world(mtm),
        false,
        mtm,
    );
    page.set_dark(false);
    page.show(text);
    LOOKS.with(|looks| {
        looks.borrow_mut().insert(
            id,
            Looking {
                page,
                at,
                started: Instant::now(),
                problems,
                reply,
            },
        )
    });
}

/// Lets the page's fonts and first scripts finish, then takes its picture. Time stands still for
/// the animations of a page out of sight, so it is drawn as they leave it.
fn settle(id: uuid::Uuid) {
    LOOKS.with(|looks| {
        let looks = looks.borrow();
        let (Some(looking), Some(mtm)) = (looks.get(&id), MainThreadMarker::new()) else {
            return;
        };
        let body = format!(
            "const pause = (ms) => new Promise((done) => setTimeout(done, ms));\
             const still = () => {{\
               for (const one of document.getAnimations()) {{\
                 if (one.playState !== 'running' || one.timeline !== document.timeline) continue;\
                 try {{ one.finish() }} catch {{ /* It never ends. */ }}\
               }}\
             }};\
             if (document.fonts) await Promise.race([document.fonts.ready, pause(1500)]);\
             await pause({});\
             still();\
             scrollTo(0, {});\
             await pause(200);\
             still();\
             const root = document.scrollingElement || document.documentElement;\
             return String(root.scrollHeight);",
            looking.at.settle.as_millis(),
            looking.at.top
        );
        // A page that loads itself again stops the script; the next load settles anew.
        call(&looking.page.view, &body, mtm, move |height| {
            let Some(height) = height.and_then(|h| h.parse::<f64>().ok()) else {
                return;
            };
            // What it waits for may change all of it.
            let waits = LOOKS.with_borrow(|looks| {
                looks.get(&id).is_some_and(|looking| {
                    looking.page.bridge.waits() && looking.started.elapsed() < LOOK_ANSWERS
                })
            });
            if waits {
                settle(id);
            } else {
                picture(id, height as u32);
            }
        });
    });
}

fn picture(id: uuid::Uuid, page_height: u32) {
    LOOKS.with(|looks| {
        let looks = looks.borrow();
        let (Some(Looking { page, at, .. }), Some(mtm)) = (looks.get(&id), MainThreadMarker::new())
        else {
            return;
        };
        let at = *at;
        match at.take {
            Take::Picture => page.snapshot(at, mtm, move |picture| {
                drawn(id, page_height, picture, None);
            }),
            Take::Sheet => {
                page.sheet(mtm, move |pdf| drawn(id, page_height, pdf, None));
            }
            Take::Words => call(&page.view, WORDS, mtm, move |words| {
                with_page(id, |page, mtm| {
                    page.snapshot(at, mtm, move |picture| {
                        drawn(id, page_height, picture, words);
                    });
                });
            }),
            Take::Paper => {
                let paper = format!("[{}, {}, {MARGIN}]", PAPER.0, PAPER.1);
                let script = SHEETS.replace("\"%PAPER%\"", &paper);
                call(&page.view, &script, mtm, move |told| {
                    let laid: Option<Laid> = told.and_then(|told| serde_json::from_str(&told).ok());
                    let Some(Laid { sheets, missing }) = laid else {
                        let error = "The document could not be cut into pages".to_owned();
                        return drawn(id, page_height, Err(error), None);
                    };
                    print_sheets(id, page_height, sheets, missing.to_string(), Vec::new());
                });
            }
        }
    });
}

/// What `paper.js` answers.
#[derive(serde::Deserialize)]
struct Laid {
    /// How high the text of each sheet is.
    sheets: Vec<f64>,
    missing: serde_json::Value,
}

/// Draws the sheets of a document one after the other.
fn print_sheets(
    id: uuid::Uuid,
    height: u32,
    sheets: Vec<f64>,
    missing: String,
    mut pages: Vec<Vec<u8>>,
) {
    let Some(high) = sheets.get(pages.len()).copied() else {
        return drawn(id, height, bind_with(&pages, on_paper), Some(missing));
    };
    let turn = format!("turnTo({}); return ''", pages.len());
    with_page(id, |page, mtm| {
        call(&page.view, &turn, mtm, move |_| {
            with_page(id, |page, mtm| {
                // Only the text: WebKit writes down whatever else is in the part, hidden or not.
                let text = NSRect::new(
                    NSPoint::new(MARGIN, MARGIN),
                    NSSize::new(PAPER.0 - 2.0 * MARGIN, high),
                );
                page.print(Some(text), mtm, move |pdf| match pdf {
                    Ok(pdf) => {
                        pages.push(pdf);
                        print_sheets(id, height, sheets, missing, pages);
                    }
                    Err(error) => drawn(id, height, Err(error), None),
                });
            });
        });
    });
}

fn with_page(id: uuid::Uuid, then: impl FnOnce(&WebPage, MainThreadMarker)) {
    LOOKS.with_borrow(|looks| {
        if let (Some(looking), Some(mtm)) = (looks.get(&id), MainThreadMarker::new()) {
            then(&looking.page, mtm);
        }
    });
}

fn drawn(id: uuid::Uuid, page_height: u32, picture: Result<Vec<u8>, String>, told: Option<String>) {
    let problems = LOOKS.with_borrow(|looks| {
        let looking = looks.get(&id);
        looking.map(|looking| looking.problems.borrow().clone())
    });
    let seen = picture.map(|picture| Seen {
        picture,
        told,
        page_height,
        problems: problems.unwrap_or_default(),
    });
    finish(id, seen);
}

/// Replies once and ends the page, after WebKit's callback has returned.
fn finish(id: uuid::Uuid, seen: Result<Seen, String>) {
    DispatchQueue::main().exec_async(move || {
        if let Some(looking) = LOOKS.with(|looks| looks.borrow_mut().remove(&id)) {
            let _ = looking.reply.send(seen);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_requires_a_page_and_detaches_it_before_transfer() {
        // SAFETY: Fresh PDFKit objects stay on the test thread. Index zero is the
        // insertion point for a new document and valid for lookup after insertion.
        let source = unsafe { PDFDocument::new() };
        assert!(take_first_page(&source).is_none());
        // SAFETY: The empty source can take ownership of this new page at index zero.
        let original = unsafe {
            let page = PDFPage::new();
            source.insertPage_atIndex(&page, 0);
            page
        };
        let page = take_first_page(&source).expect("the source contains the inserted page");
        assert!(std::ptr::eq(&*original, &*page));
        assert!(take_first_page(&source).is_none());
    }
}
