//! An Office file as pages on their stage: macOS's converters write them, a web view shows them,
//! and one dock goes through slides, sheets and sizes. Elsewhere the file opens in its own app.

#[cfg(target_os = "macos")]
mod running;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, Keystroke, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;

use super::super::header::notice_line;
use super::{FilePage, Shown, Zoom, next_zoom, page_tools, zoom_limits, zoom_tools};
use crate::models::media::office::{Kind, Office};
use crate::models::spaces::human_size;
use crate::theme::{RushTheme, action_icon, dock, dock_gap, segmented_labeled};

pub(super) struct OfficeView {
    office: Office,
    /// The sheet shown, of a workbook.
    part: usize,
    zoom: f32,
    /// The slide being read, and how many there are.
    at: (usize, usize),
    notice_hidden: bool,
    #[cfg(target_os = "macos")]
    running: running::State,
    _quit: gpui::Subscription,
}

/// What `web_page/office.js` tells.
#[derive(Debug, Deserialize)]
#[serde(tag = "said", rename_all = "lowercase")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum Said {
    At { page: usize, pages: usize },
    Zoom { by: i8 },
}

impl OfficeView {
    pub(super) fn new(office: Office, quit: gpui::Subscription) -> Self {
        Self {
            office,
            part: 0,
            zoom: 1.0,
            at: (0, 0),
            notice_hidden: false,
            #[cfg(target_os = "macos")]
            running: Default::default(),
            _quit: quit,
        }
    }

    /// Goes on with the file as it is now, on the sheet of the same name.
    pub(super) fn changed(&mut self, office: Office) {
        let name = self.office.parts.get(self.part).map(|part| &part.name);
        self.part = office
            .parts
            .iter()
            .position(|part| Some(&part.name) == name)
            .unwrap_or(0);
        self.office = office;
        #[cfg(target_os = "macos")]
        self.running.stale();
    }

    pub(super) fn facts(&self) -> Vec<String> {
        vec![human_size(self.office.bytes)]
    }

    pub(super) fn go_to(&self, page: usize) {
        self.run(&format!("office.go({page})"));
    }

    pub(super) fn zoom(&mut self, zoom: Zoom) {
        if let Some(next) = next_zoom(self.zoom, zoom) {
            self.zoom = next;
            self.run(&format!("office.zoom({next})"));
        }
    }

    /// Keys while the page around the file has the focus. In the file itself they are its own.
    pub(super) fn key(&self, keys: &Keystroke) -> bool {
        let to = match keys.key.as_str() {
            "space" if keys.modifiers.shift => "pageup",
            "space" => "pagedown",
            key @ ("left" | "right" | "up" | "down" | "pageup" | "pagedown" | "home" | "end") => {
                key
            }
            _ => return false,
        };
        self.run(&format!("office.move(\"{to}\")"));
        true
    }

    fn run(&self, script: &str) {
        #[cfg(target_os = "macos")]
        self.running.run(script);
        #[cfg(not(target_os = "macos"))]
        let _ = script;
    }
}

impl FilePage {
    pub(super) fn render_office(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[cfg(target_os = "macos")]
        let file = self.render_running_office(rush, window, cx);
        #[cfg(not(target_os = "macos"))]
        let file = {
            let _ = window;
            None::<AnyElement>
        };
        let Shown::Office(view) = &self.viewer.shown else {
            return self.render_unread(rush, cx);
        };
        let mut tools = page_tools(view.at, ("Previous slide", "Next slide"), &rush, cx);
        if view.office.kind == Kind::Workbook && view.office.parts.len() > 1 {
            tools.push(self.sheet_tabs(view, &rush, cx));
            tools.push(dock_gap(&rush).into_any_element());
        }
        let zoom = view.zoom;
        tools.extend(zoom_tools(zoom, zoom_limits(zoom), zoom == 1.0, &rush, cx));
        div()
            .absolute()
            .size_full()
            .bg(rush.sunken)
            .children(file)
            .child(dock(tools, &rush))
            .into_any_element()
    }

    /// The names of a workbook's sheets. Many of them scroll in the dock.
    fn sheet_tabs(
        &self,
        view: &OfficeView,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = cx.entity().downgrade();
        let names = view.office.parts.iter().enumerate();
        let tabs = segmented_labeled(
            "viewer-sheets",
            names
                .map(|(at, part)| (at, part.name.clone().into()))
                .collect(),
            view.part,
            rush,
            move |to, _, cx| {
                let _ = page.update(cx, |this, cx| {
                    if let Shown::Office(view) = &mut this.viewer.shown {
                        view.part = to;
                        cx.notify();
                    }
                });
            },
        );
        div()
            .id("viewer-sheet-tabs")
            .max_w(px((self.width - 280.0).max(120.0)))
            .overflow_x_scroll()
            .child(tabs)
            .into_any_element()
    }

    /// That it is an earlier version, or what the pages show other than the file has it.
    pub(in super::super) fn office_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(notice) = self.office_version_notice(&rush, cx) {
            return Some(notice);
        }
        let Shown::Office(view) = &self.viewer.shown else {
            return None;
        };
        if view.notice_hidden || view.office.lacks.is_empty() {
            return None;
        }
        let hide = action_icon("viewer-notice-hide", KitIcon::X, "Hide").on_click(cx.listener(
            |this, _, _, cx| {
                if let Shown::Office(view) = &mut this.viewer.shown {
                    view.notice_hidden = true;
                    cx.notify();
                }
            },
        ));
        Some(notice_line(
            view.office.lacks.join(" "),
            false,
            vec![hide.into_any_element()],
            &rush,
        ))
    }
}
