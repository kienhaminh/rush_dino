use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{Icon, IconName, Sizable, h_flex, spinner::Spinner};

use crate::state::{AppState, ServerStatus};
use crate::theme::{ActiveRushTheme, TYPE_MICRO, TYPE_SECONDARY, icon_button, secondary_button};

/// Renders an inline, borderless status line at the top of the work canvas when action or
/// patience is needed, or `None` when connected and healthy. The status colour always pairs
/// with an icon and a label; a `hair` divider separates it from the view below.
pub fn render_status_banner(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);

    enum BannerKind<'a> {
        Starting,
        Error(&'a str),
        Stopped,
        FeedReconnecting(&'a str),
        ApiError(&'a str),
    }

    let kind = match &state.server_status {
        ServerStatus::Unconfigured => return None,
        ServerStatus::Starting => BannerKind::Starting,
        ServerStatus::Error(err) => BannerKind::Error(err.as_str()),
        ServerStatus::Stopped => BannerKind::Stopped,
        ServerStatus::Ready(_) => {
            if let Some(feed_err) = state.feed_error.as_deref() {
                BannerKind::FeedReconnecting(feed_err)
            } else {
                BannerKind::ApiError(state.last_error.as_deref()?)
            }
        }
    };

    let can_switch_server = matches!(kind, BannerKind::Error(_) | BannerKind::Stopped);
    let (fg, label, detail, retry_label, is_api_error) = match kind {
        BannerKind::Starting => (
            rush.text_muted,
            "Connecting to RushDino server…",
            None,
            None,
            false,
        ),
        BannerKind::Error(err) => (
            rush.danger,
            "Server connection failed",
            Some(err.to_owned()),
            Some("Retry"),
            false,
        ),
        BannerKind::Stopped => (
            rush.attention,
            "Server stopped",
            None,
            Some("Reconnect"),
            false,
        ),
        BannerKind::FeedReconnecting(err) => (
            rush.attention,
            "Conversation feed disconnected",
            Some(err.to_owned()),
            Some("Retry"),
            false,
        ),
        BannerKind::ApiError(err) => (
            rush.attention,
            "Request error",
            Some(err.to_owned()),
            Some("Refresh"),
            true,
        ),
    };

    let is_starting = matches!(kind, BannerKind::Starting);
    let state_for_retry = app_state.clone();

    let mut row = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .min_h(px(40.0))
        .px_4()
        .py_1p5()
        .bg(rush.canvas)
        .border_b_1()
        .border_color(rush.hair)
        .text_color(fg)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(if is_starting {
                    Spinner::new().small().color(fg).into_any_element()
                } else {
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .text_color(fg)
                        .into_any_element()
                })
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .when_some_detail(detail, rush.text_muted),
        );

    if let Some(action_label) = retry_label {
        let state_for_dismiss = app_state.clone();
        let state_for_switch = app_state.clone();
        row = row.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .when(can_switch_server, |this| {
                    this.child(
                        secondary_button("status-banner-switch-server")
                            .label("Switch server")
                            .on_click(move |_, _, cx| {
                                state_for_switch.update(cx, |s, cx| s.open_server_connect(cx));
                            }),
                    )
                })
                .child(
                    secondary_button("status-banner-retry")
                        .label(action_label)
                        .on_click(move |_, _, cx| {
                            state_for_retry.update(cx, |s, cx| {
                                if is_api_error {
                                    s.clear_last_error(cx);
                                    s.refresh_all(cx);
                                } else {
                                    s.retry_connect(cx);
                                }
                            });
                        }),
                )
                .when(is_api_error, |this| {
                    this.child(
                        icon_button("status-banner-dismiss")
                            .icon(IconName::Close)
                            .tooltip("Dismiss")
                            .on_click(move |_, _, cx| {
                                state_for_dismiss.update(cx, |s, cx| s.clear_last_error(cx));
                            }),
                    )
                }),
        );
    }

    Some(row.into_any_element())
}

trait DetailExt: Sized {
    fn when_some_detail(self, detail: Option<String>, color: gpui::Hsla) -> Self;
}

impl DetailExt for gpui::Div {
    fn when_some_detail(self, detail: Option<String>, color: gpui::Hsla) -> Self {
        match detail {
            Some(text) if !text.trim().is_empty() => self.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TYPE_MICRO)
                    .text_color(color)
                    .child(text),
            ),
            _ => self,
        }
    }
}
