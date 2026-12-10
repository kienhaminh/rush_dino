//! Brain page (docs/features/memory.md, "The desktop Brain screen"): a collapsible left column
//! with the Memory, Knowledge, Skills and Learning tabs, the Scope filter and a search that
//! shows when wanted; the tab's list under a header row; and an inspector.
//! Rules live in `crate::models::brain`; data lives on `AppState::brain` (see `load`).

mod knowledge;
mod learning;
mod load;
mod memory;
mod parts;
mod skills;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::AgentSummary;
use crate::models::brain::{
    BrainData, BrainTab, EscapeStep, LearningSection, MemoryFilter, ScopeNames, escape_step,
    memory_entries, scope_counts, tab_count,
};
use crate::shell::page_sidebar::{
    collapsible_page, header_icon_button, notch_width_for, sidebar_header_with, sidebar_toggle,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, EmbeddedField, PAGE_SIDEBAR_WIDTH, RADIUS_SM, RushTheme, TYPE_BODY,
    TYPE_MICRO, TYPE_SECONDARY, embedded_search,
};

/// Inspector width (mock `.br-ins`).
pub(super) const INSPECTOR_WIDTH: f32 = 324.0;
/// Below this window width the inspector floats over the list instead of taking a column.
const INSPECTOR_DOCK_MIN: f32 = 1100.0;
/// From the notch's edge to the header's first word while the sidebar is hidden, as on the
/// Board (mock `.clp-t`).
const NOTCH_TITLE_GAP: f32 = 28.0;
/// The search field's width in the header row while the sidebar is hidden.
const HEADER_SEARCH_WIDTH: f32 = 220.0;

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
    knowledge_reason: Entity<InputState>,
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
    /// Memory shows the changelog instead of the list.
    history: bool,
    /// Whether the sidebar is hidden (⌘\) at this render; the header row starts past the notch.
    collapsed: bool,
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
        let knowledge_reason =
            cx.new(|cx| InputState::new(window, cx).placeholder("Reason for rejecting or undoing"));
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
        let (open, collapsed) = {
            let state = app_state.read(cx);
            (
                state.active_section == NavSection::Brain,
                state.page_sidebars.is_collapsed(NavSection::Brain),
            )
        };
        let mut view = Self {
            app_state,
            search,
            agenda_scope,
            agenda_query,
            agenda_summary,
            knowledge_reason,
            focus_handle: cx.focus_handle(),
            tab: BrainTab::Memory,
            learning_section: LearningSection::default(),
            agenda_form_open: false,
            filter: MemoryFilter::default(),
            query: String::new(),
            search_open: false,
            selected: None,
            history: false,
            collapsed,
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
        if tab == BrainTab::Knowledge {
            self.app_state.update(cx, |state, cx| {
                state.load_shared_knowledge(cx);
                state.load_knowledge_promotions(cx);
            });
        }
        self.selected = None;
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

    /// Shows the search field and moves focus into it; Knowledge has nothing to search.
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
        self.selected = selected;
        // Keep focus on a row the keyboard is on; otherwise take it so Esc and `/` work.
        if !self.focus_handle.contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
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

    /// The search field shared by the sidebar and compact header.
    fn search_field(&self, rush: RushTheme) -> AnyElement {
        let field = embedded_search(&self.search, &rush).bg(rush.item).suffix(
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("/"),
        );
        EmbeddedField::new(field, self.search.clone()).into_any_element()
    }

    /// The Search button of the sidebar's top band and of the notch.
    fn search_button(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        header_icon_button(id, KitIcon::Search, search_label(self.tab))
            .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
            .into_any_element()
    }

    /// The tab's header row (46px, drags the window): `leading` then `trailing` at its end.
    /// While the sidebar is hidden it starts past the notch with the tab's name and, when open,
    /// the search field, since the sidebar that holds them is gone.
    pub(super) fn header_row(
        &self,
        id: &'static str,
        leading: Vec<AnyElement>,
        trailing: Vec<AnyElement>,
        title: String,
        rush: RushTheme,
        window: &Window,
    ) -> AnyElement {
        let mut lead: Vec<AnyElement> = Vec::new();
        let inset = if self.collapsed {
            lead.push(
                div()
                    .flex_shrink_0()
                    .text_size(TYPE_BODY)
                    .line_height(px(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child(title)
                    .into_any_element(),
            );
            if self.search_shown() {
                lead.push(
                    div()
                        .w(px(HEADER_SEARCH_WIDTH))
                        .flex_shrink_0()
                        .child(self.search_field(rush))
                        .into_any_element(),
                );
            }
            notch_width_for(self.notch_buttons(), window.is_fullscreen()) + px(NOTCH_TITLE_GAP)
        } else {
            px(parts::LIST_PAD_X)
        };
        lead.extend(leading);
        h_flex()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(inset)
            .pr(px(parts::LIST_PAD_X))
            .gap_3()
            .items_center()
            .children(lead)
            .child(window_drag(div().id(id)).flex_1().h_full())
            .children(trailing)
            .into_any_element()
    }

    /// The notch keeps Show sidebar, and Search where the tab has something to search.
    fn notch_buttons(&self) -> usize {
        2
    }

    fn render_side(
        &self,
        data: &BrainData,
        names: &ScopeNames,
        rush: RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let developer_mode = self.app_state.read(cx).developer_mode;
        let tabs: Vec<AnyElement> = BrainTab::shown(developer_mode)
            .iter()
            .map(|&tab| {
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
                Some(scope_counts(&entries, self.filter.status, names))
            })
            .flatten();

        let header_buttons = vec![self.search_button("brain-side-search", cx)];

        v_flex()
            .id("brain-side")
            .w(px(PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(sidebar_header_with(
                "brain-side-header",
                header_buttons,
                window,
            ))
            .when(self.search_shown(), |this| {
                this.child(div().px(px(10.0)).pb_3().child(self.search_field(rush)))
            })
            .child(v_flex().px(px(10.0)).children(tabs))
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
                        .pt_3()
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

    /// What the header names while the sidebar is hidden: the tab, and on Memory its scope.
    fn collapsed_title(&self, names: &ScopeNames) -> String {
        match (self.tab, &self.filter.scope) {
            (BrainTab::Memory, _) if self.history => "History".to_owned(),
            (BrainTab::Memory, Some(scope)) => format!("Memory · {}", names.label(scope)),
            (tab, _) => tab.label().to_owned(),
        }
    }
}

fn search_label(tab: BrainTab) -> &'static str {
    match tab {
        BrainTab::Memory => "Search memories",
        BrainTab::Knowledge => "Search knowledge",
        BrainTab::Skills => "Search skills",
        BrainTab::Learning => "Search learning",
    }
}

/// A left-column row: a tab or scope, text only; the chosen one is `text` at weight 500, the
/// others quieter in `textSubtle`.
fn side_row(
    id: (&'static str, usize),
    label: gpui::SharedString,
    count: Option<String>,
    selected: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h(px(32.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .text_color(if selected {
            rush.text
        } else {
            rush.text_subtle
        })
        .when(selected, |this| this.font_weight(FontWeight::MEDIUM))
        .hover(|s| s.bg(rush.fill).text_color(rush.text))
        .active(|s| s.bg(rush.selection))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when_some(count, |this, count| {
            this.child(
                div()
                    .flex_shrink_0()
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
        let (data, context, collapsed) = {
            let s = self.app_state.read(cx);
            let mut agents = s.agents.clone();
            // Main leads every stack.
            agents.sort_by_key(|a| a.id != "main");
            let main_name = agents
                .iter()
                .find(|a| a.id == "main")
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
            (
                s.brain.clone(),
                context,
                s.page_sidebars.is_collapsed(NavSection::Brain),
            )
        };
        // A tab or scope row that hides with the sidebar hands focus back to the page.
        if collapsed != self.collapsed {
            self.collapsed = collapsed;
            if collapsed && !self.search.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus_handle, cx);
            }
        }

        let content = match self.tab {
            BrainTab::Memory => memory::render(self, &data, &context, floating, rush, window, cx),
            BrainTab::Knowledge => v_flex()
                .size_full()
                .child(self.header_row(
                    "brain-knowledge-drag",
                    Vec::new(),
                    Vec::new(),
                    self.collapsed_title(&context.names),
                    rush,
                    window,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(knowledge::render(self, rush, window, cx)),
                )
                .into_any_element(),
            BrainTab::Skills => skills::render(self, &data, &context, floating, rush, window, cx),
            BrainTab::Learning => {
                learning::render(self, &data, &context, floating, rush, window, cx)
            }
        };
        // A selection that no longer exists (undone, reloaded away) closes the inspector.
        if self.selected.is_some() && !self.selection_exists(cx) {
            self.selected = None;
        }

        let mut notch = vec![sidebar_toggle("brain-show-sidebar", true).into_any_element()];
        notch.push(self.search_button("brain-notch-search", cx));
        let sidebar =
            (!collapsed).then(|| self.render_side(&data, &context.names, rush, window, cx));

        div()
            .id("brain")
            .key_context("Brain")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(collapsible_page(
                "brain-notch",
                collapsed,
                move || sidebar.unwrap_or_else(|| div().into_any_element()),
                notch,
                content,
                rush,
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
