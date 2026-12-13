pub(crate) mod avatar;
mod avatar_picker;
mod bot_editor;
mod bot_form;
pub(crate) mod client_request;
pub mod dev;
mod form_card;
mod helpers;
mod input_requests;
mod inspector;
mod main_name;
mod model_picker;
mod motion;
mod personality;
pub(crate) mod presence;
pub(crate) mod roster;
mod team_room_card;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub use view::ChatView;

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
    )
}

#[cfg(feature = "visual-snapshot")]
pub fn fixture_reply_markdown(message: &crate::models::ChatMessage) -> String {
    helpers::renderable_message_markdown(message)
}
