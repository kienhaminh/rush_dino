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
    BotAvatarShape, ResolvedBotAvatar, avatar_silhouette, render_avatar_preview, render_bot_avatar,
    resolve_bot_avatar, resolve_shown_avatar,
};
use crate::models::AgentSummary;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, BOT_AVATAR_COLORS, RADIUS_MD, RADIUS_PILL, TYPE_MICRO, TYPE_SECONDARY,
    floating_surface, ghost_button, hex,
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
    cx: &App,
) -> AnyElement {
    if agent.is_none_or(|a| a.space_owner.is_some()) {
        return render_bot_avatar(agent, bot_id, size, cx);
    }
    let face = resolve_shown_avatar(agent, bot_id);
    let avatar = render_avatar_preview(face, size, cx);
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
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .invisible()
                        .group_hover("avatar-edit", |s| s.visible())
                        .child(avatar_silhouette(
                            face.shape,
                            size,
                            gpui::black().opacity(0.5),
                        ))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(KitIcon::Pencil)
                                        .size(px(20.0))
                                        .text_color(gpui::white()),
                                ),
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
        let agent = app.agents.iter().find(|a| a.id == bot_id);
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
                        .w(px(48.0))
                        .h(px(48.0))
                        .px_0()
                        .rounded(RADIUS_MD)
                        .when(selected, |b| b.border_1().border_color(rush.accent))
                        .disabled(saving)
                        .tooltip(shape.as_str())
                        .on_click(move |_, _, cx| save_avatar(&state, &id, preview, cx))
                        .child(render_avatar_preview(preview, 34.0, cx)),
                );
            }
            shapes = shapes.child(line);
        }
        let mut colors = v_flex().gap_1();
        for (row_index, row) in BOT_AVATAR_COLORS.chunks(6).enumerate() {
            let mut line = h_flex().gap_1();
            for (column, color) in row.iter().enumerate() {
                let mut preview = current;
                preview.color = color;
                let state = state.clone();
                let id = bot_id.clone();
                line = line.child(
                    ghost_button(("avatar-color", row_index * 6 + column))
                        .w(px(30.0))
                        .h(px(30.0))
                        .px_0()
                        .rounded(RADIUS_PILL)
                        .when(current.color.id == color.id, |b| {
                            b.border_1().border_color(rush.accent)
                        })
                        .disabled(saving)
                        .tooltip(color.id)
                        .on_click(move |_, _, cx| save_avatar(&state, &id, preview, cx))
                        .child(
                            div()
                                .size(px(20.0))
                                .rounded(RADIUS_PILL)
                                .bg(hex(color.paint(rush.is_dark).fill)),
                        ),
                );
            }
            colors = colors.child(line);
        }
        let mut reset = resolve_bot_avatar(&bot_id, None);
        reset.expression = current.expression;
        let reset_state = state.clone();
        let reset_id = bot_id.clone();
        floating_surface(v_flex().w(px(220.0)).p_3().gap_2(), &rush)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child("Bot"),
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
            .child(colors)
            .when(saving, |el| {
                el.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Saving…"),
                )
            })
            .when_some(error, |el, error| {
                el.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(error),
                )
            })
    })
    .into_any_element()
}
