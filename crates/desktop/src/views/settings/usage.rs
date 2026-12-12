use chrono::{DateTime, Local};
use gpui::{
    AnyElement, App, Context, Hsla, IntoElement, ParentElement, Styled, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, v_flex};

use crate::brand_logos::render_provider_logo;
use crate::models::{QuotaCredits, QuotaWindow, SubscriptionMetrics};
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};

use super::components::{
    DotTone, neutral_chip, pill_badge, settings_group, settings_row, status_line,
    using_credits_pill,
};
use super::{SettingsView, count_noun};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaTone {
    Normal,
    Attention,
    Danger,
}

impl QuotaTone {
    pub fn color(self, rush: &RushTheme) -> Hsla {
        match self {
            Self::Normal => rush.accent,
            Self::Attention => rush.attention_fill,
            Self::Danger => rush.danger,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditSummary {
    pub label: &'static str,
    pub value: String,
    pub available: bool,
}

pub fn is_using_credits_active(subscription: &SubscriptionMetrics) -> bool {
    subscription.is_using_credits()
}

pub fn quota_window_label(label: &str) -> String {
    match label {
        "5-hour" => "Current session".to_owned(),
        "7-day" => "Weekly".to_owned(),
        "Codex 7-day" => "Weekly usage".to_owned(),
        other => other.to_owned(),
    }
}

pub fn format_remaining_percent(remaining: f64) -> String {
    let clamped = if remaining.is_finite() {
        remaining.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let rounded = (clamped * 10.0).round() / 10.0;
    if (rounded.fract()).abs() < f64::EPSILON {
        format!("{rounded:.0}%")
    } else {
        format!("{rounded:.1}%")
    }
}

/// Determines the semantic color for a quota bar:
/// - `Attention` (`attention_fill` amber) when `Using credits` is active and the window is weekly or exhausted.
/// - `Danger` (`danger` red) when exhausted (or below 15% remaining) without credits.
/// - `Normal` (`accent` blue) otherwise.
pub fn quota_bar_tone(window: &QuotaWindow, using_credits: bool) -> QuotaTone {
    let remaining = window.remaining_percent().unwrap_or(0.0);
    if using_credits && (window.is_weekly() || remaining <= 0.0) {
        return QuotaTone::Attention;
    }
    if remaining <= 0.0 || (!using_credits && remaining < 15.0) {
        return QuotaTone::Danger;
    }
    QuotaTone::Normal
}

fn format_credit_amount(balance: f64, unit: Option<&str>) -> String {
    if unit == Some("usd") {
        format!("${balance:.2}")
    } else if balance.fract().abs() < 0.005 {
        format_with_commas(&format!("{balance:.0}"))
    } else {
        format_with_commas(&format!("{balance:.2}"))
    }
}

pub(crate) fn remaining_credit_label(credits: &QuotaCredits) -> Option<String> {
    if credits.unlimited {
        return Some("Unlimited".to_owned());
    }
    let balance = credits.balance.filter(|v| v.is_finite())?;
    let amount = format_credit_amount(balance, credits.unit.as_deref());
    Some(format!("{amount} left"))
}

pub fn format_credits_summary(credits: Option<&QuotaCredits>) -> CreditSummary {
    let Some(credits) = credits else {
        return CreditSummary {
            label: "Credits",
            value: "Unavailable".to_owned(),
            available: false,
        };
    };
    if credits.unlimited {
        return CreditSummary {
            label: "Credits",
            value: "Unlimited".to_owned(),
            available: true,
        };
    }
    if credits.unit.as_deref() == Some("usd") {
        let used = credits.used.filter(|v| v.is_finite());
        let limit = credits.limit.filter(|v| v.is_finite());
        let balance = credits.balance.filter(|v| v.is_finite());
        if let (Some(used), Some(limit)) = (used, limit) {
            return CreditSummary {
                label: "Extra usage",
                value: format!("${used:.2} / ${limit:.2}"),
                available: credits.has_available_credits(),
            };
        }
        if let Some(balance) = balance {
            return CreditSummary {
                label: "Credits",
                value: format_credit_amount(balance, credits.unit.as_deref()),
                available: balance > 0.0,
            };
        }
        if let Some(used) = used {
            return CreditSummary {
                label: "Extra usage",
                value: format!("${used:.2} used"),
                available: credits.has_available_credits(),
            };
        }
    }
    if let Some(balance) = credits.balance.filter(|v| v.is_finite()) {
        let amount = format_credit_amount(balance, credits.unit.as_deref());
        return CreditSummary {
            label: "Credits",
            value: format!("{amount} credits"),
            available: balance > 0.0,
        };
    }
    if credits.has_credits {
        return CreditSummary {
            label: "Credits",
            value: "Available".to_owned(),
            available: true,
        };
    }
    CreditSummary {
        label: "Credits",
        value: "Unavailable".to_owned(),
        available: false,
    }
}

fn format_with_commas(num_str: &str) -> String {
    let (int_part, frac_part) = match num_str.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (num_str, None),
    };
    let mut out = String::with_capacity(num_str.len() + 4);
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 && ch != '-' {
            out.push(',');
        }
        out.push(ch);
    }
    let formatted_int: String = out.chars().rev().collect();
    match frac_part {
        Some(f) => format!("{formatted_int}.{f}"),
        None => formatted_int,
    }
}

pub fn format_reset_timestamp(resets_at: Option<&str>) -> Option<String> {
    format_reset_relative(resets_at, Local::now())
}

/// When a quota resets, as short as it can be read: the time alone today, the weekday and
/// time within the week, else the date ("Resets 20:02", "Resets Tue 15:04", "Resets Dec 8").
pub fn format_reset_relative(resets_at: Option<&str>, now: DateTime<Local>) -> Option<String> {
    let raw = resets_at?.trim();
    if raw.is_empty() {
        return None;
    }
    let Ok(dt) = DateTime::parse_from_rfc3339(raw) else {
        return Some(format!("Resets {raw}"));
    };
    let local = dt.with_timezone(&Local);
    let days = (local.date_naive() - now.date_naive()).num_days();
    let when = match days {
        0 => local.format("%H:%M").to_string(),
        1..=6 => local.format("%a %H:%M").to_string(),
        _ => local.format("%b %-d").to_string(),
    };
    Some(format!("Resets {when}"))
}

/// Remaining share as a whole percent for compact surfaces; never rounds a sliver to 0% or a
/// used window to 100%.
pub fn format_remaining_whole(remaining: f64) -> String {
    let clamped = if remaining.is_finite() {
        remaining.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let whole = clamped.round();
    let whole = if clamped > 0.0 && whole == 0.0 {
        1.0
    } else if clamped < 100.0 && whole == 100.0 {
        99.0
    } else {
        whole
    };
    format!("{whole:.0}%")
}

/// Quota windows sharing one model family, in report order. `name` is `None` for providers
/// whose windows are not split by family.
#[derive(Debug, PartialEq)]
pub struct QuotaGroup<'a> {
    pub name: Option<&'a str>,
    /// Each window with its own label, the family prefix removed.
    pub windows: Vec<(String, &'a QuotaWindow)>,
}

/// Groups windows whose label reads "<family> · <period>" (Antigravity) under the family, so
/// the family is said once instead of on every row.
pub fn group_quota_windows(windows: &[QuotaWindow]) -> Vec<QuotaGroup<'_>> {
    let mut groups: Vec<QuotaGroup<'_>> = Vec::new();
    for window in windows {
        let (name, period) = match window.label.split_once(" · ") {
            Some((family, period)) => (Some(family.trim()), period.trim()),
            None => (None, window.label.as_str()),
        };
        let entry = (quota_window_label(period), window);
        match groups.last_mut() {
            Some(group) if group.name == name => group.windows.push(entry),
            _ => groups.push(QuotaGroup {
                name,
                windows: vec![entry],
            }),
        }
    }
    groups
}

/// Renders the `Subscriptions` card embedded at the top of Settings -> Providers,
/// matching the Web UI's unified Providers + Quota Bars + Credits layout.
pub(crate) fn render_subscriptions_card(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let app_state = view.app_state.read(cx);
    let subscriptions = app_state.subscriptions.clone();

    if subscriptions.is_empty() {
        return settings_group(
            Some("Subscriptions"),
            None,
            Some(if app_state.server_is_remote() {
                "Sign in to a provider on this server to see its subscription usage."
            } else {
                "Connect ChatGPT or Claude in Providers, or sign in to a supported CLI on this computer, to see subscription usage."
            }),
            [settings_row(
                "No subscription usage yet.",
                None,
                None,
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element()],
            rush,
        );
    }

    let trailing = div()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(format!(
            "{} connected",
            count_noun(
                subscriptions
                    .iter()
                    .filter(|s| s.status != "disconnected")
                    .count(),
                "plan",
                "plans"
            )
        ))
        .into_any_element();

    let rows: Vec<AnyElement> = subscriptions
        .iter()
        .enumerate()
        .map(|(idx, sub)| render_subscription_block(idx, sub, rush, cx))
        .collect();

    settings_group(Some("Subscriptions"), Some(trailing), None, rows, rush)
}

pub(super) fn awaiting_usage(sub: &SubscriptionMetrics) -> bool {
    sub.status == "unavailable"
        && sub.observed_at.is_none()
        && sub
            .error
            .as_deref()
            .is_none_or(|error| error.trim().is_empty())
}

fn render_subscription_block(
    _idx: usize,
    sub: &SubscriptionMetrics,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    let using_credits = is_using_credits_active(sub);
    let credit_summary = format_credits_summary(sub.credits.as_ref());
    let credit_pct = sub
        .credits
        .as_ref()
        .and_then(QuotaCredits::remaining_percent);

    let brand_logo = render_provider_logo(&sub.provider, 20.0, cx);

    // Only states that need attention get a marker; a healthy plan shows none.
    let status_el: Option<AnyElement> = if using_credits {
        Some(using_credits_pill(rush))
    } else if sub.status == "available" {
        None
    } else if awaiting_usage(sub) {
        Some(neutral_chip("Waiting for usage", false, rush))
    } else if sub.status == "disconnected" {
        Some(neutral_chip("Sign in required", false, rush))
    } else if sub.status == "stale" {
        Some(neutral_chip("Out of date", false, rush))
    } else {
        Some(pill_badge(
            "Usage unavailable",
            rush.danger,
            Some(rush.danger),
        ))
    };

    let card = v_flex().w_full().py_3().gap_2().child(
        h_flex()
            .w_full()
            .h(px(20.0))
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .when_some(brand_logo, |this, logo| this.child(logo))
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.text)
                            .child(sub.profile_name.clone()),
                    ),
            )
            .when_some(status_el, |this, el| this.child(el)),
    );

