//! macOS CEF (Chromium 158) `BrowserTab` embedded inside `gpui::NativeView` via a child `NSView`.
//!
//! Communicates with `inspector.js` strictly inside an isolated CDP world
//! (`"rushdino-browser-inspector"`) using `Runtime.addBinding` + `Page.addScriptToEvaluateOnNewDocument`
//! so chat text and bot replies never enter Chromium, and captures screenshots via
//! `Page.captureScreenshot`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use cef::{
    BeforeDownloadCallback, Browser, BrowserSettings, Callback, CefString, Client,
    DevToolsMessageObserver, DictionaryValue, DisplayHandler, DownloadHandler, DownloadItem,
    DownloadItemCallback, Errorcode, Frame, ImplBeforeDownloadCallback, ImplBrowser,
    ImplBrowserHost, ImplClient, ImplDevToolsMessageObserver, ImplDisplayHandler,
    ImplDownloadHandler, ImplDownloadItem, ImplFrame, ImplJsdialogCallback, ImplJsdialogHandler,
    ImplLifeSpanHandler, ImplLoadHandler, ImplRequest, ImplRequestHandler,
    ImplResourceRequestHandler, JsdialogCallback, JsdialogHandler, JsdialogType, LifeSpanHandler,
    LoadHandler, LogSeverity, Point, PopupFeatures, Rect, Registration, Request,
    RequestContextSettings, RequestHandler, ResourceRequestHandler, ReturnValue, RuntimeStyle,
    TerminationStatus, WindowInfo, WindowOpenDisposition, WrapClient, WrapDevToolsMessageObserver,
    WrapDisplayHandler, WrapDownloadHandler, WrapJsdialogHandler, WrapLifeSpanHandler,
    WrapLoadHandler, WrapRequestHandler, WrapResourceRequestHandler, rc::Rc as _, wrap_client,
    wrap_dev_tools_message_observer, wrap_display_handler, wrap_download_handler,
    wrap_jsdialog_handler, wrap_life_span_handler, wrap_load_handler, wrap_request_handler,
    wrap_resource_request_handler,
};
use dispatch2::{DispatchQueue, MainThreadBound};
use gpui::{App, NativeView, Window};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAutoresizingMaskOptions, NSTextField, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

use super::cef_runtime;
use super::{BrowserEvent, PickedPoint, PinOverlaySpec, url_is_blocked_api, url_scheme_allowed};

const INSPECTOR_JS: &str = include_str!("inspector.js");
const INSPECTOR_WORLD: &str = "rushdino-browser-inspector";
const INSPECTOR_BINDING: &str = "__rdBrowserPost";
const MAX_CONSOLE_ERRORS: usize = 20;

type EventSink = Rc<dyn Fn(BrowserEvent)>;
type SnapshotCb = Box<dyn FnOnce(Result<Vec<u8>, String>)>;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct RushCefHostView;

    impl RushCefHostView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, new_size: NSSize) {
            // SAFETY: Forward AppKit's NSSize unchanged to NSView's void setter on the
            // same main-thread receiver. Super dispatch bypasses this override.
            let _: () = unsafe { msg_send![super(self), setFrameSize: new_size] };
            self.fit_subviews();
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews_with_old_size(&self, old_size: NSSize) {
            // SAFETY: This is NSView's main-thread resize callback. Its superclass
            // implementation takes the same old NSSize by value and returns void.
            let _: () = unsafe { msg_send![super(self), resizeSubviewsWithOldSize: old_size] };
            self.fit_subviews();
        }
    }
);

