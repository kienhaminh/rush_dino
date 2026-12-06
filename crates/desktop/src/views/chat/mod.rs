pub(crate) mod avatar;
mod avatar_picker;
mod bot_form;
mod composer;
pub mod dev;
mod form_card;
mod helpers;
mod input_requests;
mod inspector;
mod model_picker;
mod motion;
mod presence;
mod sidebar;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub use view::ChatView;
