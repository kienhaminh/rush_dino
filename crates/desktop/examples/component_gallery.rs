//! Interactive component review, isolated from saved accounts, preferences and server state.
//! Run with `cargo run --example component_gallery`.
mod gallery;
use gpui::{AppContext as _, Bounds, Styled as _, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use rushdino_desktop::{app_menu, assets::RushAssets, fonts, theme};

fn main() {
    gpui_platform::application()
        .with_assets(RushAssets)
        .run(|cx| {
            fonts::register_fonts(cx).expect("load desktop fonts");
            gpui_component::init(cx);
            theme::init_theme(cx);
            app_menu::init(cx);
            let bounds = Bounds::centered(None, size(px(980.), px(740.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(800.), px(540.))),
                    ..Default::default()
                },
                |window, cx| {
                    window.set_window_title("RushDino — Component gallery");
                    rushdino_desktop::vibrancy::enable(window, cx);
                    let page = cx.new(|cx| gallery::Gallery::new(0, window, cx));
                    cx.new(|cx| {
                        Root::new(page, window, cx)
                            .bg(gpui::transparent_black())
                            .font_weight(fonts::UI_BODY_WEIGHT)
                            .font_features(fonts::ui_font_features())
                    })
                },
            )
            .expect("open gallery");
            cx.activate(true);
        });
}