impl RushCefHostView {
    fn new(width: f64, height: f64, mtm: MainThreadMarker) -> Retained<Self> {
        let frame = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(width.max(1.0), height.max(1.0)),
        );
        let view = RushCefHostView::alloc(mtm).set_ivars(());
        // SAFETY: The subclass ivars are initialized. NSView's designated initializer
        // consumes this fresh main-thread allocation and returns a +1 view for Retained.
        let view: Retained<Self> = unsafe { msg_send![super(view), initWithFrame: frame] };
        view.setAutoresizesSubviews(true);
        view
    }

    fn fit_subviews(&self) {
        let bounds = self.bounds();
        let subviews = self.subviews();
        for i in 0..subviews.count() {
            let sub = subviews.objectAtIndex(i);
            sub.setFrame(bounds);
            sub.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
        }
    }
}

fn non_colliding_download_path(suggested: &str) -> PathBuf {
    let base_dir = dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir);
    let safe_name = std::path::Path::new(suggested)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("download");
    let candidate = base_dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = std::path::Path::new(safe_name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path.extension().and_then(|s| s.to_str());
    for index in 1..10_000 {
        let name = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({index}).{ext}"),
            _ => format!("{stem} ({index})"),
        };
        let next = base_dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    base_dir.join(format!("{stem}-{}", uuid::Uuid::new_v4()))
}

#[derive(Default)]
struct NavState {
    url: String,
    title: String,
    can_go_back: bool,
    can_go_forward: bool,
    is_loading: bool,
    progress: f64,
}

struct TabInner {
    told: EventSink,
    blocked_port: Option<u16>,
    browser: Option<Browser>,
    devtools_reg: Option<Registration>,
    inspector_ctx_id: Option<i64>,
    next_cdp_id: i32,
    pending_snapshots: HashMap<i32, SnapshotCb>,
    downloads: HashMap<u32, PathBuf>,
    comment_mode: bool,
    pins_json: String,
    active_pin_json: String,
    dark: bool,
    muted: bool,
    error_count: usize,
    nav: NavState,
    cdp_initialized: bool,
}

impl TabInner {
    fn emit(&self, event: BrowserEvent) {
        (self.told)(event);
    }

    fn emit_nav(&self) {
        self.emit(BrowserEvent::Navigated {
            url: self.nav.url.clone(),
            title: self.nav.title.clone(),
            can_go_back: self.nav.can_go_back,
            can_go_forward: self.nav.can_go_forward,
            is_loading: self.nav.is_loading,
            progress: self.nav.progress,
        });
    }

    fn next_id(&mut self) -> i32 {
        let id = self.next_cdp_id.max(1);
        self.next_cdp_id = id.wrapping_add(1).max(1);
        id
    }

    fn send_cdp(&mut self, method: &str, params: serde_json::Value) -> Option<i32> {
        let host = self.browser.as_ref()?.host()?;
        let id = self.next_id();
        let payload = serde_json::json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let bytes = serde_json::to_vec(&payload).ok()?;
        let sent = host.send_dev_tools_message(Some(bytes.as_slice()));
        if sent == 1 { Some(id) } else { None }
    }

