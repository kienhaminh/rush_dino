//! A chat attachment owns a window, independent of the page open in My Space.
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Focusable as _, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window,
    WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, TitleBar, v_flex};

use super::{FilePage, Leave, LeaveNow};
use crate::{
    models::spaces::{canonical_space_id, file_name, space_relative_path},
    platform::menu::{CloseWindow, Minimize, Zoom},
    state::{AppState, NavSection},
    theme::ActiveRushTheme as _,
    views::chat::ChatView,
};

pub(super) struct Panel {
    pub open: bool,
    pub reading: bool,
    pub history: bool,
    pub thread: Option<Entity<ChatView>>,
}

#[derive(Default)]
struct Windows(Vec<(gpui::WindowId, WeakEntity<FilePage>)>);
impl Global for Windows {}

fn pages(cx: &App) -> impl Iterator<Item = Entity<FilePage>> + '_ {
    cx.try_global::<Windows>()
        .into_iter()
        .flat_map(|w| w.0.iter())
        .filter_map(|(_, page)| page.upgrade())
}

pub(super) fn register(window: &Window, cx: &mut Context<FilePage>) {
    let page = cx.weak_entity();
    let windows = &mut cx.default_global::<Windows>().0;
    windows.retain(|(_, w)| w.upgrade().is_some());
    windows.push((window.window_handle().window_id(), page));
}

pub(crate) fn is_artifact_window(window: &Window, cx: &App) -> bool {
    cx.try_global::<Windows>().is_some_and(|w| {
        w.0.iter()
            .any(|(id, _)| *id == window.window_handle().window_id())
    })
}

/// Ask each edited window before forwarding Quit to the main window.
pub(crate) fn check_artifact_edits(cx: &mut App) -> bool {
    let dirty = pages(cx).find(|p| p.read(cx).unsaved(cx));
    let Some(page) = dirty else { return false };
    let handle = page.read(cx).window_handle;
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            window.activate_window();
            page.update(cx, |page, cx| page.leave(Leave::Quit, window, cx));
        });
    });
    true
}

impl FilePage {
    /// Canvas and Slides share the right column with the properties inspector.
    pub(super) fn reveal_artifact_thread(&mut self) {
        if let Some(panel) = &mut self.artifact {
            panel.open = true;
            panel.history = false;
            if self.kind.holds_frames() {
                self.canvas_editor.panel = super::canvas::Panel::Team;
                self.canvas_editor.open = Some(true);
            }
        }
    }
}

pub(crate) fn open_artifact(
    state: Entity<AppState>,
    space: &str,
    path: &str,
    cx: &mut App,
) -> bool {
    let space = canonical_space_id(space);
    let app = state.read(cx);
    let kind = app.file_kind(space, path);
    if !space_relative_path(path) || !app.plugins.file_enabled(kind) || !kind.opens_as_page() {
        return false;
    }
    let direct = app.active_section == NavSection::Chat;
    let existing = pages(cx).find(|p| {
        let page = p.read(cx);
        page.app_state == state
            && page.connection == app.server_identity()
            && page.space_id == space
            && page.path == path
    });
    if let Some(page) = existing {
        let handle = page.read(cx).window_handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                page.update(cx, |page, cx| {
                    page.reveal_artifact_thread();
                    cx.notify();
                });
            });
        });
        return true;
    }
    let title = file_name(path).to_owned();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1240.), px(780.)),
            cx,
        ))),
        window_min_size: Some(size(px(720.), px(480.))),
        app_id: Some(crate::platform::macos::APP_BUNDLE_ID.to_owned()),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.clone().into()),
            traffic_light_position: Some(crate::shell::TRAFFIC_LIGHTS_ORIGIN),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    cx.open_window(options, move |window, cx| {
        let thread = direct.then(|| cx.new(|cx| ChatView::thread(state.clone(), window, cx)));
        let page = cx.new(|cx| {
            FilePage::build(
                state,
                space.to_owned(),
                path.to_owned(),
                kind,
                Some(Panel {
                    open: true,
                    reading: true,
                    history: false,
                    thread,
                }),
                window,
                cx,
            )
        });
        let weak = page.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(page) = weak.upgrade()
                && page.read(cx).unsaved(cx)
            {
                page.update(cx, |page, cx| page.leave(Leave::Window, window, cx));
                return false;
            }
            true
        });
        window.focus(&page.focus_handle(cx), cx);
        let view = cx.new(|cx| {
            let left = cx.subscribe_in(&page, window, |_, _, event: &LeaveNow, window, cx| {
                window.remove_window();
                if event.0 == Leave::Quit {
                    cx.defer(|cx| {
                        if !check_artifact_edits(cx) && !crate::shell::tray::quit(cx) {
                            cx.quit();
                        }
                    });
                }
            });
            ArtifactWindow {
                page,
                title,
                _left: left,
            }
        });
        cx.new(|cx| {
            Root::new(view, window, cx)
                .font_weight(crate::platform::fonts::UI_BODY_WEIGHT)
                .font_features(crate::platform::fonts::ui_font_features())
        })
    })
    .is_ok()
}

struct ArtifactWindow {
    page: Entity<FilePage>,
    title: String,
    _left: Subscription,
}

impl Render for ArtifactWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        v_flex()
            .size_full()
            .bg(rush.canvas)
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                this.page
                    .update(cx, |page, cx| page.leave(Leave::Window, window, cx))
            }))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .children(crate::shell::window_titlebar(self.title.clone(), cx))
            .child(self.page.clone())
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use super::*;

    #[gpui::test]
    fn artifact_opens_once_without_replacing_the_session(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            let state = cx.new(|_| AppState::new_idle());
            crate::views::links::init(state.downgrade(), cx);
            let href = "rushdino://space/personal/Plan.md";
            crate::views::links::open_message_link(href, cx);
            let page = pages(cx).next().expect("artifact window");
            assert!(
                page.read(cx)
                    .artifact
                    .as_ref()
                    .is_some_and(|panel| panel.open
                        && panel.reading
                        && !panel.history
                        && panel.thread.is_some())
            );
            assert!(state.read(cx).open_file_page.is_none());
            assert_eq!(state.read(cx).active_section, NavSection::Chat);
            crate::views::links::open_message_link(href, cx);
            assert_eq!(pages(cx).count(), 1);
            for name in [
                "Map.png",
                "Book.pdf",
                "Demo.slides",
                "Plan.canvas",
                "Mix.song",
                "Film.rdvideo",
                "Clip.mp4",
                "Sound.wav",
                "Data.csv",
                "Code.swift",
                "Deck.pptx",
            ] {
                if !crate::models::spaces::FileKind::from_name(name).opens_as_page() {
                    continue;
                }
                let href = format!("rushdino://space/personal/{name}");
                crate::views::links::open_message_link(&href, cx);
                let file = pages(cx)
                    .find(|p| p.read(cx).path == name)
                    .unwrap_or_else(|| panic!("{name}"));
                file.update(cx, |page, cx| {
                    assert!(page.panel(cx).open, "{name}");
                    assert!(page.artifact.as_ref().unwrap().thread.is_some(), "{name}");
                    if page.kind.holds_frames() {
                        assert_eq!(page.canvas_editor.panel, super::super::canvas::Panel::Team);
                    }
                });
            }
            assert!(state.read(cx).open_file_page.is_none());
            assert_eq!(state.read(cx).active_section, NavSection::Chat);
            assert!(!check_artifact_edits(cx));
        });
        cx.run_until_parked();
    }
}
