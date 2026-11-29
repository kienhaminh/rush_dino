use gpui::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_component::{Root, TitleBar};
use gpui_kit_assets::AllAssets;

use rushdino_desktop::{dev_state, fonts, shell::RootShell, state::AppState, theme};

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
    gpui_platform::application()
        .with_assets(AllAssets)
        .run(move |cx| {
            if let Err(err) = fonts::register_fonts(cx) {
                eprintln!("warning: failed to register RushDino fonts: {err}");
            }
            gpui_component::init(cx);
            theme::init_theme(cx);

            let saved_dev = dev_state::load();
            if let Some(ref dev) = saved_dev {
                theme::apply_appearance(dev.appearance, None, cx);
            }

            let app_state = cx.new(AppState::new);
            let quit_state = app_state.downgrade();
            cx.on_app_quit(move |cx| {
                let _ = quit_state.update(cx, |state, _| state.shutdown());
                async {}
            })
            .detach();

            let bounds = saved_dev
                .and_then(|d| d.window_bounds)
                .and_then(dev_state::to_gpui_bounds)
                .unwrap_or_else(|| Bounds::centered(None, size(px(1240.0), px(820.0)), cx));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..TitleBar::window_options()
            };

            cx.open_window(options, move |window, cx| {
                let shell = cx.new(|cx| RootShell::new(app_state.clone(), window, cx));
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .expect("failed to open RushDino desktop window");
        });
}
