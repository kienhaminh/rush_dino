mod artifact_card;
pub(crate) mod avatar;
mod avatar_picker;
mod bot_editor;
mod bot_form;
mod bot_name;
mod bubbles;
mod helpers;
mod inspector;
mod instructions;
pub(crate) mod message_row;
mod model_picker;
mod motion;
pub(crate) mod presence;
pub(crate) mod roster;
pub mod routines;
pub mod trace;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub(crate) use helpers::{is_human, renderable_message_markdown};
pub(crate) use turn_cards::parse_operator_message;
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
    )
}

#[cfg(feature = "visual-snapshot")]
pub fn fixture_reply_markdown(message: &crate::models::ChatMessage) -> String {
    helpers::renderable_message_markdown(message)
}
