//! The AppKit and WebKit half: the web view, its bridge, made-up input and window pictures.
use std::cell::{Cell, RefCell};

use block2::RcBlock;
use futures::channel::{mpsc, oneshot};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, Message as _,
    define_class, msg_send,
};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSColorSpace, NSEvent, NSEventModifierFlags,
    NSEventType, NSImage, NSScreen, NSWindow,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventType, CGScrollEventUnit, CGWindowImageOption, CGWindowListOption,
};
use objc2_foundation::{
    NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo, NSRect,
    NSSize, NSString, ns_string,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler,
    WKSnapshotConfiguration, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

/// The same rules RushDino uses for its frames today.
const CONTENT_RULES: &str = r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}}
]"#;

pub struct FromPage {
    /// `rush` (the hidden agent, any frame) or `board` (the board page's own code).
    pub handler: String,
    pub main_frame: bool,
    pub body: String,
    /// Milliseconds since 1970, to compare with the page's own clock.
    pub received: f64,
}

pub struct Ivars {
    sender: mpsc::UnboundedSender<FromPage>,
    /// The next main-frame navigation is the app's own load.
    expected: Cell<bool>,
    finished: RefCell<Option<oneshot::Sender<Result<(), String>>>>,
    refused: RefCell<Vec<String>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct SpikeBridge;

    unsafe impl NSObjectProtocol for SpikeBridge {}

    unsafe impl WKScriptMessageHandler for SpikeBridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let (name, body, main_frame) = unsafe {
                (
                    message.name(),
                    message.body(),
                    message.frameInfo().isMainFrame(),
                )
            };
            let _ = self.ivars().sender.unbounded_send(FromPage {
                handler: name.to_string(),
                main_frame,
                body: text(&body),
                received: std::time::UNIX_EPOCH
                    .elapsed()
                    .map_or(0., |t| t.as_secs_f64() * 1000.),
            });
        }
    }

    unsafe impl WKNavigationDelegate for SpikeBridge {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { action.request() }
                .URL()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string())
                .unwrap_or_default();
            let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
            // A frame may only hold the text the board gave it.
            let allowed = if main {
                self.ivars().expected.replace(false)
            } else {
                url == "about:srcdoc"
            };
            if !allowed {
                self.ivars().refused.borrow_mut().push(url);
            }
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.done(Ok(()));
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed(&self, _view: &WKWebView, _nav: Option<&WKNavigation>, error: &NSError) {
            self.done(Err(error.localizedDescription().to_string()));
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_early(&self, _view: &WKWebView, _nav: Option<&WKNavigation>, error: &NSError) {
            self.done(Err(error.localizedDescription().to_string()));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _view: &WKWebView) {
            println!("FAIL  the page's process stopped");
        }
    }
);

impl SpikeBridge {
    fn done(&self, result: Result<(), String>) {
        if let Some(finished) = self.ivars().finished.borrow_mut().take() {
            let _ = finished.send(result);
        }
    }
}

fn text(value: &AnyObject) -> String {
    match value.downcast_ref::<NSString>() {
        Some(text) => text.to_string(),
        None => {
            let description: Retained<NSString> = unsafe { msg_send![value, description] };
            description.to_string()
        }
    }
}

pub fn rules(mtm: MainThreadMarker) -> oneshot::Receiver<Option<Retained<WKContentRuleList>>> {
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |list: *mut WKContentRuleList, _: *mut NSError| {
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(unsafe { list.as_ref() }.map(|list| list.retain()));
        }
    });
    let store = unsafe { WKContentRuleListStore::defaultStore(mtm) }.expect("a rule store");
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(ns_string!("web-embed-spike")),
            Some(&NSString::from_str(CONTENT_RULES)),
            Some(&done),
        )
    };
    rx
}

#[derive(Clone)]
pub struct Web {
    pub view: Retained<WKWebView>,
    bridge: Retained<SpikeBridge>,
    agent_world: Retained<WKContentWorld>,
    mtm: MainThreadMarker,
}

