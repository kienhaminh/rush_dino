//! The footer's quota rings: one per signed-in subscription, a thin ring of the share still
//! available with the provider's mark inside, a hover card above it with each quota window,
//! and a click that opens Settings › Usage. The ring's colour (tone), the drawing and the
//! card all live here.

use chrono::{DateTime, Local, Utc};
use gpui::{
    Anchor, AnyElement, App, Bounds, Entity, Hsla, IntoElement, ParentElement, PathBuilder, Pixels,
    SharedString, Styled, Window, canvas, div, point, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    hover_card::HoverCard,
    plot::shape::{Arc, ArcData},
    v_flex,
};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;

use crate::brand_logos::render_provider_logo;
use crate::models::{AgentSummary, QuotaWindow, SubscriptionMetrics};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
};
use crate::views::settings::usage::{
    QuotaTone, format_remaining_whole, format_reset_relative, format_reset_timestamp,
    group_quota_windows, quota_bar_tone, remaining_credit_label,
};

/// The ring's diameter; the button around it is [`QUOTA_BUTTON_SIZE`].
const QUOTA_RING_SIZE: f32 = 24.0;
const QUOTA_BUTTON_SIZE: f32 = 28.0;
/// The provider mark inside the ring.
const QUOTA_MARK_SIZE: f32 = 13.0;

/// One ring per available (or stale) subscription, in the order the server lists them, for
/// the footer's left side. Clicking a ring opens Settings › Usage.
pub fn quota_rings(app_state: &Entity<AppState>, cx: &App) -> Vec<AnyElement> {
    app_state
        .read(cx)
        .subscriptions
        .iter()
        .filter(|sub| sub.is_available_or_stale())
        .map(|sub| render_subscription_ring(app_state, sub, cx))
        .collect()
}

/// How a ring reads at a glance. Colour only appears when it means something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RingTone {
    /// Plenty left and on pace: grey arc.
    Fine,
    /// Some window runs out before it resets at the current rate.
    Pace,
    /// Under 15% remains.
    Low,
    /// Nothing remains in some window; the arc shows the wait until the reset.
    Exhausted,
    /// Weekly window used up, paid credits in use.
    Credits,
}

/// A window is judged for pace only after this share of it has passed.
const PACE_MIN_ELAPSED: f64 = 0.15;
const FIVE_HOUR_MINS: i64 = 300;
const WEEK_MINS: i64 = 10080;

/// Length of the window in minutes: its own duration, else 300/10080 by kind.
fn window_minutes(window: &QuotaWindow) -> Option<i64> {
    window
        .window_duration_mins
        .filter(|m| *m > 0)
        .or_else(|| window.is_five_hour().then_some(FIVE_HOUR_MINS))
        .or_else(|| window.is_weekly().then_some(WEEK_MINS))
}

fn window_end(window: &QuotaWindow) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(window.resets_at.as_deref()?.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Share (0..=1) of the window that has passed at `now`; `None` without a known length or end.
pub(crate) fn elapsed_share(window: &QuotaWindow, now: DateTime<Utc>) -> Option<f64> {
    let total = chrono::Duration::minutes(window_minutes(window)?);
    let left = window_end(window)? - now;
    let elapsed = total - left;
    Some((elapsed.num_seconds() as f64 / total.num_seconds() as f64).clamp(0.0, 1.0))
}

/// When this window runs out at the pace used so far, if that is before it resets: it must
/// have more used than elapsed share, judged once 15% of the window has passed.
pub(crate) fn run_out_time(window: &QuotaWindow, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let used = window.used_percent;
    if !used.is_finite() || used >= 100.0 || used <= 0.0 {
        return None;
    }
    let elapsed = elapsed_share(window, now)?;
    if elapsed < PACE_MIN_ELAPSED || used / 100.0 <= elapsed {
        return None;
    }
    let total = chrono::Duration::minutes(window_minutes(window)?);
    let elapsed_secs = total.num_seconds() as f64 * elapsed;
    let secs_to_empty = elapsed_secs * (100.0 - used) / used;
    let out = now + chrono::Duration::seconds(secs_to_empty as i64);
    (out < window_end(window)?).then_some(out)
}

/// What a ring shows, as pure data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RingState {
    pub tone: RingTone,
    /// Remaining share to draw, 0-100.
    pub value: f32,
    /// Exhausted only: share of the wait already passed (0..=1).
    pub reset_progress: f32,
}

