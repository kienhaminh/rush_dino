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
    WKContentRuleList, WKContentWorld, WKFrameInfo, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler,
    WKSnapshotConfiguration, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{LookAt, MAX_PROBLEMS, PageEvent, Seen, encoded};
use crate::client::PageFiles;
use crate::frame_render::imp::{self, RuleList};

/// The app's own scheme. Each page has its own host, so each is its own origin.
const SCHEME: &str = "rushpage";
const AGENT: &str = include_str!("agent.js");
/// The canvas board's page, its script, and what works for it inside each frame. None of the
/// frames can see `%KEY%`, which tells the board's own messages from theirs.
const BOARD_PAGE: &str = include_str!("board.html");
const BOARD: &str = include_str!("board.js");
const FRAME: &str = include_str!("frame.js");

/// What lays out and mends the page of an Office file.
const OFFICE: &str = include_str!("office.js");
/// A bot's look waits this long for the page to load, settle and be drawn.
const LOOK_LIMIT: Duration = Duration::from_secs(9);

/// What a page may do, said to the page itself: its own scripts and what is beside it, no more.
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
    documents: RefCell<HashMap<String, Document>>,
    /// The address the page is at.
    address: String,
    /// Where the user has scrolled to, for the next load to go back to.
    scrolled: Cell<(f64, f64)>,
    /// How many problems each frame has told of since it got its text.
    problems: RefCell<HashMap<String, usize>>,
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
                    if unsafe { message.frameInfo().isMainFrame() } {
                        (ivars.told)(PageEvent::Board(said.to_owned()));
                    }
                }
                "scroll" => {
                    let mut at = said.split(' ').filter_map(|n| n.parse().ok());
                    if let (Some(x), Some(y)) = (at.next(), at.next()) {
                        ivars.scrolled.set((x, y));
                    }
                }
                "link" => (ivars.told)(PageEvent::Link(said.to_owned())),
                "file" => (ivars.told)(PageEvent::File(said.to_owned())),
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
            // The page stays where it is: it may load again, jump within itself, and hold frames it
            // wrote. A board's frames stay at the documents they were given.
            let allowed = if main {
                url.strip_prefix(&ivars.address)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['#', '?']))
            } else {
                url.starts_with("about:")
                    || unsafe { action.request() }
                        .URL()
                        .is_some_and(|url| self.document_at(&url))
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
        if unsafe { frame.isMainFrame() } {
            return None;
        }
        let (host, _) = Self::parts(&*unsafe { frame.request() }.URL()?);
        let documents = self.ivars().documents.borrow();
        let name = documents.get(&host)?.name.clone();
        Some((host, name))
    }

    /// Answers with the page's own text, or reads a file beside it away from the main thread.
    fn serve(&self, task: &Task) {
        let ivars = self.ivars();
        let Some(url) = unsafe { task.request() }.URL() else {
            return;
        };
        let (host, path) = Self::parts(&url);
        ivars.open.borrow_mut().insert(key(task), task.retain());
        let document = ivars.documents.borrow().get(&host).map(|doc| {
            let own = (doc.name == path).then(|| (doc.text.clone(), doc.kind));
            (own, doc.policy)
        });
        let policy = match document {
            Some((Some((text, kind)), policy)) => {
                self.answer(key(task), Some((&text, kind)), policy);
                return;
            }
            Some((None, policy)) => policy,
            None => {
                self.answer(key(task), None, POLICY);
                return;
            }
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (files, asked) = (ivars.files.borrow().clone(), key(task));
        let bridge = MainThreadBound::new(self.retain(), mtm);
        std::thread::spawn(move || {
            let found = files.read(&path);
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
                bridge.into_inner(mtm).answer(
                    asked,
                    found.as_ref().map(|(b, k)| (b.as_slice(), *k)),
                    policy,
                );
            });
        });
    }

    fn answer(&self, asked: usize, found: Option<(&[u8], &str)>, policy: &str) {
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
                NSString::from_str(policy),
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

/// What the page's own text is served as.
fn kind(name: &str) -> &'static str {
    if name.to_ascii_lowercase().ends_with(".svg") {
        "image/svg+xml; charset=utf-8"
    } else {
        "text/html; charset=utf-8"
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
    /// Where its own text is served.
    host: String,
    dark: Cell<Option<bool>>,
    quiet: Cell<bool>,
}

impl WebPage {
    /// An empty view for the page called `name`; [`WebPage::show`] gives it its text. `told`
    /// hears what the page says, on the main thread.
    pub fn new(
        files: PageFiles,
        name: &str,
        size: (f64, f64),
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let document = Document {
            name: name.to_owned(),
            text: Rc::from([]),
            kind: kind(name),
            policy: POLICY,
        };
        Self::with(files, document, &[AGENT.to_owned()], size, rules, told, mtm)
    }

    /// A canvas board, which runs the frames [`WebPage::serve`] gives it. `files` are those
    /// beside the frames.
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
        let board = Self::with(files, document, &scripts, size, rules, told, mtm);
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
        let files = PageFiles::new(std::path::PathBuf::new(), name);
        let scripts = [AGENT.to_owned(), OFFICE.to_owned()];
        Self::with(files, document, &scripts, (960., 640.), rules, told, mtm)
    }

    fn with(
        files: PageFiles,
        document: Document,
        scripts: &[String],
        (width, height): (f64, f64),
        rules: &WKContentRuleList,
        told: impl Fn(PageEvent) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let host = uuid::Uuid::new_v4().to_string();
        let bridge = RushPageBridge::alloc(mtm).set_ivars(Ivars {
            files: RefCell::new(files),
            address: format!("{SCHEME}://{host}/{}", encoded(&document.name)),
            documents: RefCell::new(HashMap::from([(host.clone(), document)])),
            scrolled: Cell::new((0., 0.)),
            problems: RefCell::default(),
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
            for script in scripts {
                controller.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(script),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        false,
                        &world(mtm),
                    ),
                );
            }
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
            host,
            dark: Cell::new(None),
            quiet: Cell::new(false),
        }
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

    fn load(&self) {
        let address = NSString::from_str(&self.bridge.ivars().address);
        if let Some(url) = NSURL::URLWithString(&address) {
            unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        }
    }

    /// Runs `text` as the page, where the user had scrolled to if it was already running.
    pub fn show(&self, text: &str) {
        let ivars = self.bridge.ivars();
        if let Some(document) = ivars.documents.borrow_mut().get_mut(&self.host) {
            document.text = text.as_bytes().into();
        }
        ivars.problems.borrow_mut().clear();
        self.load();
    }

    /// Shows `text` with the files in `folder`: where the user had scrolled to, or at its top
    /// when it is `another` page than the one before.
    pub fn show_made(&self, folder: &std::path::Path, text: &str, another: bool) {
        let ivars = self.bridge.ivars();
        *ivars.files.borrow_mut() =
            PageFiles::new(folder.to_owned(), crate::models::media::office::PAGE);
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
            PageEvent::Link(_) | PageEvent::File(_) | PageEvent::Board(_) => {}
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
             await pause({});\
             scrollTo(0, {});\
             await pause(200);\
             const root = document.scrollingElement || document.documentElement;\
             return String(root.scrollHeight);",
            looking.at.settle.as_millis(),
            looking.at.top
        );
        // A page that loads itself again stops the script; the next load settles anew.
        call(&looking.page.view, &body, mtm, move |height| {
            if let Some(height) = height.and_then(|h| h.parse::<f64>().ok()) {
                picture(id, height as u32);
            }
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
            .snapshot(looking.at.across(), mtm, move |picture| {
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