    // Everything under the name starts where the name does.
    let mut body = v_flex().w_full().pl(px(QUOTA_INDENT)).gap_1();

    if let Some(err) = sub.error.as_ref().filter(|e| !e.trim().is_empty()) {
        body = body.child(status_line(
            DotTone::Bad,
            "Usage check reported an error",
            Some(err.as_str()),
            false,
            rush,
        ));
    }

    for (gix, group) in group_quota_windows(&sub.windows).into_iter().enumerate() {
        if let Some(name) = group.name {
            body = body.child(
                div()
                    .when(gix > 0, |this| this.pt_1())
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text_subtle)
                    .child(name.to_owned()),
            );
        }
        for (label, window) in group.windows {
            body = body.child(settings_quota_row(label, window, using_credits, rush));
        }
    }

    // Credits / Extra usage: the same columns as a quota window, its bar only while it is
    // being spent.
    if sub.credits.is_some() {
        let credit_value_color = if using_credits {
            rush.attention
        } else if credit_summary.available {
            rush.text
        } else {
            rush.text_subtle
        };
        let bar = credit_pct
            .filter(|_| using_credits)
            .map(|pct| quota_bar(pct as f32 / 100.0, rush.attention_fill, rush));
        body = body.child(quota_line(
            div()
                .text_color(if using_credits {
                    rush.attention
                } else {
                    rush.text_muted
                })
                .child(credit_summary.label),
            bar,
            div()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(credit_value_color)
                .child(credit_summary.value),
        ));
    }

    card.child(body).into_any_element()
}