pub(crate) fn ring_state(sub: &SubscriptionMetrics, now: DateTime<Utc>) -> RingState {
    let remaining = sub.min_remaining_percent().unwrap_or(0.0);
    if sub.is_using_credits() {
        let credit_pct = sub.credits.as_ref().and_then(|c| c.remaining_percent());
        return RingState {
            tone: RingTone::Credits,
            value: credit_pct.unwrap_or(100.0) as f32,
            reset_progress: 0.0,
        };
    }
    let (tone, reset_progress) = if remaining <= 0.0 {
        // The window that frees last decides when the ring is usable again.
        let progress = sub
            .windows
            .iter()
            .filter(|w| w.remaining_percent().is_some_and(|r| r <= 0.0))
            .max_by_key(|w| window_end(w))
            .and_then(|w| elapsed_share(w, now))
            .unwrap_or(0.0);
        (RingTone::Exhausted, progress as f32)
    } else if remaining < 15.0 {
        (RingTone::Low, 0.0)
    } else if sub.windows.iter().any(|w| run_out_time(w, now).is_some()) {
        (RingTone::Pace, 0.0)
    } else {
        (RingTone::Fine, 0.0)
    };
    RingState {
        tone,
        value: remaining as f32,
        reset_progress,
    }
}

/// A provider whose ring is [`RingTone::Exhausted`]: what the roster needs to mark the bots
/// that are stuck on it until the reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExhaustedQuota {
    /// The subscription's profile id, as the ring and a bot's connection name it.
    pub profile_id: String,
    pub name: String,
    /// When the window that frees last resets (RFC 3339), if the server said.
    pub resets_at: Option<String>,
}

impl ExhaustedQuota {
    /// `Claude Code limit reached · resets 20:02`, with the weekday or date when the reset is
    /// not today (the hover card's reset format, lower-cased to read mid-sentence).
    pub(crate) fn tooltip(&self, now: DateTime<Local>) -> String {
        let reset = format_reset_relative(self.resets_at.as_deref(), now).map(|text| {
            let mut chars = text.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_lowercase().chain(chars).collect()
            })
        });
        match reset {
            Some(reset) => format!("{} limit reached · {reset}", self.name),
            None => format!("{} limit reached", self.name),
        }
    }
}

/// The subscriptions whose ring shows [`RingTone::Exhausted`] at `now`. A provider on paid
/// credits has [`RingTone::Credits`] and is not listed: its bots can still run.
pub(crate) fn exhausted_quotas(
    subs: &[SubscriptionMetrics],
    now: DateTime<Utc>,
) -> Vec<ExhaustedQuota> {
    subs.iter()
        .filter(|sub| sub.is_available_or_stale())
        .filter(|sub| ring_state(sub, now).tone == RingTone::Exhausted)
        .filter_map(|sub| {
            let last = sub
                .windows
                .iter()
                .filter(|w| w.remaining_percent().is_some_and(|r| r <= 0.0))
                .max_by_key(|w| window_end(w))?;
            Some(ExhaustedQuota {
                profile_id: sub.profile_id.clone(),
                name: sub.profile_name.clone(),
                resets_at: last.resets_at.clone(),
            })
        })
        .collect()
}

