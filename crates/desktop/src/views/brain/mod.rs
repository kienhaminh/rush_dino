//! Brain page (docs/features/memory.md, "The desktop Brain screen"): a header row with the
//! Memory, Skills and Learning tabs and the search, a second row with the tab's own controls
//! (Scope and filters, Learning's sections), the tab's list, and an inspector.
//! Rules live in `crate::models::brain`; data lives on `AppState::brain` (see `load`).

mod learning;
mod load;
mod memory;
mod parts;
mod skills;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled,
    Subscription, Window, div, px,
};
use gpui_component::{
    Icon, h_flex,
    input::{InputEvent, InputState},
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::AgentSummary;
use crate::models::brain::{
    BrainData, BrainTab, EscapeStep, LearningSection, MemoryFilter, ScopeNames, escape_step,
    tab_count,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, EmbeddedField, RADIUS_SM, RushTheme, TYPE_MICRO, embedded_search,
    icon_button, segmented_labeled, side_panel_share, toolbar_title,
};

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
    /// A pending skill proposal, by id.
    SkillProposal(String),
    /// A SIM improvement ledger entry, by id.
    SimEntry(String),
    /// A Learning Agenda item, by id.
    Agenda(String),
    /// A quarantined Research Brief, by id.
    Brief(String),
}

/// What a tab renders from beyond `BrainData`: names for scopes and the bots.
pub(super) struct BrainContext {
    pub names: ScopeNames,
    pub agents: Vec<AgentSummary>,
    /// Every bot, Main first: who a General item reaches.
    pub bots: Vec<String>,
    pub main_name: String,
}

