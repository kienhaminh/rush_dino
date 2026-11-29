use gpui::{
    AnyElement, App, Entity, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, Placement, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    progress::ProgressCircle,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::brand_logos::render_provider_logo;
use crate::models::{ConversationRun, SubscriptionMetrics};
use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, RADIUS_PILL};

/// Outer rail width matching `web/src/styles/shell.css` (`--rail-width: 48px`).
pub const RAIL_WIDTH: gpui::Pixels = px(48.0);
const RAIL_ITEM_RADIUS: gpui::Pixels = px(8.0);

/// Renders the left `chrome` navigation rail matching `WorkspaceRail.tsx`:
/// Home (`House`), Spaces (`Boxes`), divider + enabled Space shortcuts, and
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
        ServerStatus::Stopped => Some(rush.icon),
    };
    let settings_tooltip = match &state.server_status {
        ServerStatus::Ready(_) if state.feed_error.is_none() => "Settings · Connected",
        ServerStatus::Ready(_) => "Settings · Feed reconnecting",
        ServerStatus::Starting => "Settings · Starting",
        ServerStatus::Error(_) => "Settings · Connection error",
        ServerStatus::Stopped => "Settings · Stopped",
    };

    let enabled_spaces: Vec<(String, String, KitIcon)> = state
        .spaces
        .iter()
        .filter(|space| space.installed && space.enabled)
        .map(|space| {
            let icon_hint = space
                .screens
                .first()
                .map(|s| s.icon.as_str())
                .unwrap_or("");
            let icon = if icon_hint == "code" || space.id == "build" || space.id == "coding" {
                KitIcon::CodeXml
            } else if icon_hint == "file" || space.id == "office" {
                KitIcon::FileText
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
        .bg(rush.chrome)
        .items_center()
        .justify_between()
        .pt_1()
        .pb_3()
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
                    "Home".into(),
                    matches!(active_section, NavSection::Chat | NavSection::Team),
                    chat_dot,
                    cx,
                ))
                .child(rail_nav_item(
                    app_state.clone(),
                    "rail-nav-spaces",
                    NavSection::Spaces,
                    KitIcon::Boxes,
                    "Spaces".into(),
                    active_section == NavSection::Spaces,
                    None,
                    cx,
                ))
                .when(!enabled_spaces.is_empty(), |this| {
                    this.child(
                        div()
                            .w(px(20.0))
                            .h(px(1.0))
                            .my_1()
                            .bg(rush.hair2),
                    )
                    .children(enabled_spaces.into_iter().map(|(space_id, label, icon)| {
                        rail_space_shortcut(app_state.clone(), space_id, label, icon, cx)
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
    tooltip: SharedString,
    selected: bool,
    dot: Option<Hsla>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let variant = if selected {
        ButtonCustomVariant::new(cx)
            .color(rush.canvas)
            .foreground(rush.text)
            .hover(rush.canvas)
            .active(rush.selection)
    } else {
        ButtonCustomVariant::new(cx)
            .color(gpui::transparent_black())
            .foreground(rush.icon)
            .hover(rush.hover)
            .active(rush.press)
    };

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .rounded(RAIL_ITEM_RADIUS)
                .when(selected, |this| this.border_1().border_color(rush.hair2))
                .child(
                    Button::new(button_id)
                        .custom(variant)
                        .w(px(32.0))
                        .h(px(32.0))
                        .p_0()
                        .rounded(RAIL_ITEM_RADIUS)
                        .tooltip(tooltip)
                        .tooltip_placement(Placement::Right)
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |s, cx| s.navigate(section, cx));
                        })
                        .child(Icon::new(icon).size(px(17.0))),
                )
                .when_some(dot, |this, dot_color| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .size(px(6.0))
                            .rounded(RADIUS_PILL)
                            .bg(dot_color),
                    )
                }),
        )
        .into_any_element()
}

fn rail_space_shortcut(
    app_state: Entity<AppState>,
    space_id: String,
    label: String,
    icon: KitIcon,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let variant = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.icon)
        .hover(rush.hover)
        .active(rush.press);
    let btn_id = SharedString::from(format!("rail-space-{space_id}"));
    let tip = SharedString::from(format!("Open {label} Space in Browser"));

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            Button::new(btn_id)
                .custom(variant)
                .w(px(32.0))
                .h(px(32.0))
                .p_0()
                .rounded(RAIL_ITEM_RADIUS)
                .tooltip(tip)
                .tooltip_placement(Placement::Right)
                .on_click(move |_, _, cx| {
                    let route = format!("/spaces/{space_id}");
                    app_state.update(cx, |s, cx| s.open_web_workspace(route, cx));
                })
                .child(Icon::new(icon).size(px(17.0))),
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

    let tooltip: SharedString = if using_credits {
        format!("{}: Using credits · Weekly 0% remaining", sub.profile_name).into()
    } else if let Some((five, weekly)) = sub.split_quota() {
        format!(
            "{}: Session {:.0}% · Weekly {:.0}% remaining",
            sub.profile_name, five, weekly
        )
        .into()
    } else {
        format!("{}: {:.0}% remaining", sub.profile_name, remaining).into()
    };

    let variant = ButtonCustomVariant::new(cx)
        .color(if using_credits {
            rush.attention_surface
        } else {
            gpui::transparent_black()
        })
        .foreground(inner_fg)
        .hover(rush.hover)
        .active(rush.press);

    let state = app_state.clone();
    let btn_id = SharedString::from(format!("rail-quota-{}", sub.profile_id));
    let ring_id = SharedString::from(format!("rail-ring-{}", sub.profile_id));

    let center_mark = render_provider_logo(&sub.provider, 13.0, cx).unwrap_or_else(|| {
        div()
            .text_size(px(9.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(inner_fg)
            .child(inner_label)
            .into_any_element()
    });

    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .child(
            Button::new(btn_id)
                .custom(variant)
                .w(px(34.0))
                .h(px(34.0))
                .p_0()
                .rounded(RADIUS_PILL)
                .tooltip(tooltip)
                .tooltip_placement(Placement::Right)
                .on_click(move |_, _, cx| {
                    state.update(cx, |s, cx| {
                        s.navigate_settings(SettingsSectionKind::Providers, cx);
                    });
                })
                .child(
                    div()
                        .relative()
                        .size(px(26.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            ProgressCircle::new(ring_id)
                                .value(ring_value)
                                .color(ring_color)
                                .with_size(gpui_component::Size::Large),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(center_mark),
                        ),
                ),
        )
        .into_any_element()
}

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
