use gpui::{AnyElement, App, Entity, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder as _};
use gpui_component::{
    Icon, IconName, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    spinner::Spinner,
};

use crate::state::{AppState, ServerStatus};
use crate::theme::{ActiveRushTheme, RADIUS_MD, TYPE_MICRO, TYPE_SECONDARY};

/// Renders an inline server/feed status banner at the top of the work canvas when action or
/// patience is needed, or `None` when connected and healthy.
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

    let (bg, fg, border_color, label, detail, retry_label, is_api_error) = match kind {
        BannerKind::Starting => (
            rush.item,
            rush.text_muted,
            rush.hair,
            "Starting RushDino server…",
            None,
            None,
            false,
        ),
        BannerKind::Error(err) => (
            rush.danger_surface,
            rush.danger,
            rush.danger.alpha(0.25),
            "Server connection failed",
            Some(err.to_owned()),
            Some("Retry"),
            false,
        ),
        BannerKind::Stopped => (
            rush.attention_surface,
            rush.attention,
            rush.attention.alpha(0.25),
            "Server stopped",
            None,
            Some("Reconnect"),
            false,
        ),
        BannerKind::FeedReconnecting(err) => (
            rush.attention_surface,
            rush.attention,
            rush.attention.alpha(0.25),
            "Conversation feed disconnected",
            Some(err.to_owned()),
            Some("Retry"),
            false,
        ),
        BannerKind::ApiError(err) => (
            rush.attention_surface,
            rush.attention,
            rush.attention.alpha(0.25),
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
        .px_3()
        .py_2()
        .rounded(RADIUS_MD)
        .bg(bg)
        .border_1()
        .border_color(border_color)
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
        let retry_style = ButtonCustomVariant::new(cx)
            .color(rush.surface)
            .foreground(rush.text)
            .hover(rush.fill)
            .active(rush.selection);
        let state_for_dismiss = app_state.clone();
        row = row.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("status-banner-retry")
                        .custom(retry_style)
                        .small()
                        .icon(IconName::RefreshCw)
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
                    let dismiss_style = ButtonCustomVariant::new(cx)
                        .color(rush.surface)
                        .foreground(rush.text_muted)
                        .hover(rush.fill)
                        .active(rush.selection);
                    this.child(
                        Button::new("status-banner-dismiss")
                            .custom(dismiss_style)
                            .small()
                            .icon(IconName::Close)
                            .on_click(move |_, _, cx| {
                                state_for_dismiss.update(cx, |s, cx| s.clear_last_error(cx));
                            }),
                    )
                }),
        );
    }

    Some(div().w_full().px_3().pt_3().child(row).into_any_element())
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
