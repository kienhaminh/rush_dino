//! Draws an HTML canvas frame to a PNG without running its code (docs/features/desktop-app.md,
//! canvas frames).
//!
//! On macOS a hidden WebKit view loads the frame's text (already read and checked by the server's
//! frame route) with no base URL, JavaScript off, a throwaway data store, every load other than
//! `data:` and `about:` blocked by a content rule list, every navigation after the first one
//! cancelled, and no script message handlers; the page is then snapshotted and the view dropped.
//! The app shows the PNG, so nothing of the frame lives in the window. Elsewhere frames are not
//! drawn.

use futures::channel::oneshot;

/// Frames taller or wider than this many points are drawn cut to it, so a huge declared size
/// cannot ask for an unbounded bitmap.
pub const MAX_SNAPSHOT_SIDE: f64 = 6000.0;
/// Frames are drawn at twice their size so they stay sharp on Retina screens, up to this many
/// pixels wide.
pub const SNAPSHOT_SCALE: f64 = 2.0;
pub const MAX_SNAPSHOT_PIXELS_WIDE: f64 = 4096.0;
/// A drawing holds at most this many pixels (about 64 MB as RGBA); a larger frame is drawn at a
/// lower scale.
pub const MAX_SNAPSHOT_PIXELS: f64 = 16_000_000.0;

/// How many pixels wide a frame of `width` × `height` points is drawn: twice its width, less when
/// that would pass the width or pixel-count caps.
pub fn snapshot_width(width: f64, height: f64) -> f64 {
    snapshot_width_at_scale(width, height, SNAPSHOT_SCALE)
}

fn snapshot_width_at_scale(width: f64, height: f64, scale: f64) -> f64 {
    let by_area = (MAX_SNAPSHOT_PIXELS / (width * height).max(1.0)).sqrt();
    let by_width = MAX_SNAPSHOT_PIXELS_WIDE / width.max(1.0);
    (width * scale.clamp(0.01, SNAPSHOT_SCALE).min(by_area).min(by_width))
        .max(1.0)
        .floor()
}

/// The PNG of `html` drawn at `width` × `height` points. Call on the main thread.
pub fn render_html(
    html: &str,
    width: f64,
    height: f64,
) -> oneshot::Receiver<Result<Vec<u8>, String>> {
    render_html_at_scale(html, width, height, SNAPSHOT_SCALE)
}

/// Draw for the displayed pixel density, avoiding GPU minification without mipmaps.
pub fn render_html_at_scale(
    html: &str,
    width: f64,
    height: f64,
    scale: f64,
) -> oneshot::Receiver<Result<Vec<u8>, String>> {
    let (tx, rx) = oneshot::channel();
    let width = width.clamp(1.0, MAX_SNAPSHOT_SIDE);
    let height = height.clamp(1.0, MAX_SNAPSHOT_SIDE);
    imp::render(
        html,
        width,
        height,
        snapshot_width_at_scale(width, height, scale),
        tx,
    );
    rx
}

/// Render SVG curves and thin strokes with two samples per axis where the bitmap budget allows.
/// At display size GPUI's linear sampler averages the four neighboring texels.
pub fn render_svg_at_scale(
    svg: &str,
    width: f64,
    height: f64,
    display_scale: f64,
) -> oneshot::Receiver<Result<Vec<u8>, String>> {
    let page = svg_page(svg, width, height);
    let width = width.clamp(1.0, MAX_SNAPSHOT_SIDE);
    let height = height.clamp(1.0, MAX_SNAPSHOT_SIDE);
    let (tx, rx) = oneshot::channel();
    imp::render(
        &page,
        width,
        height,
        svg_sample_width(width, height, display_scale),
        tx,
    );
    rx
}

