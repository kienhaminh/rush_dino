use gpui::{
    Anchor, AnyElement, App, Bounds, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, SharedString, Styled, Window, canvas, div, point, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_component::{
    Icon, Placement,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    hover_card::HoverCard,
    plot::shape::{Arc, ArcData},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;

use crate::brand_logos::render_provider_logo;
use crate::shell::{rail_top_padding, window_drag};
use crate::models::{ConversationRun, QuotaWindow, SpaceView, SubscriptionMetrics};
use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};
use crate::views::settings::usage::{
    QuotaTone, format_remaining_whole, format_reset_timestamp, group_quota_windows,
    quota_bar_tone,
};

/// Outer rail width.
pub const RAIL_WIDTH: gpui::Pixels = px(48.0);
/// Rail items: 32px squares with `md` corners.
const RAIL_ITEM_SIZE: gpui::Pixels = px(32.0);
const RAIL_ITEM_RADIUS: gpui::Pixels = RADIUS_MD;

/// Renders the left `chrome` navigation rail:
/// Home (`House`), Board (`Columns3`), Spaces (`Boxes`), divider + enabled Space shortcuts, and
/// bottom-pinned per-provider quota rings + Settings (`SlidersHorizontal`) with status dot.
pub fn render_rail(app_state: &Entity<AppState>, window: &mut Window, cx: &App) -> AnyElement {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);
    let active_section = state.active_section;

    let chat_dot = state.conversation_state.as_ref().and_then(|conv| {
        if !conv.pending_input_requests.is_empty() {
            Some(rush.attention_fill)
        } else if conv
            .active_run
            .as_ref()
            .is_some_and(ConversationRun::is_active)
        {
            Some(rush.accent)
        } else {
            None
        }
    });

    let settings_dot = match &state.server_status {
        ServerStatus::Ready(_) if state.feed_error.is_none() => Some(rush.success_fill),
        ServerStatus::Ready(_) | ServerStatus::Starting => Some(rush.attention_fill),
        ServerStatus::Error(_) => Some(rush.danger),
        ServerStatus::Stopped | ServerStatus::Unconfigured => Some(rush.icon),
    };
    let settings_tooltip = match &state.server_status {
        ServerStatus::Ready(_) if state.feed_error.is_none() => "Settings · Connected",
        ServerStatus::Ready(_) => "Settings · Feed reconnecting",
        ServerStatus::Starting => "Settings · Connecting",
        ServerStatus::Error(_) => "Settings · Connection error",
        ServerStatus::Stopped => "Settings · Stopped",
        ServerStatus::Unconfigured => "Settings · Not connected",
    };

    let enabled_spaces: Vec<(String, String, KitIcon)> = state
        .spaces
        .iter()
        .filter(|space| space.installed && space.enabled)
        .map(|space| {
            let (label, icon) = space_name_and_icon(&space.id, &state.spaces);
            (space.id.clone(), label, icon)
        })
        .collect();

    let quota_rings: Vec<AnyElement> = state
        .subscriptions
        .iter()
        .filter(|sub| sub.is_available_or_stale())
        .map(|sub| render_subscription_ring(app_state, sub, cx))
        .collect();

    let state_for_settings = app_state.clone();

    window_drag(v_flex().id("nav-rail"))
        .w(RAIL_WIDTH)
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        // The top header-height band sits under the traffic lights and drags the window; the
        // first button starts below the lights (reclaiming that room in full screen).
        .pt(rail_top_padding(window.is_fullscreen()))
        .pb(px(10.0))
        .child(
            v_flex()
                .w_full()
                .items_center()
                .gap_1()
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-home",
                    NavSection::Chat,
                    KitIcon::House,
                    crate::assets::HOUSE_FILL,
                    "Home".into(),
                    active_section == NavSection::Chat,
                    chat_dot,
                    cx,
                ))
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-brain",
                    NavSection::Brain,
                    KitIcon::Brain,
                    crate::assets::BRAIN_FILL,
                    "Brain".into(),
                    active_section == NavSection::Brain,
                    None,
                    cx,
                ))
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-board",
                    NavSection::Board,
                    KitIcon::Columns3,
                    crate::assets::COLUMNS_3_FILL,
                    "Board".into(),
                    active_section == NavSection::Board,
                    None,
                    cx,
                ))
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-channels",
                    NavSection::Channels,
                    KitIcon::MessagesSquare,
                    crate::assets::MESSAGES_SQUARE_FILL,
                    "Channels".into(),
                    active_section == NavSection::Channels,
                    None,
                    cx,
                ))
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-spaces",
                    NavSection::Spaces,
                    KitIcon::Boxes,
                    crate::assets::BOXES_FILL,
                    "Spaces".into(),
                    // An open Space page lights its own icon, not Spaces.
                    active_section == NavSection::Spaces && state.space_pages.active.is_none(),
                    None,
                    cx,
                ))
                .when(!enabled_spaces.is_empty(), |this| {
                    this.child(div().w(px(20.0)).h(px(1.0)).my_1().bg(rush.hair2))
                        .children(enabled_spaces.into_iter().map(|(space_id, label, icon)| {
                            let selected = state.space_page_open(&space_id);
                            rail_space_shortcut(
                                app_state.clone(),
                                space_id,
                                label,
                                icon,
                                selected,
                                cx,
                            )
                        }))
                }),
        )
        .child(
            v_flex()
                .w_full()
                .items_center()
                .gap_1()
                .children(quota_rings)
                .child(rail_nav_item(
                    state_for_settings,
                    "rail-nav-settings",
                    NavSection::Settings,
                    KitIcon::SlidersHorizontal,
                    crate::assets::SLIDERS_HORIZONTAL_FILL,
                    settings_tooltip.into(),
                    active_section == NavSection::Settings,
                    settings_dot,
                    cx,
                )),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn rail_nav_item(
    app_state: Entity<AppState>,
    button_id: &'static str,
    section: NavSection,
    icon: KitIcon,
    filled_icon: &'static str,
    tooltip: SharedString,
    selected: bool,
    dot: Option<Hsla>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    // Chosen page: filled glyph on a filled `selection` face, no ring (DESIGN.md Shell); the face
    // sits on the wrapper because a custom button variant draws its resting face at 20%
    // strength. Others: outline `icon` on chrome, `fill` hover, `selection` press.
    let variant = rail_button_variant(selected, cx);

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .size(RAIL_ITEM_SIZE)
                .rounded(RAIL_ITEM_RADIUS)
                .when(selected, |this| this.bg(rush.selection))
                .child(
                    Button::new(button_id)
                        .custom(variant)
                        .size_full()
                        .p_0()
                        .rounded(RAIL_ITEM_RADIUS)
                        .tooltip(tooltip)
                        .tooltip_placement(Placement::Right)
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |s, cx| s.navigate(section, cx));
                        })
                        .child(if selected {
                            Icon::empty().path(filled_icon).size(px(17.0))
                        } else {
                            Icon::new(icon).size(px(17.0))
                        }),
                )
                .when_some(dot, |this, dot_color| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(5.0))
                            .right(px(5.0))
                            .size(px(6.0))
                            .rounded(RADIUS_PILL)
                            .bg(dot_color),
                    )
                }),
        )
        .into_any_element()
}

