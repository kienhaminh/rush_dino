//! Explicit, interactive previews of self-contained HTML. Canvas snapshots stay script-free.
use std::cell::Cell;

use gpui::Context;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_app_kit::{
    NSBackingStoreType, NSEvent, NSEventModifierFlags, NSWindow, NSWindowDelegate,
    NSWindowStyleMask,
};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use objc2_web_kit::{
    WKContentRuleList, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::FilePage;

pub(super) fn supports(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}

impl FilePage {
    pub(super) fn preview_html(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.document.input else {
            return;
        };
        let html = input.read(cx).value().to_string();
        let title = format!("Preview — {}", crate::models::spaces::file_name(&self.path));
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (tx, rx) = futures::channel::oneshot::channel();
        crate::frame_render::imp::with_rules(mtm, move |result| {
            let _ = tx.send(result);
        });
        let path_epoch = self.path_epoch;
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.path_epoch != path_epoch || this.detached_reason.is_some() {
                    return;
                }
                match result {
                    Ok(rules) => {
                        this.document.html_window = Some(Preview::open(mtm, &title, &html, &rules))
                    }
                    Err(error) => this.document.buffer.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub struct State {
    first: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    struct RushHtmlDelegate;
    unsafe impl NSObjectProtocol for RushHtmlDelegate {}
    unsafe impl WKNavigationDelegate for RushHtmlDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // A fragment jumps within this page. Never follow a link to another document.
            let allowed = self.ivars().first.replace(false)
                || unsafe { action.request() }
                    .URL()
                    .and_then(|url| url.absoluteString())
                    .is_some_and(|url| url.to_string().starts_with("about:blank#"));
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }
    unsafe impl NSWindowDelegate for RushHtmlDelegate {
        #[unsafe(method(windowWillClose:))]
        fn closed(&self, notification: &NSNotification) {
            if let Some(window) = notification
                .object()
                .and_then(|obj| obj.downcast::<NSWindow>().ok())
            {
                window.setContentView(None);
            }
        }
    }
);

// GPUI's Close Window action targets GPUI windows. Handle the native preview here.
define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    struct RushHtmlWindow;

    impl RushHtmlWindow {
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, event: &NSEvent) -> bool {
            let modifiers = event.modifierFlags() & NSEventModifierFlags::DeviceIndependentFlagsMask;
            if modifiers == NSEventModifierFlags::Command
                && event.charactersIgnoringModifiers().is_some_and(|key| key.to_string() == "w") {
                self.performClose(None);
                true
            } else {
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }
        }
    }
);

pub(super) struct Preview {
    window: Retained<NSWindow>,
    // Both native delegate properties are weak.
    _delegate: Retained<RushHtmlDelegate>,
}

impl Preview {
    fn open(mtm: MainThreadMarker, title: &str, html: &str, rules: &WKContentRuleList) -> Self {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(960., 680.));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::Miniaturizable;
        let window: Retained<RushHtmlWindow> = unsafe {
            msg_send![RushHtmlWindow::alloc(mtm), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        let window = window.into_super();
        let delegate: Retained<RushHtmlDelegate> = unsafe {
            let obj = RushHtmlDelegate::alloc(mtm).set_ivars(State {
                first: Cell::new(true),
            });
            msg_send![super(obj), init]
        };
        // Never pass a file URL, server URL, user profile or native message bridge into a page.
        let view = unsafe {
            window.setReleasedWhenClosed(false);
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            config.userContentController().addContentRuleList(rules);
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config)
        };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.setContentView(Some(&view));
        window.setTitle(&NSString::from_str(title));
        window.center();
        let page = format!(
            r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'">{html}"#
        );
        unsafe {
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.loadHTMLString_baseURL(&NSString::from_str(&page), None);
        }
        window.makeKeyAndOrderFront(None);
        Self {
            window,
            _delegate: delegate,
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.window.setDelegate(None);
        self.window.setContentView(None);
        self.window.close();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_only_for_html_files() {
        assert!(super::supports("folder/index.HTML"));
        assert!(super::supports("Page.Htm"));
        assert!(!super::supports("index.html.md"));
        assert!(!super::supports("page.html/script.js"));
    }
}