    fn eval_inspector(&mut self, expression: String) {
        let Some(ctx_id) = self.inspector_ctx_id else {
            return;
        };
        let _ = self.send_cdp(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": expression,
                "contextId": ctx_id,
                "silent": true,
            }),
        );
    }

    fn sync_inspector_state(&mut self) {
        let flag = if self.comment_mode { "true" } else { "false" };
        let pins = self.pins_json.clone();
        let active = self.active_pin_json.clone();
        self.eval_inspector(format!(
            "globalThis.__rdBrowserInspector?.setMode({flag});globalThis.__rdBrowserInspector?.setPins({pins}, {active});"
        ));
    }

    fn apply_dark_media(&mut self) {
        let value = if self.dark { "dark" } else { "light" };
        let _ = self.send_cdp(
            "Emulation.setEmulatedMedia",
            serde_json::json!({
                "features": [
                    { "name": "prefers-color-scheme", "value": value }
                ]
            }),
        );
    }

    fn init_cdp(&mut self) {
        if self.cdp_initialized {
            return;
        }
        self.cdp_initialized = true;
        let _ = self.send_cdp("Page.enable", serde_json::json!({}));
        let _ = self.send_cdp("Runtime.enable", serde_json::json!({}));
        let _ = self.send_cdp(
            "Runtime.addBinding",
            serde_json::json!({
                "name": INSPECTOR_BINDING,
                "executionContextName": INSPECTOR_WORLD,
            }),
        );
        let _ = self.send_cdp(
            "Page.addScriptToEvaluateOnNewDocument",
            serde_json::json!({
                "source": INSPECTOR_JS,
                "worldName": INSPECTOR_WORLD,
            }),
        );
        self.apply_dark_media();
    }

    fn handle_inspector_message(&self, raw: &str) {
        let (kind, payload) = raw.split_once('\n').unwrap_or((raw, ""));
        match kind {
            "picked" => {
                if let Ok(point) = serde_json::from_str::<PickedPoint>(payload) {
                    self.emit(BrowserEvent::PointPicked(Box::new(point)));
                }
            }
            "pin_click" => {
                #[derive(serde::Deserialize)]
                struct Click {
                    pin_id: String,
                    x: f64,
                    y: f64,
                }
                if let Ok(c) = serde_json::from_str::<Click>(payload) {
                    self.emit(BrowserEvent::PinClicked {
                        pin_id: c.pin_id,
                        x: c.x,
                        y: c.y,
                    });
                }
            }
            "pin_pos" => {
                #[derive(serde::Deserialize)]
                struct Pos {
                    pin_id: String,
                    x: f64,
                    y: f64,
                    visible: bool,
                }
                if let Ok(p) = serde_json::from_str::<Pos>(payload) {
                    self.emit(BrowserEvent::PinPosition {
                        pin_id: p.pin_id,
                        x: p.x,
                        y: p.y,
                        visible: p.visible,
                    });
                }
            }
            "error" => {
                let msg = payload.trim();
                if !msg.is_empty() {
                    self.emit(BrowserEvent::PageError(msg.to_owned()));
                }
            }
            "selection" => {
                self.emit(BrowserEvent::SelectionChanged(payload.to_owned()));
            }
            _ => {}
        }
    }
}

fn cef_str(s: Option<&CefString>) -> String {
    s.map(ToString::to_string).unwrap_or_default()
}

fn cef_userfree(s: cef::CefStringUserfree) -> String {
    CefString::from(&s).to_string()
}

// CEF can acquire and release handlers on its IO thread. Only their shared Arc may
// cross threads. BrowserTab and the callbacks access the Rc on the AppKit thread.
struct TabCallbacks(Option<MainThreadBound<Rc<RefCell<TabInner>>>>);

impl TabCallbacks {
    fn on_main(&self) -> Option<&RefCell<TabInner>> {
        Some(self.0.as_ref()?.get(MainThreadMarker::new()?))
    }
}

impl Drop for TabCallbacks {
    fn drop(&mut self) {
        // MainThreadBound normally waits for the main queue on drop. During shutdown
        // that queue may itself be waiting for CEF's IO thread.
        if MainThreadMarker::new().is_none()
            && let Some(state) = self.0.take()
        {
            DispatchQueue::main().exec_async(move || drop(state));
        }
    }
}