/// A Space's name and icon as the rail shows them: its first screen's label and icon hint,
/// else the capitalised id and an icon picked by id.
pub(crate) fn space_name_and_icon(space_id: &str, spaces: &[SpaceView]) -> (String, KitIcon) {
    let screen = spaces
        .iter()
        .find(|space| space.id == space_id)
        .and_then(|space| space.screens.first());
    let icon_hint = screen.map(|s| s.icon.as_str()).unwrap_or("");
    let icon = if icon_hint == "code" || space_id == "build" || space_id == "coding" {
        KitIcon::CodeXml
    } else if icon_hint == "file" || space_id == "office" {
        KitIcon::BriefcaseBusiness
    } else if icon_hint == "search" || space_id == "research" {
        KitIcon::ZoomIn
    } else if icon_hint == "palette" || space_id == "design" {
        KitIcon::Palette
    } else if space_id == "music" {
        KitIcon::Music
    } else {
        KitIcon::Boxes
    };
    let label = screen
        .map(|s| s.label.clone())
        .unwrap_or_else(|| capitalize(space_id));
    (label, icon)
}

fn rail_button_variant(selected: bool, cx: &App) -> ButtonCustomVariant {
    let rush = *cx.rush_theme();
    if selected {
        ButtonCustomVariant::new(cx)
            .color(gpui::transparent_black())
            .foreground(rush.text)
            .hover(rush.selection)
            .active(rush.selection)
    } else {
        ButtonCustomVariant::new(cx)
            .color(gpui::transparent_black())
            .foreground(rush.icon)
            .hover(rush.fill)
            .active(rush.selection)
    }
}

