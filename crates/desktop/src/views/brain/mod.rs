//! Brain page (docs/features/memory.md, "The desktop Brain screen"): a left column with search,
//! the Memory, Knowledge and Skills tabs and the Scope filter; the tab's list; and an inspector.
//! Rules live in `crate::models::brain`; data lives on `AppState::brain` (see `load`).

mod load;
mod memory;
mod parts;
mod skills;

use crate::shell::{PAGE_HEADER_HEIGHT, clear_lights, window_drag};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{BrainTab, MemoryFilter, memory_entries, scope_counts, tab_count};
use crate::state::{AppState, NavSection};
use crate::theme::{ActiveRushTheme as _, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY};

/// Left column width (mock `.br-top`).
const SIDE_WIDTH: f32 = 224.0;
/// Inspector width (mock `.br-ins`).
pub(super) const INSPECTOR_WIDTH: f32 = 324.0;
/// Below this window width the inspector floats over the list instead of taking a column.
const INSPECTOR_DOCK_MIN: f32 = 1100.0;

/// What the inspector shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Selected {
    /// A Memory record or Pinned instruction, by id.
    Entry(String),
    /// A skill, by name.
    Skill(String),
}

pub struct BrainView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    focus_handle: FocusHandle,
    tab: BrainTab,
    filter: MemoryFilter,
    /// The search text, shared by the tabs and cleared when the tab changes.
    query: String,
    selected: Option<Selected>,
    /// Memory shows the changelog instead of the list.
    history: bool,
    /// Whether Brain was the open page at the last state change; opening it reloads.
    was_open: bool,
    /// Take focus at the next render, so `/` and Esc reach the page once it opens.
    needs_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl BrainView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search memories"));
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let state_sub = cx.observe_in(&app_state, window, |this, state, _, cx| {
            let open = state.read(cx).active_section == NavSection::Brain;
            if open && !this.was_open {
                this.needs_focus = true;
            }
            this.sync_load(open, cx);
            cx.notify();
        });
        let mut view = Self {
            app_state,
            search,
            focus_handle: cx.focus_handle(),
            tab: BrainTab::Memory,
            filter: MemoryFilter::default(),
            query: String::new(),
            selected: None,
            history: false,
            was_open: false,
            needs_focus: false,
            _subscriptions: vec![search_sub, state_sub],
        };
        let open = view.app_state.read(cx).active_section == NavSection::Brain;
        view.needs_focus = open;
        view.sync_load(open, cx);
        view
    }

    /// Loads when Brain opens, and when it is open but nothing was loaded yet (the app can start
    /// on Brain before the server is ready).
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

    fn set_tab(&mut self, tab: BrainTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.selected = None;
        self.history = false;
        let placeholder = match tab {
            BrainTab::Memory => "Search memories",
            BrainTab::Knowledge => "Search knowledge",
            BrainTab::Skills => "Search skills",
        };
        self.search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_placeholder(placeholder, window, cx);
        });
        self.query.clear();
        cx.notify();
    }

    pub(super) fn select(
        &mut self,
        selected: Option<Selected>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = selected;
        // Keep focus on a row the keyboard is on; otherwise take it so Esc and `/` work.
        if !self.focus_handle.contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.search.focus_handle(cx).is_focused(window);
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            // Tab and Shift-Tab walk the page's controls and rows; ↓/↑ do the same outside search.
            "tab" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }
            "down" | "up" if !typing && !modifiers.modified() => {
                if event.keystroke.key == "down" {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
                cx.stop_propagation();
            }
            "/" if !typing && self.tab != BrainTab::Knowledge && !modifiers.modified() => {
                self.search.update(cx, |s, cx| s.focus(window, cx));
                cx.stop_propagation();
            }
            "escape" => {
                if self.selected.is_some() {
                    self.select(None, window, cx);
                } else if typing {
                    window.focus(&self.focus_handle, cx);
                } else if self.history {
                    self.history = false;
                    cx.notify();
                } else {
                    return;
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn render_side(&self, rush: RushTheme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let data = self.app_state.read(cx).brain.clone();
        let data = &data;
        let tabs: Vec<AnyElement> = BrainTab::ALL
            .into_iter()
            .map(|tab| {
                let count = tab_count(data, tab).map(|n| n.to_string());
                let row = side_row(
                    ("brain-tab", tab as usize),
                    tab.label().into(),
                    count,
                    self.tab == tab,
                    rush,
                );
                parts::activatable(row, rush, cx, move |this, window, cx| {
                    this.set_tab(tab, window, cx)
                })
                .into_any_element()
            })
            .collect();

        // History has no scope, so the Scope filter shows only beside the list.
        let scopes = (self.tab == BrainTab::Memory && !self.history)
            .then(|| {
                let records = data.records.ready()?;
                let pins = data.pins.ready().map_or(&[][..], Vec::as_slice);
                let entries = memory_entries(records, pins, &[]);
                Some(scope_counts(&entries, self.filter.status))
            })
            .flatten();

        v_flex()
            .id("brain-side")
            .w(px(SIDE_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            // Header row beside the traffic lights: the search field. Knowledge has nothing to
            // search yet: it keeps the row, so the tabs stay put.
            .child(
                window_drag(h_flex().id("brain-side-header"))
                    .h(PAGE_HEADER_HEIGHT)
                    .mb_1()
                    .flex_shrink_0()
                    .pl(clear_lights(
                        px(10.0),
                        crate::shell::rail::RAIL_WIDTH,
                        window,
                    ))
                    .pr(px(10.0))
                    .items_center()
                    .when(self.tab != BrainTab::Knowledge, |this| {
                        this.child(
                            div().flex_1().min_w_0().child(
                                // Mock `.br-search`: a filled `item` field, 30px, no ring. A press in
                                // it edits text rather than dragging the window.
                                h_flex()
                                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                                        window.prevent_default()
                                    })
                                    .h(px(30.0))
                                    .px_1()
                                    .items_center()
                                    .rounded(RADIUS_SM)
                                    .bg(rush.item)
                                    .child(
                                        Input::new(&self.search)
                                            .small()
                                            .appearance(false)
                                            .cleanable(true)
                                            .prefix(
                                                Icon::new(IconName::Search)
                                                    .small()
                                                    .text_color(rush.icon),
                                            )
                                            .suffix(
                                                div()
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_size(TYPE_MICRO)
                                                    .text_color(rush.text_subtle)
                                                    .child("/"),
                                            ),
                                    ),
                            ),
                        )
                    }),
            )
            .child(v_flex().px(px(10.0)).gap_px().children(tabs))
            .when_some(scopes, |this, scopes| {
                let rows = scopes.into_iter().enumerate().map(|(index, scope)| {
                    let selected = self.filter.scope == scope.key;
                    let key = scope.key.clone();
                    let row = side_row(
                        ("brain-scope", index),
                        scope.label.into(),
                        Some(scope.count.to_string()),
                        selected,
                        rush,
                    );
                    parts::activatable(row, rush, cx, move |this, _, cx| {
                        this.filter.scope = key.clone();
                        cx.notify();
                    })
                    .into_any_element()
                });
                this.child(
                    v_flex()
                        .mx(px(10.0))
                        .mt_3()
                        .pt(px(10.0))
                        .gap_px()
                        .border_t_1()
                        .border_color(rush.hair)
                        .child(
                            div()
                                .px_2()
                                .pb_1()
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .text_color(rush.text_subtle)
                                .child("Scope"),
                        )
                        .children(rows),
                )
            })
            .into_any_element()
    }
}

/// A left-column row: a tab or scope, text only; the chosen one is `text` at weight 500.
fn side_row(
    id: (&'static str, usize),
    label: gpui::SharedString,
    count: Option<String>,
    selected: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h(px(30.0))
        .px(px(7.0))
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .text_color(if selected { rush.text } else { rush.text_muted })
        .when(selected, |this| this.font_weight(FontWeight::MEDIUM))
        .hover(|s| s.bg(rush.fill).text_color(rush.text))
        .active(|s| s.bg(rush.selection))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when_some(count, |this, count| {
            this.child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .font_weight(FontWeight::NORMAL)
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(count),
            )
        })
}

impl Render for BrainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if std::mem::take(&mut self.needs_focus) {
            window.focus(&self.focus_handle, cx);
        }
        let floating = f32::from(window.viewport_size().width) < INSPECTOR_DOCK_MIN;
        let side = self.render_side(rush, window, cx);
        let content = match self.tab {
            BrainTab::Memory => memory::render(self, floating, rush, window, cx),
            BrainTab::Knowledge => parts::knowledge_empty(rush),
            BrainTab::Skills => skills::render(self, floating, rush, cx),
        };
        // A selection that no longer exists (undone, reloaded away) closes the inspector.
        if self.selected.is_some() && !self.selection_exists(cx) {
            self.selected = None;
        }

        h_flex()
            .id("brain")
            .key_context("Brain")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(side)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rush.canvas)
                    .child(content),
            )
    }
}

impl BrainView {
    fn selection_exists(&self, cx: &Context<Self>) -> bool {
        let data = &self.app_state.read(cx).brain;
        match &self.selected {
            None => true,
            Some(Selected::Entry(id)) => {
                // Keep the selection while a source is still loading.
                let (Some(records), Some(pins)) = (data.records.ready(), data.pins.ready()) else {
                    return true;
                };
                records.iter().any(|r| &r.id == id) || pins.iter().any(|p| &p.id == id)
            }
            Some(Selected::Skill(name)) => data
                .skills
                .ready()
                .is_none_or(|skills| skills.iter().any(|s| &s.name == name)),
        }
    }
}
