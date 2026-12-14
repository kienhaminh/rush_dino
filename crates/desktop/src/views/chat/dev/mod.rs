//! Developer-mode chat views (web parity): the message trace browser and Dino's Developer
//! section (Context, Activity Monitor). Shown only with Developer mode on; rules live in
//! [`model`].

pub mod model;
mod panel;
mod trace;

#[cfg(test)]
mod dev_tests;

use std::future::Future;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Entity, Hsla, IntoElement, ParentElement as _, Styled as _, div, px,
};

use crate::client::ApiClient;
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO};

pub use panel::DevPanel;
pub use trace::open_trace;

pub const SERVER_NOT_READY: &str = "The local server is not ready yet.";

/// Fixture seam for `capture_ui`: these views normally read the server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// `{"trace": TraceDetail, "traces": TraceList, "openTrace": "id", "traceFilter": "Failures",
    /// "expand": ["context","activity"], "host": {...}, "hostError": "...", "contextError": "...",
    /// "snapshot": {...} | null, "openContext": true, "contextRaw": true}`; `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }

    /// Reads a key once (so a dialog the fixture opens is opened a single time).
    pub(super) fn take(key: &str) -> Option<Value> {
        FIXTURE.with(|f| f.borrow_mut().as_mut()?.as_object_mut()?.remove(key))
    }
}

pub(super) fn snapshot_mode() -> bool {
    #[cfg(feature = "visual-snapshot")]
    {
        snapshot::current().is_some()
    }
    #[cfg(not(feature = "visual-snapshot"))]
    {
        false
    }
}

/// Sends one read on the server runtime and hands its result back to the view; `false`
/// (and nothing sent) when the server is not ready.
pub(super) fn request<V, T, F, Fut>(
    app_state: &Entity<AppState>,
    cx: &mut Context<V>,
    fut: F,
    done: impl FnOnce(&mut V, Result<T, String>, &mut Context<V>) + 'static,
) -> bool
where
    V: 'static,
    T: Send + 'static,
    F: FnOnce(Arc<ApiClient>) -> Fut,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
{
    let state = app_state.read(cx);
    let Some(api) = state.api.clone().filter(|_| state.server_status.is_ready()) else {
        return false;
    };
    let rt = state.runtime().clone();
    let fut = fut(api);
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        let _ = tx.send(fut.await);
    });
    cx.spawn(async move |this, cx| {
        let result = rx
            .await
            .unwrap_or_else(|_| Err("The request stopped before it answered.".to_owned()));
        let _ = this.update(cx, |view, cx| done(view, result, cx));
    })
    .detach();
    true
}

pub(super) fn status_color(status: &str, rush: &RushTheme) -> Hsla {
    match status {
        "ok" => rush.success,
        "error" => rush.danger,
        "running" => rush.accent_text,
        _ => rush.text_muted,
    }
}

/// Small status pill (`ok`, `error`, `running`, or a failure class in the error tone).
pub(super) fn pill(text: impl Into<gpui::SharedString>, color: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .rounded(RADIUS_PILL)
        .bg(color.opacity(0.14))
        .type_size(TYPE_MICRO)
        .text_color(color)
        .child(text.into())
        .into_any_element()
}