impl Web {
    pub fn new(
        mtm: MainThreadMarker,
        rules: &WKContentRuleList,
        agent: &str,
        sender: mpsc::UnboundedSender<FromPage>,
    ) -> Self {
        let bridge = SpikeBridge::alloc(mtm).set_ivars(Ivars {
            sender,
            expected: Cell::new(false),
            finished: RefCell::new(None),
            refused: RefCell::new(Vec::new()),
        });
        let bridge: Retained<SpikeBridge> = unsafe { msg_send![super(bridge), init] };
        let agent_world = unsafe { WKContentWorld::worldWithName(ns_string!("rush-agent"), mtm) };
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
        let view = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            let controller = config.userContentController();
            controller.addContentRuleList(rules);
            controller.addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(agent),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                    &agent_world,
                ),
            );
            let handler = ProtocolObject::from_ref(&*bridge);
            controller.addScriptMessageHandler_contentWorld_name(
                handler,
                &agent_world,
                ns_string!("rush"),
            );
            controller.addScriptMessageHandler_contentWorld_name(
                handler,
                &WKContentWorld::pageWorld(mtm),
                ns_string!("board"),
            );
            let view =
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*bridge)));
            view
        };
        Self {
            view,
            bridge,
            agent_world,
            mtm,
        }
    }

    pub fn load(&self, html: &str) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.bridge.ivars().expected.set(true);
        *self.bridge.ivars().finished.borrow_mut() = Some(tx);
        unsafe {
            self.view
                .loadHTMLString_baseURL(&NSString::from_str(html), None)
        };
        rx
    }

    pub fn refused(&self) -> Vec<String> {
        self.bridge.ivars().refused.borrow().clone()
    }

    /// Runs an async function body in the page's own world (or the hidden one) for a string.
    pub fn call(&self, body: &str, hidden: bool) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let done = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let result = match unsafe { (value.as_ref(), error.as_ref()) } {
                (Some(value), _) => Ok(text(value)),
                (None, Some(error)) => Err(text(error)),
                (None, None) => Ok(String::new()),
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(result);
            }
        });
        let page = unsafe { WKContentWorld::pageWorld(self.mtm) };
        unsafe {
            self.view
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(body),
                    None,
                    None,
                    if hidden { &self.agent_world } else { &page },
                    Some(&done),
                )
        };
        rx
    }

    pub fn window(&self) -> Option<Retained<NSWindow>> {
        self.view.window()
    }

    /// A point in the page, as window coordinates.
    pub fn in_window(&self, x: f64, y: f64) -> NSPoint {
        let y = if self.view.isFlipped() {
            y
        } else {
            self.view.bounds().size.height - y
        };
        self.view.convertPoint_toView(NSPoint::new(x, y), None)
    }

    /// The page as a PNG, the way a bot would look at it.
    pub fn snapshot(&self, wide: f64) -> oneshot::Receiver<Option<Vec<u8>>> {
        snapshot_of(&self.view, wide, self.mtm)
    }

    /// The process that runs the page (private key, for measuring only).
    pub fn process(&self) -> Option<i32> {
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*self.view, valueForKey: ns_string!("_webProcessIdentifier")] };
        value?.downcast_ref::<NSNumber>().map(|n| n.intValue())
    }
}

fn png(rep: &NSBitmapImageRep) -> Option<Vec<u8>> {
    unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .map(|data| data.to_vec())
}

fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

pub fn mouse(window: &NSWindow, kind: NSEventType, at: NSPoint, clicks: isize) {
    let pressure = if kind == NSEventType::LeftMouseDown {
        1.
    } else {
        0.
    };
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind, at, NSEventModifierFlags::empty(), now(), window.windowNumber(), None, 0, clicks, pressure,
    );
    if let Some(event) = event {
        window.sendEvent(&event);
    }
}

pub fn click(window: &NSWindow, at: NSPoint) {
    mouse(window, NSEventType::MouseMoved, at, 0);
    mouse(window, NSEventType::LeftMouseDown, at, 1);
    mouse(window, NSEventType::LeftMouseUp, at, 1);
}

pub fn key(window: &NSWindow, chars: &str, code: u16, command: bool) {
    let flags = if command {
        NSEventModifierFlags::Command
    } else {
        NSEventModifierFlags::empty()
    };
    let chars = NSString::from_str(chars);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, NSPoint::new(0., 0.), flags, now(), window.windowNumber(), None, &chars, &chars, false, code,
        );
        if let Some(event) = event {
            window.sendEvent(&event);
        }
    }
}

/// Gives a made-up trackpad event a place in the window. An event built this way has no window,
/// so AppKit reads its place on screen as its place in the window.
fn place(event: &CGEvent, at: NSPoint, mtm: MainThreadMarker) {
    let screens = NSScreen::screens(mtm);
    let height = screens
        .firstObject()
        .map_or(0., |screen| screen.frame().size.height);
    CGEvent::set_location(Some(event), CGPoint::new(at.x, height - at.y));
}

pub fn wheel(window: &NSWindow, at: NSPoint, dx: i32, dy: i32, mtm: MainThreadMarker) -> bool {
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, dy, dx, 0)
    else {
        return false;
    };
    place(&event, at, mtm);
    let Some(event) = NSEvent::eventWithCGEvent(&event) else {
        return false;
    };
    window.sendEvent(&event);
    true
}