/// The connection a bot's turns run on, by the profile id a quota ring carries (`cli:claude`,
/// `cli:codex`, an OAuth profile id). A bot pinned to a connection and a model (as the server
/// treats it, `modelSource` "pinned") uses its own `profile_id`; any other bot, including one
/// on a model tier, follows the server's default connection (`effective_profile_id`).
/// `None` when that is unknown. Whether the profile has a ring is for the caller to check:
/// an API-key connection (OpenRouter, Vercel, an Anthropic key) never has one.
pub(crate) fn bot_quota_profile<'a>(
    agent: Option<&'a AgentSummary>,
    default_profile: Option<&'a str>,
) -> Option<&'a str> {
    let set = |value: Option<&'a str>| value.map(str::trim).filter(|v| !v.is_empty());
    agent
        .filter(|a| set(a.model.as_deref()).is_some())
        .and_then(|a| set(a.profile_id.as_deref()))
        .or_else(|| set(default_profile))
}

/// The exhausted provider a bot is stuck on, if any.
pub(crate) fn bot_exhausted_quota<'a>(
    agent: Option<&AgentSummary>,
    default_profile: Option<&str>,
    exhausted: &'a [ExhaustedQuota],
) -> Option<&'a ExhaustedQuota> {
    let profile = bot_quota_profile(agent, default_profile)?;
    exhausted.iter().find(|e| e.profile_id == profile)
}

/// What a ring shows, ready to paint: the share it fills, its arc colour, the mark's fallback
/// colour and the fallback letter for a provider without a logo.
struct RingLook {
    state: RingState,
    color: Hsla,
    inner_fg: Hsla,
    label: &'static str,
}

fn ring_look(sub: &SubscriptionMetrics, rush: &RushTheme) -> RingLook {
    let state = ring_state(sub, Utc::now());
    let (color, inner_fg) = match state.tone {
        RingTone::Credits => (rush.attention_fill, rush.attention),
        RingTone::Fine => (rush.icon, rush.text_muted),
        RingTone::Pace => (rush.attention, rush.text_muted),
        RingTone::Low => (rush.danger, rush.text_muted),
        RingTone::Exhausted => (rush.danger.opacity(0.32), rush.text_muted),
    };
    RingLook {
        state,
        color,
        inner_fg,
        label: if state.tone == RingTone::Credits {
            "$"
        } else {
            match sub.provider.as_str() {
                "anthropic" => "C",
                "openai" => "O",
                _ => "A",
            }
        },
    }
}

