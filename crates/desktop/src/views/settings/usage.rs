use chrono::{DateTime, Local};
use gpui::{
    AnyElement, App, Context, Hsla, IntoElement, ParentElement, Styled, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{Icon, IconName, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::brand_logos::render_provider_logo;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{QuotaCredits, QuotaWindow, SubscriptionMetrics};
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};

use super::SettingsView;
use super::components::{
    DotTone, neutral_chip, pill_badge, settings_group, soft_button, status_line,
    using_credits_pill,
};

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
                value: format!("${balance:.2}"),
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
        let formatted = if (balance.fract()).abs() < 0.005 {
            format!("{} credits", format_with_commas(&format!("{balance:.0}")))
        } else {
            format!("{} credits", format_with_commas(&format!("{balance:.2}")))
        };
        return CreditSummary {
            label: "Credits",
            value: formatted,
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
    let raw = resets_at?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        let local = dt.with_timezone(&Local);
        return Some(format!("Resets {}", local.format("%b %d, %H:%M")));
    }
    Some(format!("Resets {raw}"))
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
    let any_using_credits = subscriptions.iter().any(is_using_credits_active);

    let refresh_btn = soft_button("settings-usage-refresh", cx, rush)
        .icon(IconName::RefreshCw)
        .label("Refresh quota")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.refresh_usage(cx));
        }));

    if subscriptions.is_empty() {
        return settings_group(
            Some("Subscriptions"),
            None,
            Some("Connect a ChatGPT / Codex or Claude subscription profile to view five-hour and weekly quota bars."),
            [settings_row_empty_subscriptions(refresh_btn.into_any_element(), rush)],
            rush,
        );
    }

    let mut rows: Vec<AnyElement> = vec![
        h_flex()
            .w_full()
            .py_2()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("{} connected plan(s)", subscriptions.len())),
            )
            .child(refresh_btn)
            .into_any_element(),
    ];

    for (idx, sub) in subscriptions.iter().enumerate() {
        rows.push(
            div()
                .border_t_1()
                .border_color(rush.hair)
                .child(render_subscription_block(idx, sub, rush, cx))
                .into_any_element(),
        );
    }

    let header_badge = if any_using_credits {
        Some(using_credits_pill(rush))
    } else {
        None
    };

    settings_group(Some("Subscriptions"), header_badge, None, rows, rush)
}

fn settings_row_empty_subscriptions(action: AnyElement, rush: &RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .py_3()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child("No active subscription usage data yet."),
        )
        .child(action)
        .into_any_element()
}

fn render_subscription_block(
    _idx: usize,
    sub: &SubscriptionMetrics,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    let using_credits = is_using_credits_active(sub);
    let credit_summary = format_credits_summary(sub.credits.as_ref());
    let credit_pct = sub.credits.as_ref().and_then(QuotaCredits::remaining_percent);

    let check_icon = if using_credits {
        Icon::new(KitIcon::CircleCheck)
            .size(px(15.0))
            .text_color(rush.attention)
    } else if sub.is_available_or_stale() {
        Icon::new(KitIcon::CircleCheck)
            .size(px(15.0))
            .text_color(rush.success_fill)
    } else {
        Icon::new(KitIcon::CircleCheck)
            .size(px(15.0))
            .text_color(rush.danger)
    };
    let brand_logo = render_provider_logo(&sub.provider, 20.0, cx);

    let status_el = if using_credits {
        using_credits_pill(rush)
    } else if sub.status == "available" {
        pill_badge(
            "Active",
            rush.success,
            rush.success_surface,
            Some(rush.success_fill),
        )
    } else if sub.status == "stale" {
        neutral_chip("Out of date", false, rush)
    } else {
        pill_badge(
            "Unavailable",
            rush.danger,
            rush.danger_surface,
            Some(rush.danger),
        )
    };

    let mut card = v_flex()
        .w_full()
        .py_3()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .when_some(brand_logo, |this, logo| this.child(logo))
                        .child(
                            div()
                                .text_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(sub.profile_name.clone()),
                        )
                        .child(check_icon)
                        .when_some(sub.plan_type.as_ref(), |this, plan| {
                            this.child(neutral_chip(plan.clone(), false, rush))
                        }),
                )
                .child(status_el),
        );

    if let Some(err) = sub.error.as_ref().filter(|e| !e.trim().is_empty()) {
        card = card.child(status_line(
            DotTone::Bad,
            "Usage check reported an error",
            Some(err.as_str()),
            false,
            rush,
        ));
    }

    if !sub.windows.is_empty() {
        let mut windows_col = v_flex().w_full().gap_2p5().pl_6();
        for window in &sub.windows {
            let remaining = window.remaining_percent().unwrap_or(0.0);
            let tone = quota_bar_tone(window, using_credits);
            let bar_color = tone.color(rush);
            let label = quota_window_label(&window.label);
            let pct_label = format_remaining_percent(remaining);
            let reset_text = format_reset_timestamp(window.resets_at.as_deref());
            let fill_ratio = (remaining as f32 / 100.0).clamp(0.0, 1.0);

            let value_color = match tone {
                QuotaTone::Attention => rush.attention,
                QuotaTone::Danger => rush.danger,
                QuotaTone::Normal => rush.text,
            };

            windows_col = windows_col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .items_baseline()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(TYPE_MICRO)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rush.text_muted)
                                            .child(label),
                                    )
                                    .when(
                                        using_credits && (window.is_weekly() || remaining <= 0.0),
                                        |this| this.child(using_credits_pill(rush)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .when_some(reset_text, |this, reset| {
                                        this.child(
                                            div()
                                                .text_size(TYPE_MICRO)
                                                .text_color(rush.text_subtle)
                                                .child(reset),
                                        )
                                    })
                                    .child(
                                        div()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(TYPE_MICRO)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(value_color)
                                            .child(format!("{pct_label} remaining")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fill_ratio))
                                    .rounded(RADIUS_PILL)
                                    .bg(bar_color),
                            ),
                    ),
            );
        }
        card = card.child(windows_col);
    }

    // Credits / Extra usage row
    let credit_value_color = if using_credits {
        rush.attention
    } else if credit_summary.available {
        rush.text
    } else {
        rush.text_subtle
    };

    if sub.credits.is_some() {
        let credits_row = v_flex()
            .w_full()
            .pl_6()
            .pt_1()
            .gap_1p5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if using_credits {
                                        rush.attention
                                    } else {
                                        rush.text_muted
                                    })
                                    .child(credit_summary.label),
                            )
                            .when(using_credits, |this| this.child(using_credits_pill(rush))),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(TYPE_MICRO)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(credit_value_color)
                            .child(credit_summary.value),
                    ),
            )
            .when_some(
                credit_pct.filter(|_| using_credits),
                |this, pct| {
                    this.child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative((pct as f32 / 100.0).clamp(0.0, 1.0)))
                                    .rounded(RADIUS_PILL)
                                    .bg(rush.attention_fill),
                            ),
                    )
                },
            );

        card = card.child(credits_row);
    }
    card.into_any_element()
}