/// Where a quota window's bar starts: past the provider logo and its gap.
const QUOTA_INDENT: f32 = 28.0;
/// Width of a quota window's name.
const QUOTA_LABEL_WIDTH: f32 = 112.0;
/// Width of the reset time and share at the end of a quota line, so every bar ends at the same x.
const QUOTA_VALUE_WIDTH: f32 = 168.0;

/// One quota line: the name, a bar (or room for one), then the values right-aligned. Every line
/// shares these columns, so bars and numbers line up down the card.
fn quota_line(label: gpui::Div, bar: Option<AnyElement>, value: gpui::Div) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(22.0))
        .items_center()
        .gap_3()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .child(label.w(px(QUOTA_LABEL_WIDTH)).flex_shrink_0().truncate())
        .child(div().flex_1().min_w_0().children(bar))
        .child(
            value
                .w(px(QUOTA_VALUE_WIDTH))
                .flex_shrink_0()
                .flex()
                .justify_end(),
        )
        .into_any_element()
}

/// A 4px track with `fill` of it in `color`.
fn quota_bar(fill: f32, color: Hsla, rush: &RushTheme) -> AnyElement {
    div()
        .w_full()
        .h(px(4.0))
        .rounded(RADIUS_PILL)
        .bg(rush.fill)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fill.clamp(0.0, 1.0)))
                .rounded(RADIUS_PILL)
                .bg(color),
        )
        .into_any_element()
}

/// One quota window in Settings on a single line: its name, its bar, then when it resets and
/// the share left.
fn settings_quota_row(
    label: String,
    window: &QuotaWindow,
    using_credits: bool,
    rush: &RushTheme,
) -> AnyElement {
    let remaining = window.remaining_percent().unwrap_or(0.0);
    let tone = quota_bar_tone(window, using_credits);
    let pct_label = format_remaining_percent(remaining);
    let reset_text = format_reset_timestamp(window.resets_at.as_deref());

    let value_color = match tone {
        QuotaTone::Attention => rush.attention,
        QuotaTone::Danger => rush.danger,
        QuotaTone::Normal => rush.text,
    };

    quota_line(
        div().text_color(rush.text_muted).child(label),
        Some(quota_bar(
            (remaining as f32 / 100.0).clamp(0.0, 1.0),
            tone.color(rush),
            rush,
        )),
        h_flex()
            .gap_2()
            .when_some(reset_text, |this, reset| {
                this.child(div().truncate().text_color(rush.text_subtle).child(reset))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(value_color)
                    .child(format!("{pct_label} left")),
            ),
    )
}
