//! The Research Space page (docs/features/research.md, Screen): projects and the experiment
//! tree on the left, the experiment's team feed or a project tab in the middle, and the
//! Experiment inspector on the right. Below [`INSPECTOR_DOCK_MIN`] the inspector floats.

pub mod api;
mod center;
mod inspector;
pub mod load;
mod nav;

use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled, Subscription, Window, div,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
};

use crate::models::space_pages::space_gate;
use crate::models::space_research::composer_placeholder;
use crate::state::{AppState, NavSection};
use crate::theme::ActiveRushTheme;
use crate::views::spaces::gate::{GateCopy, GateHost, GateState, render_gate};
use crate::views::spaces::mission_feed::{FeedHost, FeedState};

pub(crate) const NAV_WIDTH: f32 = crate::theme::PAGE_SIDEBAR_WIDTH;
pub(crate) const INSPECTOR_WIDTH: f32 = 340.0;
/// Narrower than this, the inspector floats over the feed instead of taking a column.
pub(crate) const INSPECTOR_DOCK_MIN: f32 = 1100.0;
/// Bots record runs and papers outside the conversation, so the open page rereads them.
const REFRESH: Duration = Duration::from_secs(10);
/// The Spaces list (installed / on) is reread every third refresh.
const SPACES_EVERY: u32 = 3;

const RESEARCH_GATE: GateCopy = GateCopy {
    space_id: "research",
    source: "builtin:research",
    missing: (
        "Research Space is not installed",
        "Install the built-in Research Space to run experiments on their own branches and track runs, metrics and papers with your team.",
        "Install Research",
    ),
    off: (
        "Research Space is turned off",
        "Turn on Research Space to work on experiments with your team.",
        "Enable Research Space",
    ),
};

/// The New experiment form's fields.
pub(crate) struct ExperimentForm {
    pub title: Entity<InputState>,
    pub hypothesis: Entity<TextareaState>,
    pub command: Entity<InputState>,
    pub parent: Option<String>,
}

/// The Add project form under Projects.
pub(crate) struct ProjectForm {
    pub path: Entity<InputState>,
    pub name: Entity<InputState>,
    pub error: Option<String>,
    pub saving: bool,
}

pub struct ResearchSpaceView {
    pub(crate) app_state: Entity<AppState>,
    /// Accepted sends already cleared from the composer.
    seen_sent: crate::models::space_pages::SentCount,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) composer: Entity<TextareaState>,
    pub(crate) feed: FeedState,
    pub(crate) gate: GateState,
    /// The operator's show/hide choice; until they make one the inspector shows only when docked.
    pub(crate) inspector_choice: Option<bool>,
    pub(crate) project_form: Option<ProjectForm>,
    pub(crate) experiment_form: Option<ExperimentForm>,
    placeholder: &'static str,
    ticks: u32,
    _subscriptions: Vec<Subscription>,
}

impl ResearchSpaceView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(composer_placeholder(false))
                .auto_grow(2, 8)
                .submit_on_enter(true)
        });
        let composer_sub = cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
            _ => {}
        });
        let state_sub = cx.observe(&app_state, |_, state, cx| {
            let s = state.read(cx);
            if s.active_section == NavSection::Spaces
                && s.space_pages.active.as_deref() == Some("research")
            {
                cx.notify();
            }
        });
        app_state.update(cx, |s, cx| s.load_research(cx));
        Self::start_refresh(app_state.clone(), cx);
        let seen_sent = app_state.read(cx).space_pages.research.sent;
        Self {
            seen_sent,
            app_state,
            focus_handle: cx.focus_handle(),
            composer,
            feed: FeedState::default(),
            gate: GateState::default(),
            inspector_choice: None,
            project_form: None,
            experiment_form: None,
            placeholder: composer_placeholder(false),
            ticks: 0,
            _subscriptions: vec![composer_sub, state_sub],
        }
    }

    fn start_refresh(app_state: Entity<AppState>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |view, cx| view.tick(&app_state, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick(&mut self, app_state: &Entity<AppState>, cx: &mut Context<Self>) {
        let state = app_state.read(cx);
        if !state.server_status.is_ready() || !state.space_page_open("research") {
            return;
        }
        let open = space_gate("research", &state.spaces, state.space_pages.spaces_loaded).open();
        self.ticks = self.ticks.wrapping_add(1);
        app_state.update(cx, |s, cx| {
            if self.ticks.is_multiple_of(SPACES_EVERY) {
                s.refresh_spaces(cx);
            }
            if open {
                s.load_research(cx);
            }
        });
    }

    pub(crate) fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        // The composer empties once the server accepts the send (see `render`).
        self.app_state.update(cx, |s, cx| s.research_send(text, cx));
    }

    fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = composer_placeholder(self.app_state.read(cx).space_pages.research.working());
        if next != self.placeholder {
            self.placeholder = next;
            self.composer.update(cx, |c, cx| c.set_placeholder(next, window, cx));
        }
    }

    /// Whether the inspector shows: the operator's choice, else docked windows only.
    pub(crate) fn inspector_shown(&self, window: &Window) -> bool {
        self.inspector_choice.unwrap_or(!floating(window))
    }

    /// The parent for a New experiment form the page asked for but the view has not built yet.
    fn pending_form(&self, cx: &Context<Self>) -> Option<Option<String>> {
        if self.experiment_form.is_some() {
            return None;
        }
        self.app_state.read(cx).space_pages.research.new_experiment.clone()
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.experiment_form.is_some() {
            self.experiment_form = None;
            self.app_state.update(cx, |s, _| s.space_pages.research.new_experiment = None);
        } else if self.project_form.is_some() {
            self.project_form = None;
        } else if self.inspector_shown(window) && floating(window) {
            self.inspector_choice = Some(false);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ResearchSpaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sent = self.app_state.read(cx).space_pages.research.sent;
        if sent.clear_composer(&mut self.seen_sent) {
            self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        }
        let rush = *cx.rush_theme();
        let gate = {
            let state = self.app_state.read(cx);
            space_gate("research", &state.spaces, state.space_pages.spaces_loaded)
        };
        if !gate.open() {
            return render_gate(self, &RESEARCH_GATE, gate, rush, cx);
        }
        self.sync_placeholder(window, cx);
        let floating = floating(window);
        if let Some(parent) = self.pending_form(cx) {
            self.experiment_form = Some(self.build_experiment_form(parent, window, cx));
        }
        let nav = self.render_nav(rush, window, cx);
        let center = self.render_center(rush, floating, window, cx);
        let inspector = self.inspector_shown(window).then(|| self.render_inspector(rush, floating, cx));

        let mut center_box = div().relative().flex_1().min_w_0().h_full().bg(rush.canvas).rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK).child(center);
        let mut docked = None;
        if floating {
            center_box = center_box.children(inspector);
        } else {
            docked = inspector;
        }
        h_flex()
            .id("research-space")
            .key_context("ResearchSpace")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(nav)
            .child(center_box)
            .children(docked)
            .into_any_element()
    }
}

/// Narrower than [`INSPECTOR_DOCK_MIN`], the inspector floats over the feed.
pub(crate) fn floating(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < INSPECTOR_DOCK_MIN
}

impl FeedHost for ResearchSpaceView {
    fn feed_state(&mut self) -> &mut FeedState {
        &mut self.feed
    }

    fn answer(&mut self, request_id: String, values: Option<serde_json::Value>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| s.research_answer(request_id, values, cx));
    }
}

impl GateHost for ResearchSpaceView {
    fn gate_state(&mut self) -> &mut GateState {
        &mut self.gate
    }

    fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
}
