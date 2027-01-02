//! Brain page: installed skills (`/api/skills`) with search and a slide-out inspector.
//! Rules live in `crate::models::brain`; data lives on `AppState::brain` (see `load`).

mod load;
mod parts;
mod skills;

use std::collections::HashSet;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled,
    Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState},
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::brain::{EscapeStep, escape_step};
use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::shell::{HEADER_EDGE_INSET, WINDOW_HEADER_HEIGHT, header_icon_button, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RushTheme, TYPE_MICRO, side_panel_share, toolbar_search, toolbar_title,
};

/// Inspector width (mock `.br-ins`).
pub(super) const INSPECTOR_WIDTH: f32 = 324.0;
/// Below this window width the inspector floats over the list instead of taking a column.
const INSPECTOR_DOCK_MIN: f32 = 1100.0;

/// What the inspector shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Selected {
    /// A skill, by name.
    Skill(String),
}

/// What the view reads from beyond `BrainData`: the main bot's name.
pub(super) struct BrainContext {
    pub main_name: String,
}

pub struct BrainView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    focus_handle: FocusHandle,
    open: HashSet<String>,
    query: String,
    search_open: bool,
    selected: Option<Selected>,
    leaving: Option<Selected>,
    inspector_share: f32,
    was_open: bool,
    needs_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl BrainView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search skills"));
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.query = input.read(cx).value().to_string();
                cx.notify();
            }
            InputEvent::Blur if this.query.is_empty() => {
                this.search_open = false;
                cx.notify();
            }
            _ => {}
        });
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let open = state.read(cx).active_section == NavSection::Brain;
            if open && !this.was_open {
                this.needs_focus = true;
            }
            this.sync_load(open, cx);
            if open {
                cx.notify();
            }
        });
        let open = app_state.read(cx).active_section == NavSection::Brain;
        let mut view = Self {
            app_state,
            search,
            focus_handle: cx.focus_handle(),
            open: HashSet::new(),
            query: String::new(),
            search_open: false,
            selected: None,
            leaving: None,
            inspector_share: 0.0,
            was_open: false,
            needs_focus: open,
            _subscriptions: vec![search_sub, state_sub],
        };
        view.sync_load(open, cx);
        view
    }

    fn sync_load(&mut self, open: bool, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        let ready = state.api.is_some();
        let opened = open && !self.was_open;
        let first = open && state.brain.needs_load();
        self.was_open = open;
        if ready && (opened || first) {
            self.app_state.update(cx, |s, cx| s.load_brain(cx));
        }
    }

    pub(super) fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open.remove(key) {
            self.open.insert(key.to_owned());
        }
        cx.notify();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn search_shown(&self) -> bool {
        self.search_open || !self.query.is_empty()
    }

    pub(super) fn select(
        &mut self,
        selected: Option<Selected>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selected.is_none() {
            self.leaving = self.selected.take();
        }
        self.selected = selected;
        if !self.focus_handle.contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub(super) fn inspected(&self) -> Option<&Selected> {
        self.selected
            .as_ref()
            .or(self.leaving.as_ref())
            .filter(|_| self.inspector_share > 0.0)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search.focus_handle(cx).is_focused(window);
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "tab" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }
            "down" | "up" if !searching && !modifiers.modified() => {
                if event.keystroke.key == "down" {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
                cx.stop_propagation();
            }
            "/" if !searching && !modifiers.modified() => {
                self.open_search(window, cx);
                cx.stop_propagation();
            }
            "escape" => {
                let step = escape_step(self.selected.is_some(), self.search_shown(), &self.query);
                match step {
                    Some(EscapeStep::CloseInspector) => self.select(None, window, cx),
                    Some(EscapeStep::ClearSearch) => {
                        self.search.update(cx, |s, cx| s.set_value("", window, cx));
                        self.query.clear();
                        if !searching {
                            self.search_open = false;
                        }
                    }
                    Some(EscapeStep::HideSearch) => {
                        self.search_open = false;
                        window.focus(&self.focus_handle, cx);
                    }
                    None => return,
                }
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn search_field(&self, rush: RushTheme) -> AnyElement {
        let field = toolbar_search(&self.search, &rush).suffix(
            div()
                .font_family(MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("/"),
        );
        div().min_w_0().w(px(220.0)).child(field).into_any_element()
    }

    pub(super) fn top_row(
        &self,
        rush: RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let pad = crate::theme::page_content_padding(window);
        let start = crate::shell::row_start(pad, state, window);
        let search_brain = cx.entity();
        let search = if self.search_shown() {
            self.search_field(rush)
        } else {
            header_icon_button("brain-search", KitIcon::Search, "Search skills")
                .on_click(move |_, window, cx| {
                    search_brain.update(cx, |this, cx| this.open_search(window, cx));
                })
                .into_any_element()
        };
        h_flex()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(start)
            .pr(HEADER_EDGE_INSET)
            .gap_2()
            .items_center()
            .child(
                toolbar_title(div())
                    .pr_1()
                    .text_color(rush.text)
                    .child("Skills"),
            )
            .child(window_drag(div().id("brain-drag")).flex_1().h_full())
            .child(search)
            .into_any_element()
    }

    fn selection_exists(&self, cx: &Context<Self>) -> bool {
        let data = &self.app_state.read(cx).brain;
        match &self.selected {
            None => true,
            Some(Selected::Skill(name)) => data
                .skills
                .ready()
                .is_none_or(|skills| skills.iter().any(|s| &s.name == name)),
        }
    }
}

impl Render for BrainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if std::mem::take(&mut self.needs_focus) {
            window.focus(&self.focus_handle, cx);
        }
        let floating = f32::from(window.viewport_size().width) < INSPECTOR_DOCK_MIN;
        let (data, context) = {
            let s = self.app_state.read(cx);
            let main_name = s
                .agents
                .iter()
                .find(|a| a.is_main())
                .map(|a| a.name.clone())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Dino".to_owned());
            (s.brain.clone(), BrainContext { main_name })
        };

        if self.selected.is_some() && !self.selection_exists(cx) {
            self.selected = None;
        }
        self.inspector_share =
            side_panel_share("brain-inspector", self.selected.is_some(), window, cx);

        let content = skills::render(self, &data, &context, floating, rush, window, cx);
        div()
            .id("brain")
            .key_context("Brain")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(crate::shell::work_area(content, rush))
    }
}
