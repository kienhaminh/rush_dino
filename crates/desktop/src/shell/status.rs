use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, Sizable, h_flex, spinner::Spinner, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::state_transfer::HandOverState;
use crate::state::{AppState, ServerStatus};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme, RADIUS_LG, TYPE_MICRO, TYPE_SECONDARY, action_icon, icon_button_xs,
    secondary_button,
};

use super::sidebar_state::{APP_SIDEBAR_WIDTH, SIDEBAR_INSET};

/// Most lines an error's reason takes in the card before it ends in "…"; the whole message stays
/// one hover away.
const ERROR_DETAIL_LINES: usize = 4;

/// Width of the floating status card: it fits over the bottom of the app sidebar, inset like
/// the footer under it on both sides, so it never covers the composer or the traffic lights.
fn status_card_width() -> gpui::Pixels {
    APP_SIDEBAR_WIDTH - SIDEBAR_INSET * 2.0
}
/// The app sidebar's footer height, which the card stays above.
const FOOTER_CLEARANCE: gpui::Pixels = px(44.0);

/// A floating status card at the bottom-left of the window, above the app sidebar's footer, when action
/// or patience is needed; `None` when connected and healthy. The status colour always pairs
/// with an icon; the raw error stays one hover away.
pub fn render_status_banner(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);

    // Settings already shows this failure with inline recovery controls.
    if state.active_section == crate::state::NavSection::Settings
        && state.active_settings_section == crate::state::SettingsSectionKind::Server
        && matches!(
            state.server_status,
            ServerStatus::Error(_) | ServerStatus::Stopped
        )
    {
        return None;
    }

    enum BannerKind<'a> {
        Starting,
        Error(&'a str),
        Stopped,
        FeedReconnecting(&'a str),
        ApiError(&'a str),
        /// Chat attachments still going up to a server elsewhere.
        Sending,
        /// This server's outside work stopped for a move: done (to the named server) or not.
        HandedOver(Option<&'a str>),
    }

    /// What the card's button does.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum CardAction {
        Reconnect,
        Refresh,
        Resume,
    }

    let kind = match &state.server_status {
        ServerStatus::Unconfigured => return None,
        ServerStatus::Starting => BannerKind::Starting,
        ServerStatus::Error(err) => BannerKind::Error(err.as_str()),
        ServerStatus::Stopped => BannerKind::Stopped,
        ServerStatus::Ready(_) => {
            if let Some(feed_err) = state.feed_error.as_deref() {
                BannerKind::FeedReconnecting(feed_err)
            } else if let Some(err) = state.last_error.as_deref() {
                BannerKind::ApiError(err)
            } else if state.sending_files > 0 || state.attachments_queued {
                BannerKind::Sending
            } else {
                let hand_over = state.hand_over.as_ref()?;
                BannerKind::HandedOver(match hand_over.state {
                    HandOverState::Moved => {
                        Some(hand_over.target.as_deref().unwrap_or("another server"))
                    }
                    HandOverState::Paused => None,
                })
            }
        }
    };

    let guidance = match kind {
        BannerKind::Error(_) | BannerKind::FeedReconnecting(_) | BannerKind::Stopped
            if state
                .active_server
                .as_ref()
                .and_then(|s| s.api_url.as_deref())
                .is_some_and(crate::client::discovery::is_tailnet_url) =>
        {
            Some("Check Tailscale on both devices and make sure RushDino is running.")
        }
        BannerKind::Error(_) | BannerKind::FeedReconnecting(_) => {
            Some("Check your connection and make sure the server is running.")
        }
        BannerKind::Stopped => Some("Reconnect or choose another server."),
        _ => None,
    };
    let is_starting = matches!(kind, BannerKind::Starting | BannerKind::Sending);
    let is_api_error = matches!(kind, BannerKind::ApiError(_));
    let is_note = matches!(kind, BannerKind::HandedOver(_));
    let (tone, label, raw, action): (_, String, _, Option<(&str, CardAction)>) = match kind {
        BannerKind::Starting => (
            rush.icon,
            if state.attachments_queued {
                "Connecting · attachments saved…"
            } else {
                "Connecting to the server…"
            }
            .into(),
            None,
            None,
        ),
        BannerKind::Error(err) => (
            rush.danger,
            if state.attachments_queued {
                "Can't reach the server · attachments saved"
            } else {
                "Can't reach the server"
            }
            .into(),
            Some(err),
            Some((crate::theme::TRY_AGAIN, CardAction::Reconnect)),
        ),
        BannerKind::Stopped => (
            rush.attention,
            "Server stopped".into(),
            None,
            Some(("Reconnect", CardAction::Reconnect)),
        ),
        BannerKind::FeedReconnecting(err) => (
            rush.attention,
            "Live updates paused".into(),
            Some(err),
            Some((crate::theme::TRY_AGAIN, CardAction::Reconnect)),
        ),
        BannerKind::ApiError(err) => (
            rush.attention,
            if state.attachments_queued {
                "Attachments saved · retrying"
            } else {
                "Something didn't load"
            }
            .into(),
            Some(err),
            Some((crate::theme::TRY_AGAIN, CardAction::Refresh)),
        ),
        BannerKind::Sending => (
            rush.icon,
            "Sending attachments to the server…".into(),
            None,
            None,
        ),
        BannerKind::HandedOver(target) => (
            rush.icon,
            match target {
                Some(target) => format!("Work moved to {target}"),
                None => "A move from here didn't finish".to_owned(),
            },
            Some("Telegram, routines and scheduled Dreaming are off here."),
            Some(("Resume here", CardAction::Resume)),
        ),
    };
    let detail = raw.map(status_detail).filter(|d| !d.is_empty());
    let raw = raw.map(str::to_owned);

    let title = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(if is_starting {
            Spinner::new().small().color(tone).into_any_element()
        } else if is_note {
            Icon::new(IconName::Info)
                .size(crate::theme::ICON_MD)
                .text_color(tone)
                .into_any_element()
        } else {
            Icon::new(IconName::TriangleAlert)
                .size(crate::theme::ICON_MD)
                .text_color(tone)
                .into_any_element()
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(guidance.is_none(), |this| this.truncate())
                .type_size(TYPE_SECONDARY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(label),
        )
        .when(is_api_error, |this| {
            let state = app_state.clone();
            // Dense, so the title line stays as tall as its text and the card's top inset
            // matches its sides.
            this.child(
                icon_button_xs("status-banner-dismiss")
                    .icon(KitIcon::X)
                    .tooltip("Dismiss error")
                    .accessibility_label("Dismiss error")
                    .on_click(move |_, _, cx| state.update(cx, |s, cx| s.clear_last_error(cx))),
            )
        });

    let mut card = v_flex()
        .w(status_card_width())
        .gap_1p5()
        .p_3()
        .rounded(RADIUS_LG)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
        .child(title)
        .when_some(detail, |this, detail| {
            this.child(
                div()
                    .id("status-banner-detail")
                    .pl(px(22.0))
                    // A note reads in full; an error wraps up to ERROR_DETAIL_LINES lines, and
                    // its raw text shows on hover.
                    .when(!is_note, |this| {
                        this.line_clamp(ERROR_DETAIL_LINES).text_ellipsis()
                    })
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(detail)
                    .when_some(raw.filter(|_| !is_note), |this, raw| {
                        this.tooltip(move |window, cx| Tooltip::new(raw.clone()).build(window, cx))
                    }),
            )
        })
        .when_some(guidance, |this, hint| {
            this.child(
                div()
                    .pl(px(22.0))
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(hint),
            )
        });

    if let Some((action_label, card_action)) = action {
        let resuming = state.resuming_hand_over;
        let state_for_retry = app_state.clone();
        let state_for_switch = app_state.clone();
        card = card.child(
            h_flex()
                .pl(px(22.0))
                .pt_1()
                .gap_1p5()
                .child(
                    secondary_button("status-banner-retry")
                        .label(action_label)
                        .loading(card_action == CardAction::Resume && resuming)
                        .on_click(move |_, _, cx| {
                            state_for_retry.update(cx, |s, cx| match card_action {
                                CardAction::Refresh => {
                                    s.clear_last_error(cx);
                                    s.refresh_all(cx);
                                }
                                CardAction::Reconnect => s.retry_connect(cx),
                                CardAction::Resume => s.resume_hand_over(cx),
                            });
                        }),
                )
                .when(guidance.is_some(), |this| {
                    this.child(
                        secondary_button("status-banner-switch-server")
                            .label("Switch server")
                            .on_click(move |_, _, cx| {
                                state_for_switch.update(cx, |s, cx| s.open_server_connect(cx))
                            }),
                    )
                }),
        );
    }

    // With the sidebar showing the card clears its footer; hidden, it sits at the corner.
    let footer_room =
        if state.sidebar.visible() && !matches!(state.server_status, ServerStatus::Unconfigured) {
            FOOTER_CLEARANCE
        } else {
            px(0.0)
        };
    Some(
        div()
            .absolute()
            .left(SIDEBAR_INSET)
            .bottom(SIDEBAR_INSET + footer_room)
            .child(card)
            .into_any_element(),
    )
}

/// One calm line for a status error: an unreachable address becomes "No response from
/// host:port"; anything else reads as [`plain_reason`](crate::theme::plain_reason) says it.
/// The raw text stays in the tooltip.
pub(crate) fn status_detail(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Some(start) = raw.find("http://").or_else(|| raw.find("https://")) {
        let rest = &raw[start..];
        let after_scheme = rest.split_once("://").map_or(rest, |(_, r)| r);
        let host: String = after_scheme
            .chars()
            .take_while(|c| !matches!(c, '/' | ')' | ' ' | '?'))
            .collect();
        if !host.is_empty() && raw.to_ascii_lowercase().contains("error sending request") {
            return format!("No response from {host}");
        }
    }
    crate::theme::plain_reason(raw)
}

#[cfg(test)]
mod tests {
    use super::{SIDEBAR_INSET, status_card_width, status_detail};
    use crate::shell::APP_SIDEBAR_WIDTH;

    #[test]
    fn the_status_card_sits_over_the_sidebar_with_even_sides() {
        // Left inset, card, right inset: the sidebar's width, like the footer under it.
        assert_eq!(
            SIDEBAR_INSET + status_card_width() + SIDEBAR_INSET,
            APP_SIDEBAR_WIDTH
        );
    }

    #[test]
    fn a_server_error_kind_stays_out_of_the_card() {
        assert_eq!(
            status_detail("provider error: Connect your ChatGPT or Claude subscription."),
            "Connect your ChatGPT or Claude subscription."
        );
    }

    #[test]
    fn an_unreachable_server_reads_as_no_response_from_its_address() {
        assert_eq!(
            status_detail("error sending request for url (http://127.0.0.1:55203/healthz)"),
            "No response from 127.0.0.1:55203"
        );
    }

    #[test]
    fn other_errors_keep_their_first_line() {
        assert_eq!(
            status_detail("  stream closed\nat line 2 "),
            "stream closed"
        );
        assert_eq!(status_detail(""), "");
    }
}
