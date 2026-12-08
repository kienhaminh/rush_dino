pub(crate) mod avatar;
mod avatar_picker;
mod bot_form;
pub mod dev;
mod form_card;
mod helpers;
mod input_requests;
mod inspector;
mod main_name;
mod model_picker;
mod motion;
pub(crate) mod presence;
mod sidebar;
mod team_room_card;
mod transcript;
mod turn_cards;
mod view;

#[cfg(test)]
mod chat_tests;

pub use view::ChatView;
