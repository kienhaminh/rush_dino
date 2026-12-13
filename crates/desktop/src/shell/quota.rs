//! The footer's quota rings: one per signed-in subscription, a thin ring of the share still
//! available with the provider's mark inside, a hover card above it with each quota window,
//! and a click that opens Settings › Usage. The ring's colour (tone), the drawing and the
//! card all live here.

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
use crate::models::{QuotaWindow, SubscriptionMetrics};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
};
use crate::views::settings::usage::{
    QuotaTone, format_remaining_whole, format_reset_timestamp, group_quota_windows, quota_bar_tone,
    remaining_credit_label,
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

/// What a ring shows: the share it fills, its arc colour, the mark's fallback colour and the
/// fallback letter for a provider without a logo.
struct RingLook {
    value: f32,
    color: Hsla,
    inner_fg: Hsla,
    label: &'static str,
}

/// Today's tone rule: credits in `attention_fill`, otherwise `danger` under 15% remaining
/// and `accent` above.
fn ring_look(sub: &SubscriptionMetrics, rush: &RushTheme) -> RingLook {
    let remaining = sub.min_remaining_percent().unwrap_or(0.0);
    if sub.is_using_credits() {
        let credit_pct = sub.credits.as_ref().and_then(|c| c.remaining_percent());
        return RingLook {
            value: credit_pct.unwrap_or(100.0) as f32,
            color: rush.attention_fill,
            inner_fg: rush.attention,
            label: "$",
        };
    }
    RingLook {
        value: remaining as f32,
        color: if remaining < 15.0 {
            rush.danger
        } else {
            rush.accent
        },
        inner_fg: rush.text_muted,
        label: match sub.provider.as_str() {
            "anthropic" => "C",
            "openai" => "O",
            _ => "A",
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
                .child(quota_ring(look.value, look.color, rush.hair2))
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
            section = section.child(quota_window_row(label, window, using_credits, rush));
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
    rush: RushTheme,
) -> AnyElement {
    let remaining = window.remaining_percent();
    let tone = quota_bar_tone(window, using_credits);
    let value = remaining.map_or_else(
        || "Unavailable".to_owned(),
        |r| format!("{} left", format_remaining_whole(r)),
    );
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
                        .bg(tone.color(&rush)),
                ),
        )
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
