pub mod app_menu;
pub mod assets;
pub mod brand_logos;
pub mod browser;
pub mod client;
pub mod content_render;
pub mod desktop_install;
pub mod desktop_updates;
pub mod dev_state;
pub mod exports;
pub mod fonts;
pub mod frame_render;
pub mod glass;
pub mod macos_app;
pub mod menu_bar;
pub mod models;
pub mod native_ui;
pub mod operator_avatar;
pub mod shell;
pub mod state;
pub mod theme;
#[cfg(target_os = "macos")]
mod toolbar_glass;
pub mod updates;
pub mod vibrancy;
pub mod views;
pub mod web_page;

#[cfg(test)]
mod design_rules_tests;
