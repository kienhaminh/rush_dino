use gpui::{
    Anchor, AnyElement, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon,
    button::{ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    popover::Popover,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::json;

use super::avatar::{
    BotAvatarShape, ResolvedBotAvatar, render_avatar_preview, resolve_bot_avatar,
    resolve_shown_avatar,
};
use super::presence::{BotPresence, render_presence_avatar, repaint_after, settle_presence};
use crate::models::AgentSummary;
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, BOT_AVATAR_COLORS, RADIUS_MD, RADIUS_PILL, TYPE_MICRO, TYPE_SECONDARY,
    floating_surface, ghost_button,
};

fn save_avatar(state: &Entity<AppState>, bot_id: &str, avatar: ResolvedBotAvatar, cx: &mut App) {
    let bot_id = bot_id.to_owned();
    let value = json!({"shape": avatar.shape.as_str(), "color": avatar.color.id, "expression": avatar.expression.as_str()});
    state.update(cx, |state, cx| state.update_bot_avatar(bot_id, value, cx));
}

pub(super) fn avatar_picker(
    state: Entity<AppState>,
    agent: Option<&AgentSummary>,
    bot_id: &str,
    size: f32,
    cx: &mut gpui::Context<super::ChatView>,
) -> AnyElement {
    let app = state.read(cx);
    let raw = if bot_id == "main" {
        BotPresence::of_main(app, agent)
    } else if let Some(agent) = agent {
        let processing = app
            .team_activity
            .iter()
            .chain(app.direct_bot_messages.iter())
            .any(|m| m.to_agent == bot_id && matches!(m.state.as_str(), "pending" | "processing"));
        BotPresence::of_peer(agent, processing)
    } else {
        BotPresence::Idle
    };
    let (presence, wake) = settle_presence(&format!("inspector:{bot_id}"), raw);
    let work = if bot_id == "main" {
        super::presence::Work::main(app)
    } else {
        Default::default()
    };
    let avatar =
        render_presence_avatar("inspector-face", agent, bot_id, size, presence, work, false);
    repaint_after(wake, cx);
    if agent.is_none() {
        return avatar;
    }
    let trigger = ghost_button("inspector-avatar-edit")
        .custom(ButtonCustomVariant::new(cx))
        .w(px(size))
        .h(px(size))
        .px_0()
        .rounded(RADIUS_PILL)
        .tooltip("Edit avatar")
        .child(
            div()
                .group("avatar-edit")
                .relative()
                .size(px(size))
                .child(avatar)
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(px(26.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .invisible()
                        .group_hover("avatar-edit", |s| s.visible())
                        .rounded(RADIUS_PILL)
                        .bg(cx.rush_theme().item)
                        .child(
                            Icon::new(KitIcon::Pencil)
                                .size(crate::theme::ICON_MD)
                                .text_color(cx.rush_theme().text),
                        ),
                ),
        );
    let bot_id = bot_id.to_owned();
    Popover::new(SharedString::from(format!(
        "inspector-avatar-popover-{bot_id}"
    )))
    .anchor(Anchor::TopCenter)
    .appearance(false)
    .trigger(trigger)
    .content(move |_, _, cx| {
        let rush = cx.rush_theme().bot_avatar_picker();
        let app = state.read(cx);
        let agent = app.agents.iter().find(|a| a.matches_id(&bot_id));
        let current = resolve_shown_avatar(agent, &bot_id);
        let saving = app.avatar_saving.is_some();
        let error = app
            .avatar_error
            .as_ref()
            .filter(|(id, _)| id == &bot_id)
            .map(|(_, text)| text.clone());
        let mut shapes = v_flex().gap_1();
        for (row_index, row) in BotAvatarShape::ALL.chunks(4).enumerate() {
            let mut line = h_flex().gap_1();
            for (column, &shape) in row.iter().enumerate() {
                let mut preview = current;
                preview.shape = shape;
                let state = state.clone();
                let id = bot_id.clone();
                let selected = current.shape == shape;
                line = line.child(
                    ghost_button(("avatar-shape", row_index * 4 + column))
                        .w(px(72.0))
                        .h(px(56.0))
                        .px_0()
                        .rounded(RADIUS_MD)
                        .when(selected, |b| b.border_1().border_color(rush.accent))
                        .disabled(saving)
                        .tooltip(shape.name())
                        .on_click(move |_, _, cx| save_avatar(&state, &id, preview, cx))
                        .child(render_avatar_preview(preview, 50.0, cx)),
                );
            }
            shapes = shapes.child(line);
        }
        let mut colors = v_flex().gap_1();
        for (row_index, row) in BOT_AVATAR_COLORS.chunks(8).enumerate() {
            let mut line = h_flex().gap_1();
            for (column, color) in row.iter().enumerate() {
                let mut preview = current;
                preview.color = color;
                let state = state.clone();
                let id = bot_id.clone();
                line = line.child(
                    ghost_button(("avatar-color", row_index * 8 + column))
                        .w(px(34.0))
                        .h(px(36.0))
                        .px_0()
                        .rounded(RADIUS_MD)
                        .when(current.color.id == color.id, |b| {
                            b.border_1().border_color(rush.accent)
                        })
                        .disabled(saving)
                        .tooltip(color.id)
                        .on_click(move |_, _, cx| save_avatar(&state, &id, preview, cx))
                        .child(render_avatar_preview(preview, 30.0, cx)),
                );
            }
            colors = colors.child(line);
        }
        let mut reset = resolve_bot_avatar(&bot_id, None);
        reset.expression = current.expression;
        let reset_state = state.clone();
        let reset_id = bot_id.clone();
        floating_surface(v_flex().w(px(328.0)).p_3().gap_2(), &rush)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(current.shape.name()),
                    )
                    .child(
                        ghost_button("avatar-reset")
                            .disabled(saving)
                            .on_click(move |_, _, cx| {
                                save_avatar(&reset_state, &reset_id, reset, cx)
                            })
                            .child("Reset"),
                    ),
            )
            .child(shapes)
            .child(
                h_flex()
                    .justify_between()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child("Skin color")
                    .child(div().text_color(rush.text_muted).child(current.color.id)),
            )
            .child(colors)
            .when(saving, |el| {
                el.child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Saving…"),
                )
            })
            .when_some(error, |el, error| {
                el.child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(error),
                )
            })
    })
    .into_any_element()
}