fn render_subscription_ring(
    app_state: &Entity<AppState>,
    sub: &SubscriptionMetrics,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let using_credits = sub.is_using_credits();
    let look = ring_look(sub, &rush);

    let variant = ButtonCustomVariant::new(cx)
        .color(if using_credits {
            rush.attention_surface
        } else {
            gpui::transparent_black()
        })
        .foreground(look.inner_fg)
        .hover(rush.fill)
        .active(rush.selection);

    let state = app_state.clone();
    let btn_id = SharedString::from(format!("footer-quota-{}", sub.profile_id));

    let center_mark =
        render_provider_logo(&sub.provider, QUOTA_MARK_SIZE, cx).unwrap_or_else(|| {
            div()
                .text_size(px(9.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(look.inner_fg)
                .child(look.label)
                .into_any_element()
        });
    // Exhausted: the mark steps back while the arc counts down to the reset.
    let center_mark = div()
        .when(look.state.tone == RingTone::Exhausted, |d| d.opacity(0.38))
        .child(center_mark);
    let (ring_value, ring_color) = if look.state.tone == RingTone::Exhausted {
        (look.state.reset_progress * 100.0, look.color)
    } else {
        (look.state.value, look.color)
    };

    let card_sub = sub.clone();
    // The ring's centre, recorded as the footer lays out and read when the card paints, so the
    // card's pointer still meets the ring after the card is shifted to fit the window.
    let ring_center_x: Rc<Cell<Option<Pixels>>> = Rc::new(Cell::new(None));
    let record_center = ring_center_x.clone();
    let button = Button::new(btn_id)
        .custom(variant)
        .w(px(QUOTA_BUTTON_SIZE))
        .h(px(QUOTA_BUTTON_SIZE))
        .p_0()
        .rounded(RADIUS_PILL)
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| {
                s.navigate_settings(SettingsSectionKind::Usage, cx);
            });
        })
        .child(
            div()
                .relative()
                .size(px(QUOTA_RING_SIZE))
                .flex()
                .items_center()
                .justify_center()
                // Track in `hair2`, not the mock's opaque `selection`: over macOS vibrancy an
                // opaque light grey vanishes into the tinted `chrome`.
                .child(
                    canvas(
                        move |bounds, _, _| record_center.set(Some(bounds.center().x)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(quota_ring(ring_value, ring_color, rush.hair2))
                .child(center_mark),
        );

    HoverCard::new(SharedString::from(format!(
        "footer-quota-card-{}",
        sub.profile_id
    )))
    // The card sits above the ring: its bottom-left corner meets the ring's top-left.
    .anchor(Anchor::BottomLeft)
    .appearance(false)
    // The hover layer clips its content by default, which cuts the card's shadow.
    .map(|mut this| {
        let style = this.style();
        style.overflow.x = Some(gpui::Overflow::Visible);
        style.overflow.y = Some(gpui::Overflow::Visible);
        this
    })
    .trigger(button)
    .content(move |_, _, cx| quota_card(&card_sub, ring_center_x.clone(), cx))
    .into_any_element()
}

/// The quota hover card sizes to its content between these widths (mock `.rqc`).
const QUOTA_CARD_MIN_WIDTH: f32 = 208.0;
const QUOTA_CARD_MAX_WIDTH: f32 = 280.0;
/// How far the pointer reaches out of the card's bottom edge toward the ring.
const QUOTA_ARROW_DEPTH: f32 = 6.0;
const QUOTA_ARROW_HEIGHT: f32 = 14.0;

/// Quota hover card above a footer ring: a down-pointing arrow at the ring, the provider mark
/// and plan name, then the quota windows (grouped by model family when the provider splits
/// them), each with its remaining share, a bar and when it resets.
fn quota_card(
    sub: &SubscriptionMetrics,
    ring_center_x: Rc<Cell<Option<Pixels>>>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let using_credits = sub.is_using_credits();

    let balance = sub.credits.as_ref().and_then(remaining_credit_label);

    let header = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .children(render_provider_logo(&sub.provider, 16.0, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(sub.profile_name.clone()),
        );

    let mut card = v_flex()
        .min_w(px(QUOTA_CARD_MIN_WIDTH))
        .max_w(px(QUOTA_CARD_MAX_WIDTH))
        .gap_3()
        .p_3()
        .rounded(RADIUS_MD)
        .bg(rush.raised)
        .shadow(quota_card_shadow(&rush))
        .child(header)
        .when(using_credits || balance.is_some(), |this| {
            this.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .mt(px(-6.0))
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(if using_credits {
                        rush.attention
                    } else {
                        rush.text_muted
                    })
                    .child(if using_credits {
                        "Using credits"
                    } else {
                        "Credits"
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(balance.is_none(), |value| value.text_color(rush.text_muted))
                            .child(balance.unwrap_or_else(|| "Balance unavailable".to_owned())),
                    ),
            )
        });

    let now = Utc::now();
    for (ix, group) in group_quota_windows(&sub.windows).into_iter().enumerate() {
        let mut section = v_flex()
            .w_full()
            .gap(px(10.0))
            .when(ix > 0, |this| {
                this.pt_3().border_t_1().border_color(rush.hair)
            })
            .when_some(group.name, |this, name| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text_subtle)
                        .child(name.to_owned()),
                )
            });
        for (label, window) in group.windows {
            let run_out = if using_credits {
                None
            } else {
                run_out_time(window, now)
            };
            section = section.child(quota_window_row(
                label,
                window,
                using_credits,
                run_out,
                rush,
            ));
        }
        card = card.child(section);
    }
    if sub.windows.is_empty() {
        card = card.child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_subtle)
                .child("Quota unavailable"),
        );
    }

    v_flex()
        .pb(px(QUOTA_ARROW_DEPTH + 4.0))
        .child(
            div().relative().child(card).child(
                // Painted over the card so it covers the card's ring where they join.
                quota_card_arrow(rush.raised, rush.float_ring(), ring_center_x)
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-QUOTA_ARROW_DEPTH)),
            ),
        )
        .into_any_element()
}