wrap_dev_tools_message_observer! {
    struct RushDevToolsObserver {
        inner: Arc<TabCallbacks>,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_event(
            &self,
            _browser: Option<&mut Browser>,
            method: Option<&CefString>,
            params: Option<&[u8]>,
        ) {
            let Some(tab) = self.inner.on_main() else { return };
            let method = cef_str(method);
            let Some(bytes) = params else {
                return;
            };
            match method.as_str() {
                "Runtime.executionContextCreated" => {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) {
                        let ctx = &val["context"];
                        let name = ctx["name"].as_str().unwrap_or("");
                        let is_default = ctx["auxData"]["isDefault"].as_bool().unwrap_or(true);
                        if name == INSPECTOR_WORLD
                            && !is_default
                            && let Some(id) = ctx["id"].as_i64()
                        {
                            let mut inner = tab.borrow_mut();
                            inner.inspector_ctx_id = Some(id);
                            inner.sync_inspector_state();
                        }
                    }
                }
                "Runtime.executionContextsCleared" => {
                    tab.borrow_mut().inspector_ctx_id = None;
                }
                "Runtime.bindingCalled" => {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes)
                        && val["name"].as_str() == Some(INSPECTOR_BINDING)
                        && let Some(payload) = val["payload"].as_str()
                    {
                        tab.borrow().handle_inspector_message(payload);
                    }
                }
                _ => {}
            }
        }

        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut Browser>,
            message_id: i32,
            success: i32,
            result: Option<&[u8]>,
        ) {
            let Some(tab) = self.inner.on_main() else { return };
            let cb = tab.borrow_mut().pending_snapshots.remove(&message_id);
            let Some(cb) = cb else {
                return;
            };
            if success == 0 {
                cb(Err("Chromium screenshot failed.".to_owned()));
                return;
            }
            let Some(bytes) = result else {
                cb(Err("Chromium returned an empty screenshot.".to_owned()));
                return;
            };
            let parsed = serde_json::from_slice::<serde_json::Value>(bytes)
                .map_err(|e| format!("Could not parse screenshot response: {e}"))
                .and_then(|val| {
                    let b64 = val["data"]
                        .as_str()
                        .ok_or_else(|| "Screenshot response missing data.".to_owned())?;
                    base64::engine::general_purpose::STANDARD
                        .decode(b64)
                        .map_err(|e| format!("Could not decode screenshot base64: {e}"))
                });
            cb(parsed);
        }
    }
}

wrap_life_span_handler! {
    struct RushLifeSpanHandler {
        inner: Arc<TabCallbacks>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let (Some(tab), Some(browser)) = (self.inner.on_main(), browser) else {
                return;
            };
            let cloned = browser.clone();
            let mut inner = tab.borrow_mut();
            if inner.browser.is_some() {
                return;
            }
            cef_runtime::register_browser(&cloned);
            let reg = cloned.host().and_then(|host| {
                host.set_audio_muted(i32::from(inner.muted));
                let mut obs: DevToolsMessageObserver =
                    RushDevToolsObserver::new(self.inner.clone());
                host.add_dev_tools_message_observer(Some(&mut obs))
            });
            inner.browser = Some(cloned);
            inner.devtools_reg = reg;
            inner.init_cdp();
        }

        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            let Some(tab) = self.inner.on_main() else { return 1 };
            let url = cef_str(target_url);
            let inner = tab.borrow();
            if !url.is_empty() && (!url_scheme_allowed(&url) || url_is_blocked_api(&url, inner.blocked_port)) {
                return 1;
            }
            if !url.is_empty()
                && matches!(
                    target_disposition,
                    WindowOpenDisposition::NEW_FOREGROUND_TAB
                        | WindowOpenDisposition::NEW_BACKGROUND_TAB
                )
            {
                inner.emit(BrowserEvent::OpenUrlInNewTab(url));
                return 1;
            }
            // Allow OAuth/window.open popups so window.opener continues working.
            0
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(tab) = self.inner.on_main() else { return };
            if let Some(browser) = browser {
                cef_runtime::unregister_browser(browser.identifier());
            }
            let mut inner = tab.borrow_mut();
            inner.devtools_reg = None;
            inner.browser = None;
        }
    }
}

