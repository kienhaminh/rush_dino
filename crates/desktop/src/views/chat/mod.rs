pub(crate) mod avatar;
mod avatar_picker;
mod bot_editor;
mod bot_form;
mod bubbles;
mod cli_intent;
pub(crate) mod client_request;
pub mod dev;
mod helpers;
mod input_requests;
mod inspector;
mod main_name;
pub(crate) mod message_row;
mod model_picker;
mod motion;
pub(crate) mod paused_run;
mod personality;
pub(crate) mod presence;
pub(crate) mod roster;
pub mod routines;
mod team_line;
pub mod telegram;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub(crate) use helpers::{
    format_day_label_with_today, is_human, is_visible_peer_chat_item,
    legacy_operator_board_wake_ids, renderable_message_markdown,
};
pub(crate) use transcript::render_day_divider;
pub(crate) use turn_cards::{build_markdown_style, parse_operator_message};
pub use view::ChatView;
#[cfg(any(test, feature = "visual-snapshot"))]
pub use view::{inspector_render_count, reset_chat_render_counts, transcript_render_count};

/// Render a persisted reply through the production transcript presentation in native fixtures.
#[cfg(feature = "visual-snapshot")]
pub fn fixture_reply(message: &crate::models::ChatMessage, cx: &gpui::App) -> gpui::AnyElement {
    use crate::theme::ActiveRushTheme as _;
    let rush = *cx.rush_theme();
    turn_cards::render_assistant_markdown_bubble(
        "fixture-reply".into(),
        "fixture-copy".into(),
        helpers::renderable_message_markdown(message).into(),
        rush,
        turn_cards::build_markdown_style(&rush),
        None,
    )
}

#[cfg(feature = "visual-snapshot")]
pub fn fixture_reply_markdown(message: &crate::models::ChatMessage) -> String {
    helpers::renderable_message_markdown(message)
}

/// Present a group message with the same bubble, alignment and Markdown behavior as a direct chat.
/// `on_send` posts a widget's send button text to the group. The menu bar shows Dino's replies
/// the same way.
pub(crate) fn group_bubble(
    id: &str,
    body: &str,
    is_user: bool,
    on_send: crate::native_ui::renderer::ActionHandler,
    cx: &gpui::App,
) -> gpui::AnyElement {
    use crate::theme::ActiveRushTheme as _;
    let rush = *cx.rush_theme();
    if is_user {
        turn_cards::render_direct_operator_message(
            format!("group-user-msg-{id}").into(),
            body.to_owned().into(),
            false,
            rush,
        )
    } else {
        turn_cards::render_direct_bot_reply(
            format!("group-message-{id}").into(),
            format!("group-copy-{id}").into(),
            body.to_owned().into(),
            rush,
            turn_cards::build_markdown_style(&rush),
            Some(on_send),
        )
    }
}