fn svg_sample_width(width: f64, height: f64, scale: f64) -> f64 {
    // Snap to physical pixels first so the compositor sees a 2:1 texture, even at a fractional zoom.
    // GPUI's Metal atlas accepts textures up to 16,384 pixels tall.
    let aspect = height / width;
    let limit = MAX_SNAPSHOT_PIXELS_WIDE
        .min((MAX_SNAPSHOT_PIXELS / aspect).sqrt())
        .min(16_384.0 / aspect)
        .floor();
    let displayed = (width * scale).round().clamp(1.0, limit);
    let doubled = displayed * 2.0;
    if doubled <= limit { doubled } else { displayed }
}

/// An SVG frame as the page `render_html` draws: the SVG as a `data:` image, the way the web draws
/// it, so its scripts never run and it loads nothing outside itself.
pub fn svg_page(svg: &str, width: f64, height: f64) -> String {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(svg);
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"></head><body style="margin:0;background:#fff"><img style="display:block;width:{width}px;height:{height}px" src="data:image/svg+xml;base64,{data}"></body></html>"#
    )
}

/// Blocks every load except the frame itself and `data:` URLs (docs: frames are self-contained).
pub const CONTENT_RULES: &str = r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}}
]"#;

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::oneshot;

    pub fn render(
        _html: &str,
        _width: f64,
        _height: f64,
        _pixels_wide: f64,
        tx: oneshot::Sender<Result<Vec<u8>, String>>,
    ) {
        let _ = tx.send(Err(
            "HTML frames are drawn only in the macOS app.".to_owned()
        ));
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send,
    };
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization as _, NSBitmapImageFileType, NSBitmapImageRep,
        NSImage,
    };
    use objc2_foundation::{
        NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
        NSString,
    };
    use objc2_web_kit::{
        WKContentRuleList, WKContentRuleListStore, WKNavigation, WKNavigationAction,
        WKNavigationActionPolicy, WKNavigationDelegate, WKSnapshotConfiguration, WKWebView,
        WKWebViewConfiguration, WKWebsiteDataStore,
    };

    use super::{CONTENT_RULES, oneshot};

    type Reply = oneshot::Sender<Result<Vec<u8>, String>>;

    struct Job {
        html: String,
        width: f64,
        height: f64,
        pixels_wide: f64,
        reply: Reply,
    }

    /// A view being drawn, kept alive until its snapshot is taken.
    struct Live {
        _view: Retained<WKWebView>,
        _delegate: Retained<FrameDelegate>,
    }

    type RuleResult = Result<Retained<WKContentRuleList>, String>;
    type Pending = Box<dyn FnOnce(RuleResult)>;

    enum Rules {
        Compiling(Vec<Pending>),
        Ready(Retained<WKContentRuleList>),
        Failed(String),
    }

    thread_local! {
        static RULES: RefCell<HashMap<&'static str, Rules>> = RefCell::new(HashMap::new());
        static LIVE: RefCell<HashMap<usize, Live>> = RefCell::new(HashMap::new());
        static NEXT: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Ivars {
        key: usize,
        width: f64,
        height: f64,
        pixels_wide: f64,
        /// Only the first navigation (the frame's own text) is allowed.
        first: Cell<bool>,
        reply: RefCell<Option<Reply>>,
    }

    define_class!(
        // SAFETY: This is a main-thread NSObject subclass with Rust-owned ivars.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Ivars]
        struct FrameDelegate;

        // SAFETY: NSObject supplies the protocol methods unchanged.
        unsafe impl NSObjectProtocol for FrameDelegate {}

        // SAFETY: The selectors and argument types match WKNavigationDelegate,
        // including nullable navigations. WebKit calls on the main thread and
        // decide invokes its borrowed decision handler exactly once.
        unsafe impl WKNavigationDelegate for FrameDelegate {
            #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
            fn decide(
                &self,
                _web_view: &WKWebView,
                _action: &WKNavigationAction,
                decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
            ) {
                // Meta refresh, link targets, form posts and frames all ask here; only the load
                // of the frame's text itself goes through.
                let allow = self.ivars().first.replace(false);
                decision.call((if allow {
                    WKNavigationActionPolicy::Allow
                } else {
                    WKNavigationActionPolicy::Cancel
                },));
            }

            #[unsafe(method(webView:didFinishNavigation:))]
            fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
                self.snapshot(web_view);
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            fn did_fail(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                self.finish(Err(error.localizedDescription().to_string()));
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn did_fail_provisional(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                self.finish(Err(error.localizedDescription().to_string()));
            }

            #[unsafe(method(webViewWebContentProcessDidTerminate:))]
            fn terminated(&self, _web_view: &WKWebView) {
                self.finish(Err("The frame's renderer stopped.".to_owned()));
            }
        }
    );

    impl FrameDelegate {
        fn new(
            mtm: MainThreadMarker,
            key: usize,
            width: f64,
            height: f64,
            pixels_wide: f64,
            reply: Reply,
        ) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars {
                key,
                width,
                height,
                pixels_wide,
                first: Cell::new(true),
                reply: RefCell::new(Some(reply)),
            });
            // SAFETY: The freshly allocated delegate has its ivars installed.
            // NSObject's init consumes that allocation and returns a +1 object.
            unsafe { msg_send![super(this), init] }
        }

        fn snapshot(&self, web_view: &WKWebView) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let ivars = self.ivars();
            let key = ivars.key;
            // SAFETY: mtm verifies main-thread creation of this snapshot configuration.
            let config = unsafe { WKSnapshotConfiguration::new(mtm) };
            // SAFETY: The rect matches the hidden view's original bounds. The
            // positive, finite width is copied from the temporary NSNumber.
            unsafe {
                config.setRect(NSRect::new(
                    NSPoint::new(0.0, 0.0),
                    NSSize::new(ivars.width, ivars.height),
                ));
                config.setSnapshotWidth(Some(&NSNumber::new_f64(ivars.pixels_wide)));
            }
            let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
                // SAFETY: WebKit supplies nullable objects valid for this
                // completion. Only owned PNG bytes or an error string escape.
                let (image, error) = unsafe { (image.as_ref(), error.as_ref()) };
                let result = match image {
                    Some(image) => png(image),
                    None => Err(error.map_or_else(
                        || "The frame could not be drawn.".to_owned(),
                        |e| e.localizedDescription().to_string(),
                    )),
                };
                finish_key(key, result);
            });
            // SAFETY: The view and config are live on the main thread. WebKit
            // copies the escaping block, which captures only the job key.
            unsafe {
                web_view.takeSnapshotWithConfiguration_completionHandler(Some(&config), &done)
            };
        }

        fn finish(&self, result: Result<Vec<u8>, String>) {
            finish_key(self.ivars().key, result);
        }
    }

    /// Replies once and drops the view.
    fn finish_key(key: usize, result: Result<Vec<u8>, String>) {
        let live = LIVE.with(|live| live.borrow_mut().remove(&key));
        if let Some(live) = live
            && let Some(reply) = live._delegate.ivars().reply.borrow_mut().take()
        {
            let _ = reply.send(result);
        }
    }

    pub(crate) fn png(image: &NSImage) -> Result<Vec<u8>, String> {
        let tiff = image
            .TIFFRepresentation()
            .ok_or("The frame image has no data.")?;
        let rep = NSBitmapImageRep::imageRepWithData(&tiff)
            .ok_or("The frame image could not be read.")?;
        // SAFETY: The empty properties dictionary has no keys or values of a
        // mismatched Objective-C type. AppKit uses its default PNG settings.
        let data = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        }
        .ok_or("The frame image could not be encoded.")?;
        Ok(data.to_vec())
    }

    pub fn render(html: &str, width: f64, height: f64, pixels_wide: f64, reply: Reply) {
        // f64::clamp preserves NaN. Keep invalid geometry out of AppKit.
        if ![width, height, pixels_wide]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.0)
        {
            let _ = reply.send(Err("The frame dimensions are invalid.".to_owned()));
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = reply.send(Err("Frames are drawn on the main thread.".to_owned()));
            return;
        };
        let job = Job {
            html: html.to_owned(),
            width,
            height,
            pixels_wide,
            reply,
        };
        with_rules(FRAME_RULES, mtm, move |result| match result {
            Ok(list) => start(job, &list, mtm),
            Err(err) => {
                let _ = job.reply.send(Err(err));
            }
        });
    }

    /// A content rule list, by the name WebKit keeps its compiled form under.
    #[derive(Clone, Copy)]
    pub(crate) struct RuleList {
        pub name: &'static str,
        pub rules: &'static str,
    }

    const FRAME_RULES: RuleList = RuleList {
        name: "rushdino-design-frames",
        rules: CONTENT_RULES,
    };

    /// Share only the immutable resource filter. Each caller creates its own WebKit context.
    pub(crate) fn with_rules(
        list: RuleList,
        mtm: MainThreadMarker,
        callback: impl FnOnce(RuleResult) + 'static,
    ) {
        let callback: Pending = Box::new(callback);
        RULES.with(|state| {
            let mut rules = state.borrow_mut();
            match rules.get_mut(list.name) {
                Some(Rules::Ready(list)) => {
                    let list = list.clone();
                    drop(rules);
                    callback(Ok(list));
                }
                Some(Rules::Failed(err)) => {
                    let error = err.clone();
                    drop(rules);
                    callback(Err(error));
                }
                Some(Rules::Compiling(waiting)) => waiting.push(callback),
                None => {
                    rules.insert(list.name, Rules::Compiling(vec![callback]));
                    drop(rules);
                    compile_rules(list, mtm);
                }
            }
        });
    }

    fn compile_rules(source: RuleList, mtm: MainThreadMarker) {
        // SAFETY: mtm proves this main-thread-only store is requested on
        // the main thread. The default store can be unavailable.
        let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
            settle_rules(source.name, Err("The sandbox is not available.".to_owned()));
            return;
        };
        let done = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
            // SAFETY: WebKit lends both nullable objects to the callback. We
            // retain the list before caching it and copy the error text here.
            let (list, error) = unsafe { (list.as_ref(), error.as_ref()) };
            let result = match list {
                Some(list) => Ok(list.retain()),
                None => Err(error.map_or_else(
                    || "The sandbox could not be set up.".to_owned(),
                    |e| e.localizedDescription().to_string(),
                )),
            };
            settle_rules(source.name, result);
        });
        // SAFETY: The identifier, encoded rules and completion are all non-null.
        // WebKit takes its own copies for the asynchronous compilation. The
        // block captures only static strings and completes on the main thread.
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str(source.name)),
                Some(&NSString::from_str(source.rules)),
                Some(&done),
            )
        };
    }

    /// Without its rule list nothing is drawn (fail closed).
    fn settle_rules(name: &'static str, result: RuleResult) {
        let settled = match &result {
            Ok(list) => Rules::Ready(list.clone()),
            Err(err) => Rules::Failed(err.clone()),
        };
        let waiting = RULES.with(|rules| match rules.borrow_mut().insert(name, settled) {
            Some(Rules::Compiling(waiting)) => waiting,
            _ => Vec::new(),
        });
        for callback in waiting {
            callback(result.clone());
        }
    }

    fn start(job: Job, rules: &WKContentRuleList, mtm: MainThreadMarker) {
        let key = NEXT.with(|n| {
            let key = n.get();
            n.set(key.wrapping_add(1));
            key
        });
        // SAFETY: The rule callback runs on the main thread identified by mtm.
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        // SAFETY: This configuration is private until the view is created.
        // It retains the temporary data store, and the user content controller
        // retains the compiled rule list on the main thread.
        unsafe {
            config
                .defaultWebpagePreferences()
                .setAllowsContentJavaScript(false);
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.userContentController().addContentRuleList(rules);
        }
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(job.width, job.height));
        // SAFETY: Initialize a fresh main-thread WKWebView once with the
        // validated frame and a live configuration, which WebKit copies.
        let view = unsafe {
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config)
        };
        let delegate =
            FrameDelegate::new(mtm, key, job.width, job.height, job.pixels_wide, job.reply);
        // SAFETY: FrameDelegate implements the protocol. WebKit holds it
        // weakly, so LIVE retains both it and the view before loading starts.
        unsafe { view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        // Frames draw in the light appearance whatever the app's or the Mac's theme, so a frame's
        // picture is the same for everyone (its `prefers-color-scheme` reads light).
        // SAFETY: AppKit exports this immutable appearance name for the
        // process lifetime. The lookup runs on the view's main thread.
        let aqua = unsafe { objc2_app_kit::NSAppearanceNameAqua };
        if let Some(light) = NSAppearance::appearanceNamed(aqua) {
            view.setAppearance(Some(&light));
        }
        LIVE.with(|live| {
            live.borrow_mut().insert(
                key,
                Live {
                    _view: view.clone(),
                    _delegate: delegate,
                },
            )
        });
        let html = NSString::from_str(&job.html);
        // SAFETY: The main-thread view and delegate are retained in LIVE.
        // WebKit consumes the string during the call and permits a nil base URL.
        if unsafe { view.loadHTMLString_baseURL(&html, None) }.is_none() {
            finish_key(key, Err("The frame could not be loaded.".to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn invalid_geometry_is_rejected_before_a_web_view_is_created() {
        for mut reply in [
            render_html("", f64::NAN, 200.0),
            render_svg_at_scale("", 300.0, 200.0, f64::NAN),
        ] {
            assert_eq!(
                reply.try_recv(),
                Ok(Some(Err("The frame dimensions are invalid.".to_owned())))
            );
        }
    }

    #[test]
    fn raster_width_tracks_zoom_and_display_density() {
        assert_eq!(snapshot_width_at_scale(400.0, 300.0, 0.25), 100.0);
        assert_eq!(snapshot_width_at_scale(400.0, 300.0, 0.5), 200.0);
        assert_eq!(snapshot_width_at_scale(1.0, 1.0, 0.1), 1.0);
    }

    #[test]
    fn svg_supersampling_matches_the_display_or_falls_back_within_bitmap_limits() {
        assert_eq!(svg_sample_width(1280.0, 800.0, 0.4), 1024.0);
        assert_eq!(svg_sample_width(1280.0, 800.0, 0.8), 2048.0);
        assert_eq!(svg_sample_width(101.0, 100.0, 0.5), 102.0);
        // Keep the native display resolution if doubling would exceed width, area or atlas height.
        assert_eq!(svg_sample_width(3000.0, 1000.0, 1.0), 3000.0);
        assert_eq!(svg_sample_width(2000.0, 3000.0, 1.0), 2000.0);
        assert_eq!(svg_sample_width(200.0, 6000.0, 2.0), 400.0);
    }

    #[test]
    fn a_drawing_is_twice_the_frame_and_never_past_the_pixel_caps() {
        assert_eq!(snapshot_width(400.0, 300.0), 800.0);
        assert_eq!(snapshot_width(1440.0, 900.0), 2880.0);
        for (w, h) in [
            (6000.0, 6000.0),
            (1440.0, 6000.0),
            (6000.0, 100.0),
            (390.0, 6000.0),
        ] {
            let wide = snapshot_width(w, h);
            let tall = wide * h / w;
            assert!(wide <= MAX_SNAPSHOT_PIXELS_WIDE, "{w}x{h}: {wide} wide");
            assert!(
                wide * tall <= MAX_SNAPSHOT_PIXELS + 1.0,
                "{w}x{h}: {} pixels",
                wide * tall
            );
        }
    }
}