/// One quota window: its name and remaining share on one line, the bar, then the reset time.
fn quota_window_row(
    label: String,
    window: &QuotaWindow,
    using_credits: bool,
    run_out: Option<DateTime<Utc>>,
    rush: RushTheme,
) -> AnyElement {
    let remaining = window.remaining_percent();
    let tone = quota_bar_tone(window, using_credits);
    let value = remaining.map_or_else(
        || "Unavailable".to_owned(),
        |r| format!("{} left", format_remaining_whole(r)),
    );
    let bar_color = if run_out.is_some() && tone == QuotaTone::Normal {
        rush.attention_fill
    } else {
        tone.color(&rush)
    };
    let ratio = remaining.map_or(0.0, |r| (r as f32 / 100.0).clamp(0.0, 1.0));
    v_flex()
        .w_full()
        .gap(px(6.0))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_4()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .child(div().text_color(rush.text).child(label))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(match tone {
                            QuotaTone::Attention => rush.attention,
                            QuotaTone::Danger => rush.danger,
                            QuotaTone::Normal => rush.text_muted,
                        })
                        .child(value),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded(RADIUS_PILL)
                .bg(rush.selection)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded(RADIUS_PILL)
                        .bg(bar_color),
                ),
        )
        .when_some(run_out, |this, out| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.attention)
                    .child(format!(
                        "At this pace, runs out around {}",
                        out.with_timezone(&Local).format("%H:%M")
                    )),
            )
        })
        .when_some(
            format_reset_timestamp(window.resets_at.as_deref()),
            |this, reset| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(reset),
                )
            },
        )
        .into_any_element()
}

/// Compact float shadow for the quota card (the mock rail's `--float`): a hair ring, a close
/// soft shadow and a short drop pulled in at the sides, so the haze stays near the card.
#[allow(clippy::disallowed_methods)] // Floating quota card elevation exception (`float_ring` + short drop).
fn quota_card_shadow(rush: &RushTheme) -> Vec<gpui::BoxShadow> {
    let (near, drop) = if rush.is_dark {
        (0.3, 0.45)
    } else {
        (0.04, 0.12)
    };
    vec![
        gpui::BoxShadow::new(px(0.0), px(0.0), rush.float_ring()).spread_radius(px(1.0)),
        gpui::BoxShadow::new(px(0.0), px(2.0), gpui::black().opacity(near)).blur_radius(px(6.0)),
        gpui::BoxShadow::new(px(0.0), px(12.0), gpui::black().opacity(drop))
            .blur_radius(px(32.0))
            .spread_radius(px(-8.0)),
    ]
}