pub struct BrainView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    agenda_scope: Entity<InputState>,
    agenda_query: Entity<InputState>,
    agenda_summary: Entity<InputState>,
    focus_handle: FocusHandle,
    tab: BrainTab,
    learning_section: LearningSection,
    agenda_form_open: bool,
    filter: MemoryFilter,
    /// The search text, shared by the tabs and cleared when the tab changes.
    query: String,
    /// Search was asked for (its button or `/`); with no query it hides once it loses focus.
    search_open: bool,
    selected: Option<Selected>,
    /// What the inspector showed last, still in it while it slides shut.
    leaving: Option<Selected>,
    /// How much of the inspector is on screen, from this render's slide.
    inspector_share: f32,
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
        let agenda_scope = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Scope (e.g. skill:deploy-sop or main)")
        });
        let agenda_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Focused web search query"));
        let agenda_summary =
            cx.new(|cx| InputState::new(window, cx).placeholder("Short gap description"));
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.query = input.read(cx).value().to_string();
                cx.notify();
            }
            // An empty search hides once it loses focus; one with a query stays.
            InputEvent::Blur if this.query.is_empty() => {
                this.search_open = false;
                cx.notify();
            }
            _ => {}
        });
        let state_sub = cx.observe_in(&app_state, window, |this, state, window, cx| {
            // Turning Developer mode off while on Learning moves to Memory.
            if !BrainTab::shown(state.read(cx).developer_mode).contains(&this.tab) {
                this.set_tab(BrainTab::Memory, window, cx);
            }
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
            agenda_scope,
            agenda_query,
            agenda_summary,
            focus_handle: cx.focus_handle(),
            tab: BrainTab::Memory,
            learning_section: LearningSection::default(),
            agenda_form_open: false,
            filter: MemoryFilter::default(),
            query: String::new(),
            search_open: false,
            selected: None,
            leaving: None,
            inspector_share: 0.0,
            history: false,
            was_open: false,
            needs_focus: open,
            _subscriptions: vec![search_sub, state_sub],
        };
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
        self.leaving = None;
        self.history = false;
        self.agenda_form_open = false;
        self.search_open = false;
        self.search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_placeholder(search_label(tab), window, cx);
        });
        self.query.clear();
        cx.notify();
    }

    /// Shows the search field and moves focus into it.
    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// The search field is on screen: asked for, or holding a query.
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
        // Keep focus on a row the keyboard is on; otherwise take it so Esc and `/` work.
        if !self.focus_handle.contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// What the inspector shows: the selection, or the one it is sliding shut over.
    pub(super) fn inspected(&self) -> Option<&Selected> {
        self.selected
            .as_ref()
            .or(self.leaving.as_ref())
            .filter(|_| self.inspector_share > 0.0)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search.focus_handle(cx).is_focused(window);
        let typing = searching
            || self.agenda_scope.focus_handle(cx).is_focused(window)
            || self.agenda_query.focus_handle(cx).is_focused(window)
            || self.agenda_summary.focus_handle(cx).is_focused(window);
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
            "/" if !typing && !modifiers.modified() => {
                self.open_search(window, cx);
                cx.stop_propagation();
            }
            "escape" => {
                let step = escape_step(
                    self.selected.is_some(),
                    self.search_shown(),
                    &self.query,
                    self.history,
                );
                match step {
                    Some(EscapeStep::CloseInspector) => self.select(None, window, cx),
                    Some(EscapeStep::ClearSearch) => {
                        // Setting the value sends no Change, so the query is cleared here too.
                        self.search.update(cx, |s, cx| s.set_value("", window, cx));
                        self.query.clear();
                        // A search left with its query hides once it is empty.
                        if !searching {
                            self.search_open = false;
                        }
                    }
                    Some(EscapeStep::HideSearch) => {
                        self.search_open = false;
                        window.focus(&self.focus_handle, cx);
                    }
                    Some(EscapeStep::LeaveHistory) => self.history = false,
                    None => return,
                }
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// The search field in the header row.
    fn search_field(&self, rush: RushTheme) -> AnyElement {
        let field = embedded_search(&self.search, &rush).bg(rush.item).suffix(
            div()
                .font_family(MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("/"),
        );
        div()
            .w(px(220.0))
            .child(EmbeddedField::new(field, self.search.clone()))
            .into_any_element()
    }

    /// The first header row (46px, drags the window): the page's name and the tabs with their
    /// counts at the left, the search at the right.
    pub(super) fn top_row(
        &self,
        data: &BrainData,
        rush: RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let options: Vec<(BrainTab, gpui::SharedString)> = BrainTab::shown(state.developer_mode)
            .iter()
            .map(|&tab| {
                let label = match tab_count(data, tab) {
                    Some(n) => format!("{} {n}", tab.label()),
                    None => tab.label().to_owned(),
                };
                (tab, label.into())
            })
            .collect();
        let pad = crate::theme::page_content_padding(window);
        let start = crate::shell::row_start(pad, state, window);
        let brain = cx.entity();
        let tabs = segmented_labeled(
            "brain-tab",
            options,
            self.tab,
            &rush,
            move |tab, window, cx| {
                brain.update(cx, |this, cx| this.set_tab(tab, window, cx));
            },
        );
        let search = if self.search_shown() {
            self.search_field(rush)
        } else {
            icon_button("brain-search")
                .w(px(28.0))
                .h(px(28.0))
                .p_0()
                .rounded(RADIUS_SM)
                .tooltip(search_label(self.tab))
                .child(Icon::new(KitIcon::Search).size(crate::theme::ICON_LG))
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                .into_any_element()
        };
        h_flex()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(start)
            .pr(pad)
            .gap_3()
            .items_center()
            .child(toolbar_title(div()).text_color(rush.text).child("Brain"))
            .child(tabs)
            .child(window_drag(div().id("brain-drag")).flex_1().h_full())
            .child(search)
            .into_any_element()
    }

    /// The tab's second row (40px, drags the window): `leading` then `trailing` at its end.
    pub(super) fn sub_row(
        &self,
        id: &'static str,
        leading: Vec<AnyElement>,
        trailing: Vec<AnyElement>,
        window: &Window,
    ) -> AnyElement {
        let pad = crate::theme::page_content_padding(window);
        h_flex()
            .h(px(40.0))
            .flex_shrink_0()
            .px(pad)
            .gap_3()
            .items_center()
            .children(leading)
            .child(window_drag(div().id(id)).flex_1().h_full())
            .children(trailing)
            .into_any_element()
    }
}

fn search_label(tab: BrainTab) -> &'static str {
    match tab {
        BrainTab::Memory => "Search memories",
        BrainTab::Skills => "Search skills",
        BrainTab::Learning => "Search learning",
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
            let mut agents = s.agents.clone();
            // Main leads every stack.
            agents.sort_by_key(|a| !a.is_main());
            let main_name = agents
                .iter()
                .find(|a| a.is_main())
                .map(|a| a.name.clone())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Dino".to_owned());
            let projects = s
                .spaces
                .list
                .iter()
                .map(|space| (space.id.clone(), space.name.clone()));
            let names = ScopeNames::new(
                projects,
                agents.iter().map(|a| (a.id.clone(), a.name.clone())),
            );
            let context = BrainContext {
                names,
                bots: agents.iter().map(|a| a.id.clone()).collect(),
                agents,
                main_name,
            };
            (s.brain.clone(), context)
        };

        // A selection that no longer exists (undone, reloaded away) closes the inspector.
        if self.selected.is_some() && !self.selection_exists(cx) {
            self.selected = None;
        }
        self.inspector_share =
            side_panel_share("brain-inspector", self.selected.is_some(), window, cx);

        let content = match self.tab {
            BrainTab::Memory => memory::render(self, &data, &context, floating, rush, window, cx),
            BrainTab::Skills => skills::render(self, &data, &context, floating, rush, window, cx),
            BrainTab::Learning => {
                learning::render(self, &data, &context, floating, rush, window, cx)
            }
        };
        div()
            .id("brain")
            .key_context("Brain")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(crate::shell::work_area(
                content,
                rush,
                self.app_state.read(cx),
                window,
            ))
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
            Some(Selected::SkillProposal(id)) => data
                .skill_proposals
                .ready()
                .is_none_or(|list| list.iter().any(|p| &p.id == id)),
            Some(Selected::SimEntry(id)) => data
                .sim
                .ready()
                .is_none_or(|list| list.iter().any(|e| &e.id == id)),
            Some(Selected::Agenda(id)) => data
                .agenda
                .ready()
                .is_none_or(|list| list.iter().any(|a| &a.id == id)),
            Some(Selected::Brief(id)) => data
                .briefs
                .ready()
                .is_none_or(|list| list.iter().any(|b| &b.id == id)),
        }
    }
}