wrap_load_handler! {
    struct RushLoadHandler {
        inner: Arc<TabCallbacks>,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: i32,
            can_go_back: i32,
            can_go_forward: i32,
        ) {
            let Some(tab) = self.inner.on_main() else { return };
            let mut state = tab.borrow_mut();
            state.nav.is_loading = is_loading != 0;
            state.nav.can_go_back = can_go_back != 0;
            state.nav.can_go_forward = can_go_forward != 0;
            state.emit_nav();
        }

        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _http_status_code: i32,
        ) {
            let is_main = frame.is_some_and(|f| f.is_main() != 0);
            if is_main && let Some(tab) = self.inner.on_main() {
                let mut state = tab.borrow_mut();
                state.sync_inspector_state();
            }
        }

        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            error_text: Option<&CefString>,
            failed_url: Option<&CefString>,
        ) {
            if error_code == Errorcode::ABORTED {
                return;
            }
            if !frame.is_some_and(|f| f.is_main() != 0) {
                return;
            }
            let msg = cef_str(error_text);
            let url = cef_str(failed_url);
            let text = if url.is_empty() {
                msg
            } else {
                format!("{msg} ({url})")
            };
            if !text.trim().is_empty() && let Some(tab) = self.inner.on_main() {
                tab.borrow().emit(BrowserEvent::PageError(text));
            }
        }
    }
}

wrap_display_handler! {
    struct RushDisplayHandler {
        inner: Arc<TabCallbacks>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if !frame.is_some_and(|f| f.is_main() != 0) {
                return;
            }
            let Some(tab) = self.inner.on_main() else { return };
            let mut state = tab.borrow_mut();
            state.nav.url = cef_str(url);
            state.emit_nav();
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let Some(tab) = self.inner.on_main() else { return };
            let mut state = tab.borrow_mut();
            state.nav.title = cef_str(title);
            state.emit_nav();
        }

        fn on_loading_progress_change(&self, _browser: Option<&mut Browser>, progress: f64) {
            let Some(tab) = self.inner.on_main() else { return };
            let mut state = tab.borrow_mut();
            state.nav.progress = progress;
            state.emit_nav();
        }

        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            level: LogSeverity,
            message: Option<&CefString>,
            source: Option<&CefString>,
            line: i32,
        ) -> i32 {
            if level == LogSeverity::ERROR || level == LogSeverity::FATAL {
                let Some(tab) = self.inner.on_main() else { return 0 };
                let mut state = tab.borrow_mut();
                if state.error_count < MAX_CONSOLE_ERRORS {
                    let msg = cef_str(message);
                    if !msg.trim().is_empty() {
                        state.error_count += 1;
                        let src = cef_str(source);
                        let formatted = if !src.is_empty() && line > 0 {
                            format!("{msg} ({src}:{line})")
                        } else {
                            msg
                        };
                        state.emit(BrowserEvent::PageError(formatted));
                    }
                }
            }
            0
        }
    }
}

// Holds only `Copy + Send + Sync` data because `on_before_resource_load` runs on CEF's IO thread.
wrap_resource_request_handler! {
    struct RushResourceRequestHandler {
        blocked_port: Option<u16>,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else {
                return ReturnValue::CONTINUE;
            };
            let url = cef_userfree(request.url());
            if url_is_blocked_api(&url, self.blocked_port) {
                return ReturnValue::CANCEL;
            }
            ReturnValue::CONTINUE
        }
    }
}

wrap_request_handler! {
    struct RushRequestHandler {
        inner: Arc<TabCallbacks>,
        blocked_port: Option<u16>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let Some(request) = request else {
                return 0;
            };
            let url = cef_userfree(request.url());
            if !url_scheme_allowed(&url) || url_is_blocked_api(&url, self.blocked_port) {
                return 1;
            }
            0
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            Some(RushResourceRequestHandler::new(self.blocked_port))
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            if let Some(tab) = self.inner.on_main() {
                tab.borrow().emit(BrowserEvent::ProcessTerminated);
            }
        }
    }
}