/// Pointer from the card's bottom edge to the ring, in the card's fill with the card's 1px float
/// ring on its two outer edges, so card and pointer read as one shape. It spans the card's
/// width and aims at the ring's centre (or the card's middle before the ring is laid out),
/// kept clear of the rounded corners. Its base reaches into the card to hide the card's ring.
fn quota_card_arrow(
    fill: Hsla,
    ring: Hsla,
    ring_center_x: Rc<Cell<Option<Pixels>>>,
) -> gpui::Canvas<Bounds<Pixels>> {
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, _| {
            let o = bounds.origin;
            let (d, h) = (QUOTA_ARROW_DEPTH, QUOTA_ARROW_HEIGHT);
            let half = px(h / 2.0);
            let inset = RADIUS_MD + half;
            let (left, right) = (bounds.left() + inset, bounds.right() - inset);
            let target = ring_center_x.get().unwrap_or_else(|| bounds.center().x);
            let mid = if left <= right {
                target.clamp(left, right)
            } else {
                bounds.center().x
            };
            let total = d + 1.5;
            let triangle = |tip: f32, base: f32, grow: f32, color: Hsla, window: &mut Window| {
                let mut path = PathBuilder::fill();
                path.move_to(point(mid - half - px(grow), o.y + px(total - base)));
                path.line_to(point(mid, o.y + px(total - tip)));
                path.line_to(point(mid + half + px(grow), o.y + px(total - base)));
                path.close();
                if let Ok(built) = path.build() {
                    window.paint_path(built, color);
                }
            };
            // Ring first, one pixel larger, then the fill inside it.
            triangle(-1.0, d, 1.0, ring, window);
            triangle(0.0, d + 1.5, 0.0, fill, window);
        },
    )
    .h(px(QUOTA_ARROW_DEPTH + 1.5))
}

/// Quota ring stroke; thinner than `ProgressCircle`'s fixed 15% so the brand mark has room.
const QUOTA_RING_STROKE: f32 = 2.0;