fn rail_space_shortcut(
    app_state: Entity<AppState>,
    space_id: String,
    label: String,
    icon: KitIcon,
    selected: bool,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let variant = rail_button_variant(selected, cx);
    let btn_id = SharedString::from(format!("rail-space-{space_id}"));
    let tip = SharedString::from(label);

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(RAIL_ITEM_SIZE)
                .rounded(RAIL_ITEM_RADIUS)
                .when(selected, |this| this.bg(rush.selection))
                .child(
                    Button::new(btn_id)
                        .custom(variant)
                        .size_full()
                        .p_0()
                        .rounded(RAIL_ITEM_RADIUS)
                        .tooltip(tip)
                        .tooltip_placement(Placement::Right)
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |s, cx| s.open_space(&space_id, cx));
                        })
                        .child(Icon::new(icon).size(px(17.0))),
                ),
        )
        .into_any_element()
}

fn render_subscription_ring(
    app_state: &Entity<AppState>,
    sub: &SubscriptionMetrics,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let using_credits = sub.is_using_credits();
    let remaining = sub.min_remaining_percent().unwrap_or(0.0);
    let credit_pct = sub.credits.as_ref().and_then(|c| c.remaining_percent());

    let (ring_value, ring_color, inner_fg, inner_label) = if using_credits {
        (
            credit_pct.unwrap_or(100.0) as f32,
            rush.attention_fill,
            rush.attention,
            "$",
        )
    } else {
        let color = if remaining < 15.0 {
            rush.danger
        } else {
            rush.accent
        };
        let glyph = match sub.provider.as_str() {
            "anthropic" => "C",
            "openai" => "O",
            _ => "A",
        };
        (remaining as f32, color, rush.text_muted, glyph)
    };

    let variant = ButtonCustomVariant::new(cx)
        .color(if using_credits {
            rush.attention_surface
        } else {
            gpui::transparent_black()
        })
        .foreground(inner_fg)
        .hover(rush.fill)
        .active(rush.selection);

    let state = app_state.clone();
    let btn_id = SharedString::from(format!("rail-quota-{}", sub.profile_id));

    let center_mark = render_provider_logo(&sub.provider, 14.0, cx).unwrap_or_else(|| {
        div()
            .text_size(px(9.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(inner_fg)
            .child(inner_label)
            .into_any_element()
    });

    let card_sub = sub.clone();
    // The ring's centre, recorded as the rail lays out and read when the card paints, so the
    // card's pointer still meets the ring after the card is pushed up to fit the window.
    let ring_center_y: Rc<Cell<Option<Pixels>>> = Rc::new(Cell::new(None));
    let record_center = ring_center_y.clone();
    let button = Button::new(btn_id)
        .custom(variant)
        .w(px(32.0))
        .h(px(32.0))
        .p_0()
        .rounded(RADIUS_PILL)
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| {
                s.navigate_settings(SettingsSectionKind::Providers, cx);
            });
        })
        .child(
            div()
                .relative()
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                // Track in `hair2`, not the mock's opaque `selection`: over macOS vibrancy an
                // opaque light grey vanishes into the tinted `chrome`.
                .child(
                    canvas(
                        move |bounds, _, _| record_center.set(Some(bounds.center().y)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(quota_ring(ring_value, ring_color, rush.hair2))
                .child(center_mark),
        );

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            HoverCard::new(SharedString::from(format!("rail-quota-card-{}", sub.profile_id)))
                .anchor(Anchor::LeftCenter)
                .appearance(false)
                // The hover layer clips its content by default, which cuts the card's shadow.
                .map(|mut this| {
                    let style = this.style();
                    style.overflow.x = Some(gpui::Overflow::Visible);
                    style.overflow.y = Some(gpui::Overflow::Visible);
                    this
                })
                .trigger(button)
                .content(move |_, _, cx| quota_card(&card_sub, ring_center_y.clone(), cx)),
        )
        .into_any_element()
}

/// The quota hover card sizes to its content between these widths (mock `.rqc`).
const QUOTA_CARD_MIN_WIDTH: f32 = 208.0;
const QUOTA_CARD_MAX_WIDTH: f32 = 280.0;
/// How far the pointer reaches out of the card's left edge toward the ring.
const QUOTA_ARROW_DEPTH: f32 = 6.0;
const QUOTA_ARROW_HEIGHT: f32 = 14.0;

/// Quota hover card beside a rail ring: a left-pointing arrow at the ring, the provider mark
/// and plan name, then the quota windows (grouped by model family when the provider splits
/// them), each with its remaining share, a bar and when it resets.
fn quota_card(
    sub: &SubscriptionMetrics,
    ring_center_y: Rc<Cell<Option<Pixels>>>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let using_credits = sub.is_using_credits();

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
        .when(using_credits, |this| {
            this.child(
                div()
                    .mt(px(-6.0))
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.attention)
                    .child("Using credits"),
            )
        });

    for (ix, group) in group_quota_windows(&sub.windows).into_iter().enumerate() {
        let mut section = v_flex()
            .w_full()
            .gap(px(10.0))
            .when(ix > 0, |this| this.pt_3().border_t_1().border_color(rush.hair))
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

    h_flex()
        .items_center()
        .pl(px(QUOTA_ARROW_DEPTH + 4.0))
        .child(
            div().relative().child(card).child(
                // Painted over the card so it covers the card's ring where they join.
                quota_card_arrow(rush.raised, rush.float_ring(), ring_center_y)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-QUOTA_ARROW_DEPTH)),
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
                .child(div().h_full().w(relative(ratio)).rounded(RADIUS_PILL).bg(tone.color(&rush))),
        )
        .when_some(format_reset_timestamp(window.resets_at.as_deref()), |this, reset| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text_subtle)
                    .child(reset),
            )
        })
        .into_any_element()
}

