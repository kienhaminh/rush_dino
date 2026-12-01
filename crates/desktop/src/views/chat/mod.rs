mod approval_card;
pub(crate) mod avatar;
mod composer;
pub mod dev;
mod form_card;
mod helpers;
mod input_requests;
mod inspector;
mod model_picker;
mod sidebar;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub use view::ChatView;
