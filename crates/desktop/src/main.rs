// Binary target is `RushDino` so unbundled macOS runs display "RushDino" in the Menu Bar and Dock.
#![allow(non_snake_case)]
// A release build on Windows is a GUI app: no console window opens with it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use gpui::{AppContext as _, Bounds, Styled as _, WindowBounds, WindowOptions, px, size};
use gpui_component::{Root, TitleBar};
use rushdino_desktop::theme::assets::RushAssets;

use rushdino_desktop::{
    platform::{fonts, macos, menu, vibrancy},
    runtime::browser,
    shell::{RootShell, tray},
    state::{AppState, dev as dev_state},
    theme, views,
};

struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{} {}] {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

static LOGGER: StderrLogger = StderrLogger;

fn init_logger() {
    let level = match std::env::var("RUSHDINO_DESKTOP_LOG")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "trace" => log::LevelFilter::Trace,
        "debug" => log::LevelFilter::Debug,
        "info" => log::LevelFilter::Info,
        "error" => log::LevelFilter::Error,
        "off" => log::LevelFilter::Off,
        _ => log::LevelFilter::Warn,
    };
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(level);
    }
}

fn main() {
    init_logger();
    rushdino_desktop::client::tls::init_crypto();
    if let Err(err) = browser::init_runtime() {
        log::warn!("Built-in Chromium runtime unavailable: {err}");
    }
    let app = gpui_platform::application().with_assets(RushAssets);
    // A click on the Dock icon brings a closed window back.
    app.on_reopen(tray::show_app);
    app.run(move |cx| {
        if let Err(err) = fonts::register_fonts(cx) {
            eprintln!("warning: failed to register RushDino fonts: {err}");
        }
        gpui_component::init(cx);
        markdown_editor::init(cx);
        theme::init_theme(cx);
        theme::menu::use_system_menus(cx);
        macos::apply_app_icon();
        macos::stay_responsive();
        menu::init(cx);

        let saved_dev = dev_state::load();
        if let Some(ref dev) = saved_dev {
            theme::apply_appearance(dev.appearance, None, cx);
        }

        let app_state = cx.new(AppState::new);
        views::links::init(app_state.downgrade(), cx);
        let quit_state = app_state.downgrade();
        cx.on_app_quit(move |cx| {
            rushdino_desktop::client::cache::staging::finish_before_quit();
            let _ = quit_state.update(cx, |state, _| state.shutdown());
            browser::shutdown();
            async {}
        })
        .detach();

        let bounds = saved_dev
            .and_then(|d| d.window_bounds)
            .and_then(dev_state::to_gpui_bounds)
            .unwrap_or_else(|| Bounds::centered(None, size(px(1240.0), px(820.0)), cx));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.0), px(600.0))),
            app_id: Some(macos::APP_BUNDLE_ID.to_owned()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(macos::APP_NAME.into()),
                traffic_light_position: Some(rushdino_desktop::shell::TRAFFIC_LIGHTS_ORIGIN),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };

        let bar_state = app_state.clone();
        let window = cx
            .open_window(options, move |window, cx| {
                vibrancy::enable(window, cx);
                let shell = cx.new(|cx| RootShell::new(app_state.clone(), window, cx));
                // `Root` paints the theme background; the shell paints every pixel itself.
                cx.new(|cx| {
                    Root::new(shell, window, cx)
                        .bg(gpui::transparent_black())
                        .font_weight(fonts::UI_BODY_WEIGHT)
                        .font_features(fonts::ui_font_features())
                })
            })
            .expect("failed to open RushDino desktop window");
        tray::init(bar_state, window.into(), cx);
    });
}