/// Thin quota ring: a full `track` circle with the remaining share (`value`, 0–100) in `color`,
/// drawn clockwise from 12 o'clock to fill its parent.
fn quota_ring(value: f32, color: Hsla, track: Hsla) -> impl IntoElement {
    let value = value.clamp(0.0, 100.0);
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, _| {
            let outer = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
            let arc = Arc::new()
                .inner_radius(outer - QUOTA_RING_STROKE)
                .outer_radius(outer);
            arc.paint(
                &ArcData::new(&(), 0, 100.0, 0.0, TAU),
                track,
                &bounds,
                window,
            );
            if value > 0.0 {
                let end = value / 100.0 * TAU;
                arc.paint(
                    &ArcData::new(&(), 1, value, 0.0, end),
                    color,
                    &bounds,
                    window,
                );
            }
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::QuotaCredits;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 13, 12, 0, 0).unwrap()
    }

    /// A 5-hour window with `elapsed_mins` passed at `now()`.
    fn win(used: f64, elapsed_mins: i64) -> QuotaWindow {
        QuotaWindow {
            id: "anthropic.five_hour".into(),
            label: "Current session".into(),
            used_percent: used,
            window_duration_mins: Some(300),
            resets_at: Some((now() + chrono::Duration::minutes(300 - elapsed_mins)).to_rfc3339()),
        }
    }

    fn sub(windows: Vec<QuotaWindow>) -> SubscriptionMetrics {
        serde_json::from_value(serde_json::json!({
            "profileId": "p", "profileName": "P", "provider": "openai", "status": "available",
            "windows": windows,
        }))
        .expect("fixture parses")
    }

    #[test]
    fn fresh_window_is_not_judged() {
        // 10% of the window passed, 40% used: far ahead, but too early to say.
        let w = win(40.0, 30);
        assert_eq!(run_out_time(&w, now()), None);
        assert_eq!(ring_state(&sub(vec![w]), now()).tone, RingTone::Fine);
    }

    #[test]
    fn on_pace_is_fine() {
        let w = win(40.0, 150); // 50% elapsed, 40% used
        assert_eq!(run_out_time(&w, now()), None);
        assert_eq!(ring_state(&sub(vec![w]), now()).tone, RingTone::Fine);
    }

    #[test]
    fn ahead_of_pace_runs_out_before_reset() {
        let w = win(60.0, 150); // 50% elapsed, 60% used: 100 more minutes
        let out = run_out_time(&w, now()).expect("pace");
        assert_eq!(out, now() + chrono::Duration::minutes(100));
        let st = ring_state(&sub(vec![w]), now());
        assert_eq!(st.tone, RingTone::Pace);
        assert_eq!(st.value, 40.0);
    }

    #[test]
    fn exactly_fifteen_percent_is_judged() {
        let w = win(30.0, 45); // 15% elapsed, 30% used
        assert!(run_out_time(&w, now()).is_some());
    }

    #[test]
    fn low_wins_over_pace() {
        let st = ring_state(&sub(vec![win(90.0, 150)]), now());
        assert_eq!(st.tone, RingTone::Low);
    }

    #[test]
    fn exhausted_tracks_reset_progress() {
        let st = ring_state(&sub(vec![win(100.0, 75)]), now());
        assert_eq!(st.tone, RingTone::Exhausted);
        assert!((st.reset_progress - 0.25).abs() < 1e-6);
        // An exhausted window has no run-out line.
        assert_eq!(run_out_time(&win(100.0, 75), now()), None);
    }

    #[test]
    fn exhausted_follows_the_window_that_frees_last() {
        let weekly = QuotaWindow {
            id: "anthropic.seven_day".into(),
            label: "Weekly".into(),
            used_percent: 100.0,
            window_duration_mins: None,
            resets_at: Some((now() + chrono::Duration::minutes(5040)).to_rfc3339()),
        };
        let st = ring_state(&sub(vec![win(100.0, 75), weekly]), now());
        assert!((st.reset_progress - 0.5).abs() < 1e-6);
    }

    #[test]
    fn credits_keep_their_own_tone() {
        let weekly = QuotaWindow {
            id: "codex.secondary".into(),
            label: "Weekly".into(),
            used_percent: 100.0,
            window_duration_mins: Some(10080),
            resets_at: None,
        };
        let mut s = sub(vec![weekly]);
        s.credits = Some(QuotaCredits {
            has_credits: true,
            unlimited: false,
            balance: Some(5.0),
            used: None,
            limit: Some(10.0),
            unit: None,
        });
        let st = ring_state(&s, now());
        assert_eq!(st.tone, RingTone::Credits);
        assert_eq!(st.value, 50.0);
    }

    #[test]
    fn missing_reset_or_duration_is_never_judged() {
        let mut w = win(60.0, 150);
        w.resets_at = None;
        assert_eq!(run_out_time(&w, now()), None);
        let mut w = win(60.0, 150);
        w.id = "other".into();
        w.window_duration_mins = None;
        assert_eq!(run_out_time(&w, now()), None);
        // Kind falls back to 300 / 10080 minutes.
        let mut w = win(60.0, 150);
        w.window_duration_mins = None;
        assert!(run_out_time(&w, now()).is_some());
    }

    fn agent(profile: Option<&str>, model: Option<&str>) -> AgentSummary {
        serde_json::from_value(serde_json::json!({
            "id": "a", "name": "A", "profileId": profile, "model": model,
            "resolvedModel": model.unwrap_or("gpt-6.2-astra"), "modelSource": "default",
        }))
        .expect("agent fixture parses")
    }

    #[test]
    fn pinned_bot_uses_its_own_connection() {
        let pinned = agent(Some("cli:claude"), Some("claude-opus-4-6"));
        assert_eq!(
            bot_quota_profile(Some(&pinned), Some("cli:codex")),
            Some("cli:claude")
        );
        let oauth = agent(Some("openai-sub"), Some("gpt-5.3-codex"));
        assert_eq!(bot_quota_profile(Some(&oauth), None), Some("openai-sub"));
    }

    #[test]
    fn unpinned_bot_follows_the_default_connection() {
        // No model (a tier or nothing set): the server resolves it on the default connection.
        let plain = agent(None, None);
        assert_eq!(
            bot_quota_profile(Some(&plain), Some("cli:codex")),
            Some("cli:codex")
        );
        // A profile without a model is not pinned either.
        let half = agent(Some("cli:claude"), None);
        assert_eq!(
            bot_quota_profile(Some(&half), Some("cli:codex")),
            Some("cli:codex")
        );
        assert_eq!(
            bot_quota_profile(None, Some("cli:codex")),
            Some("cli:codex")
        );
        // Unknown default: no answer.
        assert_eq!(bot_quota_profile(Some(&plain), None), None);
        assert_eq!(bot_quota_profile(Some(&plain), Some("  ")), None);
    }

    #[test]
    fn exhausted_lists_only_exhausted_providers_with_the_last_reset() {
        let weekly = QuotaWindow {
            id: "anthropic.seven_day".into(),
            label: "Weekly".into(),
            used_percent: 100.0,
            window_duration_mins: None,
            resets_at: Some((now() + chrono::Duration::minutes(5040)).to_rfc3339()),
        };
        let mut out = sub(vec![win(100.0, 75), weekly.clone()]);
        out.profile_id = "cli:codex".into();
        out.profile_name = "OpenAI Codex".into();
        let mut fine = sub(vec![win(20.0, 150)]);
        fine.profile_id = "cli:claude".into();
        let list = exhausted_quotas(&[out, fine], now());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].profile_id, "cli:codex");
        assert_eq!(list[0].resets_at, weekly.resets_at);
    }

    #[test]
    fn credits_and_missing_windows_are_not_exhausted() {
        let weekly = QuotaWindow {
            id: "codex.secondary".into(),
            label: "Weekly".into(),
            used_percent: 100.0,
            window_duration_mins: Some(10080),
            resets_at: None,
        };
        let mut credits = sub(vec![weekly]);
        credits.credits = Some(QuotaCredits {
            has_credits: true,
            unlimited: false,
            balance: Some(5.0),
            used: None,
            limit: Some(10.0),
            unit: None,
        });
        assert!(exhausted_quotas(&[credits], now()).is_empty());
        assert!(exhausted_quotas(&[sub(vec![])], now()).is_empty());
    }

    #[test]
    fn bot_maps_to_its_exhausted_provider() {
        let mut out = sub(vec![win(100.0, 75)]);
        out.profile_id = "cli:codex".into();
        let exhausted = exhausted_quotas(&[out], now());
        let dino = agent(None, None);
        let codex_bot = agent(Some("cli:codex"), Some("gpt-5.3-codex"));
        let claude_bot = agent(Some("cli:claude"), Some("claude-opus-4-6"));
        let api_bot = agent(Some("openrouter-key"), Some("deepseek/deepseek-v4"));
        let on = |a: &AgentSummary| bot_exhausted_quota(Some(a), Some("cli:codex"), &exhausted);
        assert!(on(&dino).is_some());
        assert!(on(&codex_bot).is_some());
        assert!(on(&claude_bot).is_none());
        assert!(on(&api_bot).is_none());
        assert!(bot_exhausted_quota(Some(&dino), None, &exhausted).is_none());
    }

    #[test]
    fn tooltip_names_the_provider_and_the_reset() {
        use chrono::TimeZone as _;
        let local_now = Local.with_ymd_and_hms(2026, 12, 13, 12, 0, 0).unwrap();
        let at = |dt: DateTime<Local>| ExhaustedQuota {
            profile_id: "cli:codex".into(),
            name: "Codex".into(),
            resets_at: Some(dt.to_rfc3339()),
        };
        let today = Local.with_ymd_and_hms(2026, 12, 13, 20, 2, 0).unwrap();
        assert_eq!(
            at(today).tooltip(local_now),
            "Codex limit reached · resets 20:02"
        );
        let later = Local.with_ymd_and_hms(2026, 12, 15, 15, 4, 0).unwrap();
        assert_eq!(
            at(later).tooltip(local_now),
            format!("Codex limit reached · resets {}", later.format("%a 15:04"))
        );
        let unknown = ExhaustedQuota {
            resets_at: None,
            ..at(today)
        };
        assert_eq!(unknown.tooltip(local_now), "Codex limit reached");
    }
}
