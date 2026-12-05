//! The desktop Build Space page (docs/features/desktop-app.md, Desktop app Spaces; docs/features/
//! spaces.md, The thread and Workspace tabs): sessions sidebar, the open session's thread or the
//! new session screen, and the session panel.

mod api;
mod dialog;
pub mod load;
mod overview;
mod panel;
mod sidebar;
mod thread;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled, Subscription, Window, div,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
};

use super::office::tab::OfficePageTabView;
use crate::models::space_build::{
    ActivePanelTab, OpenOfficeTab, PanelShortcut, PanelTab, composer_placeholder, panel_shortcut,
    panel_tab_at, run_active, step_panel_tab,
};
use crate::models::space_office::{MessageLink, message_link, page_title};
use crate::models::space_pages::{Load, space_gate};
use crate::views::spaces::gate::{GateCopy, GateHost, GateState, render_gate};
use crate::state::{AppState, NavSection};
use crate::theme::ActiveRushTheme;

const BUILD_GATE: GateCopy = GateCopy {
    space_id: "build",
    source: "builtin:build",
    missing: (
        "Build Space is not installed",
        "Install the built-in Build Space to manage coding projects, isolated git branches, and autonomous team workflows.",
        "Install Build Space",
    ),
    off: (
        "Build Space is turned off",
        "Turn on Build Space to launch engineering sessions and share prompts with your bot team.",
        "Turn on Build Space",
    ),
};

pub(crate) const SIDEBAR_WIDTH: f32 = crate::theme::PAGE_SIDEBAR_WIDTH;
pub(crate) const PANEL_WIDTH: f32 = 480.0;
/// Below this window width the session panel floats over the thread.
pub(crate) const PANEL_DOCK_MIN: f32 = 1100.0;
const REFRESH: Duration = Duration::from_secs(3);
/// git and `gh` are reread every tenth tick (30 s) while Overview or Changes shows.
const GIT_EVERY: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SidebarView {
    #[default]
    Projects,
    Latest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FilesMode {
    #[default]
    Tree,
    Docs,
}

pub(crate) struct SessionPanelState {
    pub panel_open: bool,
    pub tab: ActivePanelTab,
    pub files_mode: FilesMode,
    pub open_folders: HashSet<String>,
    pub open_file: Option<String>,
    pub markdown_source: bool,
    pub open_change: Option<String>,
    pub open_process: Option<String>,
    pub open_threads: HashSet<String>,
    pub office_tabs: Vec<OpenOfficeTab>,
    pub office_views: HashMap<String, Entity<OfficePageTabView>>,
}

impl Default for SessionPanelState {
    fn default() -> Self {
        Self {
            panel_open: true,
            tab: ActivePanelTab::default(),
            files_mode: FilesMode::default(),
            open_folders: HashSet::new(),
            open_file: None,
            markdown_source: false,
            open_change: None,
            open_process: None,
            open_threads: HashSet::new(),
            office_tabs: Vec::new(),
            office_views: HashMap::new(),
        }
    }
}

pub struct BuildSpaceView {
    pub(crate) app_state: Entity<AppState>,
    /// Accepted sends already cleared from the composer.
    seen_sent: crate::models::space_pages::SentCount,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) composer: Entity<TextareaState>,
    pub(crate) search: Entity<InputState>,
    pub(crate) search_open: bool,
    pub(crate) sidebar_view: SidebarView,
    /// Project folders the operator toggled in the tree (the open project starts expanded).
    pub(crate) toggled_projects: HashSet<String>,
    pub(crate) panel_open: bool,
    pub(crate) tab: ActivePanelTab,
    pub(crate) files_mode: FilesMode,
    pub(crate) open_folders: HashSet<String>,
    pub(crate) open_file: Option<String>,
    pub(crate) markdown_source: bool,
    pub(crate) open_change: Option<String>,
    pub(crate) open_process: Option<String>,
    /// Overview threads (and Other, as "other") whose tasks are shown.
    pub(crate) open_threads: HashSet<String>,
    pub(crate) office_tabs: Vec<OpenOfficeTab>,
    pub(crate) office_views: HashMap<String, Entity<OfficePageTabView>>,
    pub(crate) panel_states: HashMap<String, SessionPanelState>,
    pub(crate) code_view: Option<(String, Entity<gpui_component::input::EditorState>)>,
    pub(crate) feed: crate::views::spaces::mission_feed::FeedState,
    pub(crate) project_name: Entity<InputState>,
    pub(crate) project_name_for: Option<String>,
    pub(crate) dialog: Option<dialog::ProjectDialog>,
    /// Subscriptions to the open dialog's inputs, dropped with it.
    pub(crate) dialog_subs: Vec<gpui::Subscription>,
    pub(crate) confirm_delete: bool,
    /// Which session the panel reads were made for, so a new one reloads them.
    pub(crate) panel_session: Option<String>,
    ticks: u32,
    placeholder: &'static str,
    pub(crate) gate: GateState,
    _subscriptions: Vec<Subscription>,
}