/// A pinch, built from the undocumented fields AppKit reads. `phase`: 1 begins, 2 moves, 4 ends.
pub fn pinch(window: &NSWindow, at: NSPoint, by: f64, phase: i64, mtm: MainThreadMarker) -> bool {
    let Some(event) = CGEvent::new(None) else {
        return false;
    };
    CGEvent::set_type(Some(&event), CGEventType(29));
    CGEvent::set_integer_value_field(Some(&event), CGEventField(110), 8);
    CGEvent::set_double_value_field(Some(&event), CGEventField(113), by);
    CGEvent::set_integer_value_field(Some(&event), CGEventField(132), phase);
    place(&event, at, mtm);
    let Some(event) = NSEvent::eventWithCGEvent(&event) else {
        return false;
    };
    if event.r#type() != NSEventType::Magnify {
        return false;
    }
    window.sendEvent(&event);
    true
}

/// What the window really shows, web views included.
pub struct Picture {
    rep: Retained<NSBitmapImageRep>,
    scale: f64,
}

impl Picture {
    #[allow(deprecated)]
    pub fn of(window: &NSWindow) -> Option<Self> {
        let nothing = CGRect::new(
            CGPoint::new(f64::INFINITY, f64::INFINITY),
            CGSize::new(0., 0.),
        );
        let image = objc2_core_graphics::CGWindowListCreateImage(
            nothing,
            CGWindowListOption::OptionIncludingWindow,
            window.windowNumber() as u32,
            CGWindowImageOption::BoundsIgnoreFraming,
        )?;
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
        // The picture carries the screen's own colours.
        let rep = rep
            .bitmapImageRepByConvertingToColorSpace_renderingIntent(
                &NSColorSpace::sRGBColorSpace(),
                objc2_app_kit::NSColorRenderingIntent::Default,
            )
            .unwrap_or(rep);
        let scale = rep.pixelsWide() as f64 / window.frame().size.width;
        Some(Self { rep, scale })
    }

    /// The colour at a point measured from the top left of the window's content.
    pub fn at(&self, window: &NSWindow, x: f64, y: f64) -> Option<[u8; 3]> {
        let content = window.contentView()?.frame().size.height;
        let title = window.frame().size.height - content;
        let color = self.rep.colorAtX_y(
            (x * self.scale) as isize,
            ((y + title) * self.scale) as isize,
        )?;
        Some(
            [
                color.redComponent(),
                color.greenComponent(),
                color.blueComponent(),
            ]
            .map(|c| (c * 255.) as u8),
        )
    }

    pub fn png(&self) -> Option<Vec<u8>> {
        png(&self.rep)
    }
}

/// Every screen's scale and rate, and the window moved to the sharpest one.
pub fn to_sharpest_screen(window: &NSWindow, mtm: MainThreadMarker) -> (Vec<String>, f64) {
    let screens = NSScreen::screens(mtm).to_vec();
    let list = screens
        .iter()
        .map(|s| {
            let size = s.frame().size;
            format!(
                "{}x{} at {}x, {} Hz",
                size.width,
                size.height,
                s.backingScaleFactor(),
                s.maximumFramesPerSecond()
            )
        })
        .collect();
    let best = screens
        .iter()
        .max_by(|a, b| a.backingScaleFactor().total_cmp(&b.backingScaleFactor()));
    if let Some(screen) = best {
        let area = screen.visibleFrame();
        window.setFrameTopLeftPoint(NSPoint::new(
            area.origin.x,
            area.origin.y + area.size.height,
        ));
    }
    (list, best.map_or(1., |s| s.backingScaleFactor()))
}

/// Draws a frame's HTML small in a view that belongs to no window.
pub async fn thumbnail(mtm: MainThreadMarker, html: &str, wide: f64) -> Option<Vec<u8>> {
    let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1440., 900.));
    let (tx, rx) = oneshot::channel();
    let (sender, _keep) = mpsc::unbounded();
    let bridge = SpikeBridge::alloc(mtm).set_ivars(Ivars {
        sender,
        expected: Cell::new(true),
        finished: RefCell::new(Some(tx)),
        refused: RefCell::new(Vec::new()),
    });
    let bridge: Retained<SpikeBridge> = unsafe { msg_send![super(bridge), init] };
    let view = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config
            .defaultWebpagePreferences()
            .setAllowsContentJavaScript(false);
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*bridge)));
        view.loadHTMLString_baseURL(&NSString::from_str(html), None);
        view
    };
    rx.await.ok()?.ok()?;
    snapshot_of(&view, wide, mtm).await.ok().flatten()
}

fn snapshot_of(
    view: &WKWebView,
    wide: f64,
    mtm: MainThreadMarker,
) -> oneshot::Receiver<Option<Vec<u8>>> {
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let config = unsafe { WKSnapshotConfiguration::new(mtm) };
    unsafe { config.setSnapshotWidth(Some(&NSNumber::new_f64(wide))) };
    let done = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
        let png = unsafe { image.as_ref() }
            .and_then(|image| image.TIFFRepresentation())
            .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
            .and_then(|rep| png(&rep));
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(png);
        }
    });
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&config), &done) };
    rx
}
