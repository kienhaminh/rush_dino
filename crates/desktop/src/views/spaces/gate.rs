//! What a Space page shows while its Space is not installed or turned off: Install / Turn on
//! and Open Spaces (docs/features/desktop-app.md, Desktop app Spaces). The button runs once and
//! shows its own error.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, h_flex, v_flex};

use crate::models::space_pages::SpaceGate;
use crate::state::AppState;
use crate::theme::{RushTheme, TYPE_HEADLINE, TYPE_SECONDARY, primary_button, secondary_button};

/// A page's words for its gate.
pub(crate) struct GateCopy {
    pub space_id: &'static str,
    /// The bundled source the Install button sends, such as `builtin:build`.
    pub source: &'static str,
    pub missing: (&'static str, &'static str, &'static str),
    pub off: (&'static str, &'static str, &'static str),
}

#[derive(Default)]
pub(crate) struct GateState {
    pub busy: bool,
    pub error: Option<String>,
}

/// A page view with a gate.
pub(crate) trait GateHost: Sized + 'static {
    fn gate_state(&mut self) -> &mut GateState;
    fn app_state(&self) -> &gpui::Entity<AppState>;
}

pub(crate) fn render_gate<V: GateHost>(
    view: &mut V,
    copy: &GateCopy,
    gate: SpaceGate,
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let installed = gate == SpaceGate::Off;
    let (title, body, action) = if installed { copy.off } else { copy.missing };
    let (space_id, source) = (copy.space_id, copy.source);
    let state = view.gate_state();
    let busy = state.busy;
    let error = state.error.clone();
    let key = |what: &str| SharedString::from(format!("{space_id}-gate-{what}"));
    v_flex()
        .relative()
        .size_full()
        .bg(rush.canvas)
        // The page's blank top drags the window; the message sits centred, clear of it.
        .child(
            crate::shell::window_drag(div().id(key("top")))
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(crate::shell::PAGE_HEADER_HEIGHT),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .child(div().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(title))
                .child(div().max_w(px(420.0)).text_center().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(body))
                .child(
                    h_flex()
                        .pt_2()
                        .gap_2()
                        .child(
                            primary_button(key("action"))
                                .label(if busy { "Working…" } else { action })
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| run_gate(this, space_id, source, installed, cx))),
                        )
                        .child(secondary_button(key("spaces")).label("Open Spaces").on_click(cx.listener(|this, _, _, cx| {
                            this.app_state().clone().update(cx, |s, cx| {
                                s.space_pages.active = None;
                                cx.notify();
                            });
                        }))),
                )
                .when_some(error, |this, err| {
                    this.child(div().max_w(px(420.0)).text_center().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
                }),
        )
        .into_any_element()
}

/// Installs `source` or turns the Space on, once; the error shows on the gate.
fn run_gate<V: GateHost>(view: &mut V, space_id: &'static str, source: &'static str, installed: bool, cx: &mut Context<V>) {
    if view.gate_state().busy {
        return;
    }
    let app_state = view.app_state().clone();
    let state = app_state.read(cx);
    let Some(api) = state.api.clone() else {
        view.gate_state().error = Some("The server is not connected yet.".to_owned());
        cx.notify();
        return;
    };
    let runtime = state.runtime().clone();
    let gate = view.gate_state();
    gate.busy = true;
    gate.error = None;
    cx.notify();
    let (tx, rx) = tokio::sync::oneshot::channel();
    runtime.spawn(async move {
        let result = if installed {
            api.toggle_space(space_id, Some(true)).await.map(|_| ())
        } else {
            api.install_space(source).await.map(|_| ())
        };
        let _ = tx.send(result);
    });
    cx.spawn(async move |this, cx| {
        let result = rx.await;
        let _ = this.update(cx, |view, cx| {
            view.gate_state().busy = false;
            match result {
                Ok(Ok(())) => app_state.update(cx, |s, cx| {
                    s.space_pages.space_turned_on();
                    s.refresh_spaces(cx);
                    s.refresh_agents(cx);
                }),
                Ok(Err(err)) => view.gate_state().error = Some(err.message),
                Err(_) => view.gate_state().error = Some("The request was dropped.".to_owned()),
            }
            cx.notify();
        });
    })
    .detach();
}