wrap_download_handler! {
    struct RushDownloadHandler {
        inner: Arc<TabCallbacks>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            1
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(tab), Some(item)) = (self.inner.on_main(), download_item) else {
                return 0;
            };
            let path = non_colliding_download_path(&cef_str(suggested_name));
            let path_str = path.to_string_lossy().into_owned();
            tab.borrow_mut().downloads.insert(item.id(), path);
            if let Some(cb) = callback {
                cb.cont(Some(&CefString::from(path_str.as_str())), 0);
            }
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            _callback: Option<&mut DownloadItemCallback>,
        ) {
            let (Some(tab), Some(item)) = (self.inner.on_main(), download_item) else {
                return;
            };
            let id = item.id();
            if item.is_complete() != 0 {
                // Release the mutable borrow before notifying the app from CEF's callback.
                let path = tab.borrow_mut().downloads.remove(&id);
                if let Some(path) = path {
                    let filename = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("download")
                        .to_owned();
                    tab.borrow().emit(BrowserEvent::DownloadFinished { filename, path });
                }
            } else if item.is_canceled() != 0
                && tab.borrow_mut().downloads.remove(&id).is_some()
            {
                tab.borrow().emit(BrowserEvent::DownloadFailed("Download canceled".to_owned()));
            }
        }
    }
}

wrap_jsdialog_handler! {
    struct RushJsdialogHandler;

    impl JsdialogHandler {
        fn on_jsdialog(
            &self,
            _browser: Option<&mut Browser>,
            _origin_url: Option<&CefString>,
            dialog_type: JsdialogType,
            message_text: Option<&CefString>,
            default_prompt_text: Option<&CefString>,
            callback: Option<&mut JsdialogCallback>,
            _suppress_message: Option<&mut i32>,
        ) -> i32 {
            let Some(mtm) = MainThreadMarker::new() else {
                if let Some(cb) = callback {
                    cb.cont(0, None);
                }
                return 1;
            };
            let msg = NSString::from_str(&cef_str(message_text));
            let alert = NSAlert::new(mtm);
            match dialog_type {
                JsdialogType::ALERT => {
                    alert.setMessageText(ns_string!("Page says"));
                    alert.setInformativeText(&msg);
                    alert.addButtonWithTitle(ns_string!("Continue"));
                    alert.runModal();
                    if let Some(cb) = callback {
                        cb.cont(1, None);
                    }
                }
                JsdialogType::CONFIRM => {
                    alert.setMessageText(ns_string!("Confirm"));
                    alert.setInformativeText(&msg);
                    alert.addButtonWithTitle(ns_string!("Confirm"));
                    alert.addButtonWithTitle(ns_string!("Cancel"));
                    let ok = alert.runModal() == NSAlertFirstButtonReturn;
                    if let Some(cb) = callback {
                        cb.cont(i32::from(ok), None);
                    }
                }
                JsdialogType::PROMPT => {
                    alert.setMessageText(&msg);
                    let field = NSTextField::initWithFrame(
                        NSTextField::alloc(mtm),
                        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(280.0, 24.0)),
                    );
                    let default = cef_str(default_prompt_text);
                    if !default.is_empty() {
                        field.setStringValue(&NSString::from_str(&default));
                    }
                    alert.setAccessoryView(Some(&field));
                    alert.addButtonWithTitle(ns_string!("Confirm"));
                    alert.addButtonWithTitle(ns_string!("Cancel"));
                    let ok = alert.runModal() == NSAlertFirstButtonReturn;
                    if let Some(cb) = callback {
                        if ok {
                            let val = field.stringValue().to_string();
                            cb.cont(1, Some(&CefString::from(val.as_str())));
                        } else {
                            cb.cont(0, None);
                        }
                    }
                }
                _ => {
                    if let Some(cb) = callback {
                        cb.cont(0, None);
                    }
                }
            }
            1
        }
    }
}