impl BuildSpaceView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Describe a task or ask a question")
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects and sessions"));
        let project_name = cx.new(|cx| InputState::new(window, cx));

        let composer_sub = cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.app_state.update(cx, |s, _| s.space_pages.build.composer_edited());
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
                _ => {}
            }
        });
        let search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let state_sub = cx.observe(&app_state, |_, state, cx| {
            let s = state.read(cx);
            if s.active_section == NavSection::Spaces
                && s.space_pages.active.as_deref() == Some("build")
            {
                cx.notify();
            }
        });

        app_state.update(cx, |s, cx| s.load_build(cx));
        Self::start_refresh(app_state.clone(), cx);

        let seen_sent = app_state.read(cx).space_pages.build.sent;
        Self {
            seen_sent,
            app_state,
            focus_handle: cx.focus_handle(),
            composer,
            search,
            search_open: false,
            sidebar_view: SidebarView::default(),
            toggled_projects: HashSet::new(),
            panel_open: true,
            tab: ActivePanelTab::default(),
            files_mode: FilesMode::Tree,
            open_folders: HashSet::new(),
            open_file: None,
            markdown_source: false,
            open_change: None,
            open_process: None,
            open_threads: HashSet::new(),
            office_tabs: Vec::new(),
            office_views: HashMap::new(),
            panel_states: HashMap::new(),
            code_view: None,
            feed: Default::default(),
            project_name,
            project_name_for: None,
            dialog: None,
            dialog_subs: Vec::new(),
            confirm_delete: false,
            panel_session: None,
            ticks: 0,
            placeholder: "Describe a task or ask a question",
            gate: GateState::default(),
            _subscriptions: vec![composer_sub, search_sub, state_sub],
        }
    }

    /// Rereads the page every [`REFRESH`] while it is on screen; the task ends with the view.
    fn start_refresh(app_state: Entity<AppState>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let alive = this.update(cx, |view, cx| view.tick(&app_state, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick(&mut self, app_state: &Entity<AppState>, cx: &mut Context<Self>) {
        let state = app_state.read(cx);
        if !state.server_status.is_ready() || !state.space_page_open("build") {
            return;
        }
        let gated = !space_gate("build", &state.spaces, state.space_pages.spaces_loaded).open();
        self.ticks = self.ticks.wrapping_add(1);
        // The Spaces list can change from the CLI or a bot while this page is open.
        if self.ticks.is_multiple_of(GIT_EVERY) {
            app_state.update(cx, |s, cx| s.refresh_spaces(cx));
        }
        if gated {
            return;
        }
        let git_due = self.ticks.is_multiple_of(GIT_EVERY)
            && self.panel_open
            && matches!(
                self.tab,
                ActivePanelTab::Fixed(PanelTab::Overview | PanelTab::Changes)
            );
        let process_due =
            self.panel_open && self.tab == ActivePanelTab::Fixed(PanelTab::Processes);
        let overview_due =
            self.panel_open && self.tab == ActivePanelTab::Fixed(PanelTab::Overview);
        let process = self.open_process.clone();
        app_state.update(cx, |s, cx| {
            s.load_build(cx);
            if git_due {
                s.build_load_git(cx);
            }
            if overview_due {
                s.build_load_overview(cx);
            }
            if process_due {
                s.build_load_processes(cx);
                if let Some(id) = process {
                    s.build_load_logs(id, false, cx);
                }
            }
        });
    }

    pub(crate) fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        // The composer empties once the server accepts the send (see `render`).
        self.app_state.update(cx, |s, cx| s.build_send(text, cx));
    }

    pub(crate) fn set_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        self.set_active_tab(ActivePanelTab::Fixed(tab), cx);
    }

    pub(crate) fn set_active_tab(&mut self, tab: ActivePanelTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.panel_open = true;
        self.load_tab(cx);
        cx.notify();
    }

    pub(crate) fn open_office_tab(&mut self, page_id: String, cx: &mut Context<Self>) {
        if !self.office_tabs.iter().any(|t| t.page_id == page_id) {
            let title = self
                .app_state
                .read(cx)
                .space_pages
                .office
                .pages
                .iter()
                .find(|p| p.id == page_id)
                .map(|p| page_title(&p.title))
                .unwrap_or_else(|| "Office page".to_owned());
            self.office_tabs.push(OpenOfficeTab {
                page_id: page_id.clone(),
                title,
            });
        }
        self.set_active_tab(ActivePanelTab::OfficePage(page_id), cx);
    }

    pub(crate) fn close_office_tab(&mut self, page_id: &str, cx: &mut Context<Self>) {
        let Some(pos) = self.office_tabs.iter().position(|t| t.page_id == page_id) else {
            return;
        };
        self.office_tabs.remove(pos);
        self.office_views.remove(page_id);
        if self.tab == ActivePanelTab::OfficePage(page_id.to_owned()) {
            let next = self
                .office_tabs
                .get(pos)
                .or_else(|| pos.checked_sub(1).and_then(|i| self.office_tabs.get(i)))
                .map(|t| ActivePanelTab::OfficePage(t.page_id.clone()))
                .unwrap_or(ActivePanelTab::Fixed(PanelTab::Processes));
            self.tab = next;
            self.load_tab(cx);
        }
        cx.notify();
    }

    pub(crate) fn update_office_tab_title(
        &mut self,
        session_id: &str,
        page_id: &str,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let tabs = if self.panel_session.as_deref() == Some(session_id) {
            Some(&mut self.office_tabs)
        } else {
            self.panel_states
                .get_mut(session_id)
                .map(|s| &mut s.office_tabs)
        };
        if let Some(tabs) = tabs
            && let Some(tab) = tabs.iter_mut().find(|t| t.page_id == page_id)
            && tab.title != title
        {
            tab.title = title;
            cx.notify();
        }
    }

    pub(crate) fn drop_missing_office_tab(
        &mut self,
        session_id: &str,
        page_id: &str,
        cx: &mut Context<Self>,
    ) {
        if self.panel_session.as_deref() == Some(session_id) {
            self.close_office_tab(page_id, cx);
        } else if let Some(saved) = self.panel_states.get_mut(session_id)
            && let Some(pos) = saved.office_tabs.iter().position(|t| t.page_id == page_id)
        {
            saved.office_tabs.remove(pos);
            saved.office_views.remove(page_id);
            if saved.tab == ActivePanelTab::OfficePage(page_id.to_owned()) {
                saved.tab = saved
                    .office_tabs
                    .get(pos)
                    .or_else(|| pos.checked_sub(1).and_then(|i| saved.office_tabs.get(i)))
                    .map(|t| ActivePanelTab::OfficePage(t.page_id.clone()))
                    .unwrap_or(ActivePanelTab::Fixed(PanelTab::Processes));
            }
        }
    }

    /// Loads what the shown tab reads, once per session.
    pub(crate) fn load_tab(&mut self, cx: &mut Context<Self>) {
        match self.tab.clone() {
            ActivePanelTab::Fixed(tab) => {
                self.app_state.update(cx, |s, cx| {
                    if tab == PanelTab::Overview && s.space_pages.build.overview.is_none() {
                        s.build_load_overview(cx);
                    }
                    let page = &s.space_pages.build;
                    match tab {
                        PanelTab::Overview | PanelTab::Changes if matches!(page.git, Load::Idle) => {
                            s.build_load_git(cx)
                        }
                        PanelTab::Files if matches!(page.tree, Load::Idle) => s.build_load_tree(cx),
                        PanelTab::Processes if matches!(page.processes, Load::Idle) => {
                            s.build_load_processes(cx)
                        }
                        _ => {}
                    }
                });
            }
            ActivePanelTab::OfficePage(page_id) => {
                if let Some(view) = self.office_views.get(&page_id).cloned() {
                    view.update(cx, |v, cx| v.reload(cx));
                }
            }
        }
    }

    /// A different open session starts its panel fresh and reloads what the tab reads.
    /// Keeps the composer hint in step with the thread (`composer_placeholder`).
    fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = &self.app_state.read(cx).space_pages.build;
        let session = page.open_session();
        let next = composer_placeholder(session.is_some(), run_active(page.thread.state.as_ref(), session));
        if next != self.placeholder {
            self.placeholder = next;
            self.composer.update(cx, |c, cx| c.set_placeholder(next, window, cx));
        }
    }

    fn sync_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.app_state.read(cx).space_pages.build.open_session_id().map(str::to_owned);
        if open == self.panel_session {
            return;
        }
        if let Some(prev_id) = self.panel_session.take() {
            let saved = SessionPanelState {
                panel_open: self.panel_open,
                tab: self.tab.clone(),
                files_mode: self.files_mode,
                open_folders: std::mem::take(&mut self.open_folders),
                open_file: self.open_file.take(),
                markdown_source: self.markdown_source,
                open_change: self.open_change.take(),
                open_process: self.open_process.take(),
                open_threads: std::mem::take(&mut self.open_threads),
                office_tabs: std::mem::take(&mut self.office_tabs),
                office_views: std::mem::take(&mut self.office_views),
            };
            self.panel_states.insert(prev_id, saved);
        }
        let next = open
            .as_ref()
            .and_then(|id| self.panel_states.remove(id))
            .unwrap_or_default();
        self.panel_open = next.panel_open;
        self.tab = next.tab;
        self.files_mode = next.files_mode;
        self.open_folders = next.open_folders;
        self.open_file = next.open_file;
        self.markdown_source = next.markdown_source;
        self.open_change = next.open_change;
        self.open_process = next.open_process;
        self.open_threads = next.open_threads;
        self.office_tabs = next.office_tabs;
        self.office_views = next.office_views;
        self.code_view = None;
        self.confirm_delete = false;
        self.project_name_for = None;
        self.panel_session = open.clone();
        if open.is_some() {
            self.load_tab(cx);
            let open_file = self.open_file.clone();
            let open_change = self.open_change.clone();
            let open_process = self.open_process.clone();
            self.app_state.update(cx, |s, cx| {
                if let Some(path) = open_file {
                    s.build_open_file(path, cx);
                }
                if let Some(path) = open_change {
                    s.build_open_diff(path, cx);
                }
                if let Some(id) = open_process {
                    s.build_load_logs(id, false, cx);
                }
            });
        }
        let _ = window;
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.key == "escape" {
            if self.dialog.is_some() {
                self.dialog = None;
            } else if self.search_open {
                self.close_search(window, cx);
            } else if self.panel_open && f32::from(window.viewport_size().width) < PANEL_DOCK_MIN {
                self.panel_open = false;
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let m = &keys.modifiers;
        if !(m.control && m.shift) || m.platform || self.dialog.is_some() {
            return;
        }
        let has_session = self.app_state.read(cx).space_pages.build.open_session_id().is_some();
        let Some(shortcut) = panel_shortcut(&keys.key) else {
            return;
        };
        if !has_session {
            return;
        }
        match shortcut {
            PanelShortcut::TabIndex(index) => {
                if let Some(tab) = panel_tab_at(index, &self.office_tabs) {
                    self.set_active_tab(tab, cx);
                }
            }
            PanelShortcut::Step(forward) => {
                let next = step_panel_tab(&self.tab, forward, &self.office_tabs);
                self.set_active_tab(next, cx);
            }
            PanelShortcut::CloseTab => {
                if let ActivePanelTab::OfficePage(page_id) = self.tab.clone() {
                    self.close_office_tab(&page_id, cx);
                }
            }
            PanelShortcut::TogglePanel => {
                self.panel_open = !self.panel_open;
                if self.panel_open {
                    self.load_tab(cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
    }
}

impl Render for BuildSpaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sent = self.app_state.read(cx).space_pages.build.sent;
        if sent.clear_composer(&mut self.seen_sent) {
            self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        }
        self.sync_session(window, cx);
        let rush = *cx.rush_theme();
        let gate = {
            let state = self.app_state.read(cx);
            space_gate("build", &state.spaces, state.space_pages.spaces_loaded)
        };
        if !gate.open() {
            return render_gate(self, &BUILD_GATE, gate, rush, cx);
        }
        self.sync_placeholder(window, cx);
        let floating = f32::from(window.viewport_size().width) < PANEL_DOCK_MIN;
        let has_session = self.app_state.read(cx).space_pages.build.open_session_id().is_some();
        let show_panel = has_session && self.panel_open;

        let sidebar = self.render_sidebar(rush, window, cx);
        let center = self.render_center(rush, floating, window, cx);
        let panel = show_panel.then(|| self.render_panel(rush, floating, window, cx));
        let dialog = self.dialog.is_some().then(|| self.render_dialog(rush, window, cx));

        let mut center_box = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rush.canvas)
            .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
            .child(center);
        let mut docked = None;
        if floating {
            center_box = center_box.children(panel);
        } else {
            docked = panel;
        }

        h_flex()
            .id("build-space")
            .key_context("BuildSpace")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .child(sidebar)
            .child(center_box)
            .children(docked)
            .children(dialog)
            .into_any_element()
    }
}

impl crate::views::spaces::mission_feed::FeedHost for BuildSpaceView {
    fn feed_state(&mut self) -> &mut crate::views::spaces::mission_feed::FeedState {
        &mut self.feed
    }

    fn answer(&mut self, request_id: String, values: Option<serde_json::Value>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| s.build_answer(request_id, values, cx));
    }

    fn handle_link(&mut self, href: &str, cx: &mut Context<Self>) {
        if let MessageLink::OfficePage(page_id) = message_link(href)
            && self.panel_session.is_some()
        {
            self.open_office_tab(page_id, cx);
            return;
        }
        crate::views::links::open_message_link(href, cx);
    }
}

impl GateHost for BuildSpaceView {
    fn gate_state(&mut self) -> &mut GateState {
        &mut self.gate
    }

    fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
}
