use gpui::{
    Anchor, AnyElement, App, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, SharedString, Styled, Window, canvas, div, point, prelude::FluentBuilder as _, px,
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
use std::f32::consts::TAU;

use crate::brand_logos::render_provider_logo;
use crate::models::{ConversationRun, SubscriptionMetrics};
use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};
use crate::views::settings::usage::{
    QuotaTone, format_remaining_percent, format_reset_timestamp, quota_bar_tone,
    quota_window_label,
};

/// Outer rail width.
pub const RAIL_WIDTH: gpui::Pixels = px(48.0);
/// Rail items: 32px squares with `md` corners.
const RAIL_ITEM_SIZE: gpui::Pixels = px(32.0);
const RAIL_ITEM_RADIUS: gpui::Pixels = RADIUS_MD;

/// Renders the left `chrome` navigation rail:
/// Home (`House`), Board (`Columns3`), Spaces (`Boxes`), divider + enabled Space shortcuts, and
/// bottom-pinned per-provider quota rings + Settings (`SlidersHorizontal`) with status dot.
pub fn render_rail(app_state: &Entity<AppState>, _window: &mut Window, cx: &App) -> AnyElement {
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
            let icon_hint = space.screens.first().map(|s| s.icon.as_str()).unwrap_or("");
            let icon = if icon_hint == "code" || space.id == "build" || space.id == "coding" {
                KitIcon::CodeXml
            } else if icon_hint == "file" || space.id == "office" {
                KitIcon::BriefcaseBusiness
            } else if icon_hint == "search" || space.id == "research" {
                KitIcon::ZoomIn
            } else if icon_hint == "palette" || space.id == "design" {
                KitIcon::Palette
            } else if space.id == "music" {
                KitIcon::Music
            } else {
                KitIcon::Boxes
            };
            let label = space
                .screens
                .first()
                .map(|s| s.label.clone())
                .unwrap_or_else(|| capitalize(&space.id));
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

    v_flex()
        .id("nav-rail")
        .w(RAIL_WIDTH)
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        // The first button's centre lines up with the page header rows below the window
        // header row.
        .pt_2()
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
                    matches!(active_section, NavSection::Chat | NavSection::Team),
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
                .child(quota_ring(ring_value, ring_color, rush.selection))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(center_mark),
                ),
        );

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            HoverCard::new(SharedString::from(format!("rail-quota-card-{}", sub.profile_id)))
                .anchor(Anchor::LeftCenter)
                .appearance(false)
                .trigger(button)
                .content(move |_, _, cx| quota_card(&card_sub, *cx.rush_theme())),
        )
        .into_any_element()
}

/// Width of the quota hover card (mock `.rqc`).
const QUOTA_CARD_WIDTH: f32 = 200.0;
/// Room around the card for its `shadowFloat`, which the hover layer would otherwise clip.
const QUOTA_CARD_SHADOW_ROOM: f32 = 16.0;

/// Quota hover card beside a rail ring: a left-pointing arrow at the ring, then the profile
/// name and, per quota window, its remaining share, a bar and when it resets.
fn quota_card(sub: &SubscriptionMetrics, rush: RushTheme) -> AnyElement {
    let using_credits = sub.is_using_credits();
    let mut card = v_flex()
        .w(px(QUOTA_CARD_WIDTH))
        .gap(px(10.0))
        .pt(px(10.0))
        .px_3()
        .pb_3()
        .rounded(RADIUS_MD)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(sub.profile_name.clone()),
        );
    if using_credits {
        card = card.child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.attention)
                .child("Using credits"),
        );
    }
    for window in &sub.windows {
        let remaining = window.remaining_percent();
        let tone = quota_bar_tone(window, using_credits);
        let value = remaining.map_or_else(
            || "Unavailable".to_owned(),
            |r| format!("{} left", format_remaining_percent(r)),
        );
        let ratio = remaining.map_or(0.0, |r| (r as f32 / 100.0).clamp(0.0, 1.0));
        card = card.child(
            v_flex()
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .child(
                            div()
                                .text_color(rush.text_muted)
                                .child(quota_window_label(&window.label)),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(match tone {
                                    QuotaTone::Attention => rush.attention,
                                    QuotaTone::Danger => rush.danger,
                                    QuotaTone::Normal => rush.text,
                                })
                                .child(value),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .mt_1()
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
                                .mt(px(3.0))
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .text_color(rush.text_subtle)
                                .child(reset),
                        )
                    },
                ),
        );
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
        .pl_1()
        .py(px(QUOTA_CARD_SHADOW_ROOM))
        .pr(px(QUOTA_CARD_SHADOW_ROOM))
        .child(quota_card_arrow(rush.raised))
        .child(card)
        .into_any_element()
}

/// 6×12 triangle pointing left at the ring, in the card's own fill.
fn quota_card_arrow(color: Hsla) -> impl IntoElement {
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, _| {
            let o = bounds.origin;
            let mut path = PathBuilder::fill();
            path.move_to(point(o.x + px(6.0), o.y));
            path.line_to(point(o.x, o.y + px(6.0)));
            path.line_to(point(o.x + px(6.0), o.y + px(12.0)));
            path.close();
            if let Ok(built) = path.build() {
                window.paint_path(built, color);
            }
        },
    )
    .w(px(6.0))
    .h(px(12.0))
    .flex_shrink_0()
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