/// Compact float shadow for the quota card (the mock rail's `--float`): a hair ring, a close
/// soft shadow and a short drop pulled in at the sides, so the haze stays near the card.
#[allow(clippy::disallowed_methods)] // Floating quota card elevation exception (`float_ring` + short drop).
fn quota_card_shadow(rush: &RushTheme) -> Vec<gpui::BoxShadow> {
    let (near, drop) = if rush.is_dark { (0.3, 0.45) } else { (0.04, 0.12) };
    vec![
        gpui::BoxShadow::new(px(0.0), px(0.0), rush.float_ring()).spread_radius(px(1.0)),
        gpui::BoxShadow::new(px(0.0), px(2.0), gpui::black().opacity(near)).blur_radius(px(6.0)),
        gpui::BoxShadow::new(px(0.0), px(12.0), gpui::black().opacity(drop))
            .blur_radius(px(32.0))
            .spread_radius(px(-8.0)),
    ]
}

/// Pointer from the card's left edge to the ring, in the card's fill with the card's 1px float
/// ring on its two outer edges, so card and pointer read as one shape. It spans the card's
/// height and aims at the ring's centre (or the card's middle before the ring is laid out),
/// kept clear of the rounded corners. Its base reaches into the card to hide the card's ring.
fn quota_card_arrow(
    fill: Hsla,
    ring: Hsla,
    ring_center_y: Rc<Cell<Option<Pixels>>>,
) -> gpui::Canvas<Bounds<Pixels>> {
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, _| {
            let o = bounds.origin;
            let (d, h) = (QUOTA_ARROW_DEPTH, QUOTA_ARROW_HEIGHT);
            let half = px(h / 2.0);
            let inset = RADIUS_MD + half;
            let (top, bottom) = (bounds.top() + inset, bounds.bottom() - inset);
            let target = ring_center_y.get().unwrap_or_else(|| bounds.center().y);
            let mid = if top <= bottom { target.clamp(top, bottom) } else { bounds.center().y };
            let triangle = |tip: f32, base: f32, grow: f32, color: Hsla, window: &mut Window| {
                let mut path = PathBuilder::fill();
                path.move_to(point(o.x + px(base), mid - half - px(grow)));
                path.line_to(point(o.x + px(tip), mid));
                path.line_to(point(o.x + px(base), mid + half + px(grow)));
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
    .w(px(QUOTA_ARROW_DEPTH + 1.5))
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

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