wrap_client! {
    struct RushCefClient {
        inner: Arc<TabCallbacks>,
        blocked_port: Option<u16>,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(RushDisplayHandler::new(self.inner.clone()))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(RushDownloadHandler::new(self.inner.clone()))
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(RushJsdialogHandler::new())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(RushLifeSpanHandler::new(self.inner.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(RushLoadHandler::new(self.inner.clone()))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(RushRequestHandler::new(
                self.inner.clone(),
                self.blocked_port,
            ))
        }
    }
}

/// One live Chromium tab embedded in a GPUI `NativeView`.
pub struct BrowserTab {
    #[allow(dead_code)]
    host_view: Retained<RushCefHostView>,
    inner: Rc<RefCell<TabInner>>,
}

impl BrowserTab {
    #[allow(clippy::too_many_arguments)]
    pub fn new_attached(
        size: (f64, f64),
        initial_url: &str,
        private: bool,
        blocked_port: Option<u16>,
        dark: bool,
        told: impl Fn(BrowserEvent) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, NativeView), String> {
        cef_runtime::init_runtime()?;
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| "Browser tabs must be created on the main thread.".to_owned())?;
        let host_view = RushCefHostView::new(size.0, size.1, mtm);
        // SAFETY: This freshly retained NSView has no parent. GPUI retains the host and
        // controls its frame and hierarchy. CEF is added only as its child below.
        let native_view = unsafe { NativeView::new(NonNull::from(&*host_view).cast(), window, cx) }
            .map_err(|e| format!("Could not attach browser view: {e}"))?;

        let inner = Rc::new(RefCell::new(TabInner {
            told: Rc::new(told),
            blocked_port,
            browser: None,
            devtools_reg: None,
            inspector_ctx_id: None,
            next_cdp_id: 1,
            pending_snapshots: HashMap::new(),
            downloads: HashMap::new(),
            comment_mode: false,
            pins_json: "[]".to_owned(),
            active_pin_json: "null".to_owned(),
            dark,
            muted: false,
            error_count: 0,
            nav: NavState {
                url: initial_url.to_owned(),
                ..NavState::default()
            },
            cdp_initialized: false,
        }));

        let bounds = Rect {
            x: 0,
            y: 0,
            width: size.0.max(1.0) as i32,
            height: size.1.max(1.0) as i32,
        };
        let parent_ptr = Retained::as_ptr(&host_view).cast_mut().cast();
        let mut window_info = WindowInfo::default().set_as_child(parent_ptr, &bounds);
        window_info.runtime_style = RuntimeStyle::ALLOY;

        let browser_settings = BrowserSettings::default();
        let callbacks = Arc::new(TabCallbacks(Some(MainThreadBound::new(inner.clone(), mtm))));
        let mut client: Client = RushCefClient::new(callbacks.clone(), blocked_port);
        let mut req_ctx = if private {
            cef::request_context_create_context(Some(&RequestContextSettings::default()), None)
        } else {
            None
        };

        let created = cef::browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client),
            Some(&CefString::from(initial_url)),
            Some(&browser_settings),
            None,
            req_ctx.as_mut(),
        );
        let browser = created.ok_or_else(|| "Chromium failed to create browser tab.".to_owned())?;

        {
            let mut state = inner.borrow_mut();
            if state.browser.is_none() {
                cef_runtime::register_browser(&browser);
                let reg = browser.host().and_then(|host| {
                    let mut obs: DevToolsMessageObserver =
                        RushDevToolsObserver::new(callbacks.clone());
                    host.add_dev_tools_message_observer(Some(&mut obs))
                });
                state.browser = Some(browser);
                state.devtools_reg = reg;
                state.init_cdp();
            }
        }
        host_view.fit_subviews();
        cef_runtime::pump_events();

        Ok((Self { host_view, inner }, native_view))
    }

    pub fn navigate(&self, url: &str) {
        if let Some(frame) = self
            .inner
            .borrow()
            .browser
            .as_ref()
            .and_then(|b| b.main_frame())
        {
            frame.load_url(Some(&CefString::from(url)));
        }
    }

    pub fn go_back(&self) {
        if let Some(browser) = self.inner.borrow().browser.as_ref() {
            browser.go_back();
        }
    }

    pub fn go_forward(&self) {
        if let Some(browser) = self.inner.borrow().browser.as_ref() {
            browser.go_forward();
        }
    }

    pub fn reload(&self) {
        if let Some(browser) = self.inner.borrow().browser.as_ref() {
            browser.reload();
        }
    }

    pub fn stop(&self) {
        if let Some(browser) = self.inner.borrow().browser.as_ref() {
            browser.stop_load();
        }
    }

    #[cfg(feature = "visual-snapshot")]
    pub fn set_frame_size_for_snapshot(&self, w: f64, h: f64) {
        self.host_view
            .setFrameSize(NSSize::new(w.max(1.0), h.max(1.0)));
        if let Some(host) = self.inner.borrow().browser.as_ref().and_then(|b| b.host()) {
            host.was_resized();
        }
        cef_runtime::pump_events();
    }

    pub fn set_dark(&self, dark: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.dark == dark {
            return;
        }
        inner.dark = dark;
        inner.apply_dark_media();
    }

    pub fn quiet(&self, quiet: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.muted == quiet {
            return;
        }
        inner.muted = quiet;
        if let Some(host) = inner.browser.as_ref().and_then(|b| b.host()) {
            host.set_audio_muted(i32::from(quiet));
        }
    }

    pub fn set_comment_mode(&self, on: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.comment_mode = on;
        let flag = if on { "true" } else { "false" };
        inner.eval_inspector(format!("globalThis.__rdBrowserInspector?.setMode({flag});"));
    }

    pub fn sync_pins(&self, pins: &[PinOverlaySpec], active_pin_id: Option<&str>) {
        let pins_json = serde_json::to_string(pins).unwrap_or_else(|_| "[]".to_owned());
        let active_json = serde_json::to_string(&active_pin_id).unwrap_or_else(|_| "null".into());
        let mut inner = self.inner.borrow_mut();
        inner.pins_json = pins_json.clone();
        inner.active_pin_json = active_json.clone();
        inner.eval_inspector(format!(
            "globalThis.__rdBrowserInspector?.setPins({pins_json}, {active_json});"
        ));
    }

    pub fn reset_errors(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.error_count = 0;
        inner.eval_inspector("globalThis.__rdBrowserInspector?.resetErrors();".to_owned());
    }

    pub fn snapshot(&self, callback: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
        let mut inner = self.inner.borrow_mut();
        match inner.send_cdp(
            "Page.captureScreenshot",
            serde_json::json!({ "format": "png" }),
        ) {
            Some(id) => {
                inner.pending_snapshots.insert(id, Box::new(callback));
            }
            None => callback(Err("Could not capture Chromium screenshot.".to_owned())),
        }
    }

    pub fn open_devtools(&self) {
        let Some(host) = self.inner.borrow().browser.as_ref().and_then(|b| b.host()) else {
            return;
        };
        let window_info = WindowInfo {
            window_name: CefString::from("DevTools"),
            runtime_style: RuntimeStyle::ALLOY,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 960,
                height: 640,
            },
            ..WindowInfo::default()
        };
        let settings = BrowserSettings::default();
        let origin = Point { x: 0, y: 0 };
        host.show_dev_tools(Some(&window_info), None, Some(&settings), Some(&origin));
    }
}

impl Drop for BrowserTab {
    fn drop(&mut self) {
        let browser = {
            let mut inner = self.inner.borrow_mut();
            inner.devtools_reg = None;
            inner.pending_snapshots.clear();
            inner.browser.take()
        };
        if let Some(browser) = browser {
            let id = browser.identifier();
            if let Some(host) = browser.host() {
                host.close_browser(1);
            }
            cef_runtime::unregister_browser(id);
        }
    }
}
