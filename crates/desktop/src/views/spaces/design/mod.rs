//! The Design Space page (docs/features/space-design.md): the file panel with pages and layers on
//! the left, the frames on a canvas in the middle, the inspector and Main's chat on the right.
//! The page only reads; every change to a frame goes through the chat.

pub mod api;
mod canvas;
mod chat;
mod inspector;
pub mod load;
mod panel;

use std::collections::HashSet;
use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled, Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex,
};

use crate::models::space_pages::{Load, space_gate};
use crate::state::{AppState, NavSection};
use crate::theme::{ActiveRushTheme, RushTheme, TYPE_HEADLINE, TYPE_SECONDARY, secondary_button};
use crate::views::spaces::gate::{GateCopy, GateHost, GateState, render_gate};
use crate::views::spaces::mission_feed::{FeedHost, FeedState, find_agent};

pub(crate) const PANEL_WIDTH: f32 = 236.0;
pub(crate) const ASIDE_WIDTH: f32 = 292.0;
/// Bots write frames as files; the open file is reread this often while the page is open.
const REFRESH: Duration = Duration::from_secs(5);
/// The Spaces list (installed / on) is reread every sixth refresh.
const SPACES_EVERY: u32 = 6;

const DESIGN_GATE: GateCopy = GateCopy {
    space_id: "design",
    source: "builtin:design",
    missing: (
        "Design Space is not installed",
        "Install the built-in Design Space to keep design files as folders of frames that your bots draw.",
        "Install Design",
    ),
    off: (
        "Design Space is turned off",
        "Turn on Design Space to open design files and ask Main to draw frames.",
        "Enable Design Space",
    ),
};

/// Which popover is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    Files,
    Zoom,
}

pub struct DesignSpaceView {
    pub(crate) app_state: Entity<AppState>,
    /// Accepted sends already cleared from the composer.
    seen_sent: crate::models::space_pages::SentCount,
    focus_handle: FocusHandle,
    pub(crate) gate: GateState,
    pub(crate) feed: FeedState,
    pub(crate) composer: Entity<TextareaState>,
    pub(crate) register_path: Entity<InputState>,
    pub(crate) register_name: Entity<InputState>,
    /// The "New design file" form is open in the file panel.
    pub(crate) adding: bool,
    pub(crate) menu: Option<Menu>,
    /// The menu a click outside it just closed: the same click on its trigger must not reopen it.
    menu_closed: Option<(Menu, std::time::Instant)>,
    /// Layer tree rows flipped from their default (frames open, layers open above depth 2).
    pub(crate) toggled: HashSet<String>,
    placeholder_working: Option<bool>,
    ticks: u32,
    _subscriptions: Vec<Subscription>,
}

impl DesignSpaceView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| TextareaState::new(window, cx).placeholder("Ask Main…").auto_grow(1, 6).submit_on_enter(true));
        let register_path = cx.new(|cx| InputState::new(window, cx).placeholder("~/Designs/landing"));
        let register_name = cx.new(|cx| InputState::new(window, cx).placeholder("Name (optional)"));
        let subs = vec![
            cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.app_state.update(cx, |s, _| s.space_pages.design.send_error = None);
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&register_path, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.register(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&register_name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.register(window, cx);
                }
            }),
            cx.observe(&app_state, |_, state, cx| {
                let s = state.read(cx);
                if s.active_section == NavSection::Spaces
                    && s.space_pages.active.as_deref() == Some("design")
                {
                    cx.notify();
                }
            }),
        ];
        app_state.update(cx, |s, cx| s.load_design(cx));
        Self::start_refresh(app_state.clone(), cx);
        let seen_sent = app_state.read(cx).space_pages.design.sent;
        Self {
            seen_sent,
            app_state,
            focus_handle: cx.focus_handle(),
            gate: GateState::default(),
            feed: FeedState::default(),
            composer,
            register_path,
            register_name,
            adding: false,
            menu: None,
            menu_closed: None,
            toggled: HashSet::new(),
            placeholder_working: None,
            ticks: 0,
            _subscriptions: subs,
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
        if !state.server_status.is_ready() || !state.space_page_open("design") {
            return;
        }
        let open = space_gate("design", &state.spaces, state.space_pages.spaces_loaded).open();
        self.ticks = self.ticks.wrapping_add(1);
        app_state.update(cx, |s, cx| {
            if self.ticks.is_multiple_of(SPACES_EVERY) {
                s.refresh_spaces(cx);
            }
            if open {
                s.design_refresh(cx);
            }
        });
    }

    pub(crate) fn main_name(&self, cx: &gpui::App) -> String {
        find_agent(&self.app_state.read(cx).agents, "main").map(|a| a.name.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Dino".to_owned())
    }

    pub(crate) fn send(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        // The composer empties once the server accepts the message (see `render`).
        self.app_state.update(cx, |s, cx| s.design_send(text, cx));
    }

    pub(crate) fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.register_path.read(cx).value().trim().to_owned();
        if path.is_empty() {
            return;
        }
        let name = Some(self.register_name.read(cx).value().trim().to_owned()).filter(|n| !n.is_empty());
        self.app_state.update(cx, |s, cx| s.design_register(path, name, cx));
        self.adding = false;
        self.register_path.update(cx, |i, cx| i.set_value("", window, cx));
        self.register_name.update(cx, |i, cx| i.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        let just_closed = self.menu_closed.take().is_some_and(|(m, at)| m == menu && at.elapsed() < std::time::Duration::from_millis(500));
        self.menu = if self.menu == Some(menu) || just_closed { None } else { Some(menu) };
        cx.notify();
    }

    /// A click outside the open menu closes it.
    pub(crate) fn close_menu_outside(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            self.menu_closed = Some((menu, std::time::Instant::now()));
            cx.notify();
        }
    }

    fn sync_placeholder(&mut self, main: &str, window: &mut Window, cx: &mut Context<Self>) {
        let working = self.app_state.read(cx).space_pages.design.working();
        if self.placeholder_working != Some(working) {
            self.placeholder_working = Some(working);
            let text = if working { format!("Steer {main}…") } else { format!("Ask {main}…") };
            self.composer.update(cx, |c, cx| c.set_placeholder(text, window, cx));
        }
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && (self.menu.take().is_some() || std::mem::take(&mut self.adding)) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The centre while there is no file to show: loading, a failed read, or no files yet.
    fn render_without_file(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = &self.app_state.read(cx).space_pages.design;
        let retry = |id: &'static str, cx: &mut Context<Self>| {
            secondary_button(id).label("Try again").on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.load_design(cx))))
        };
        if !page.files_loaded {
            return Some(message("Loading design files…", None, rush).into_any_element());
        }
        if let Some(err) = page.files_error.clone().filter(|_| page.files.is_empty()) {
            return Some(message("Unable to load design files", Some(err), rush).child(retry("design-retry-files", cx)).into_any_element());
        }
        if page.files.is_empty() {
            let error = page.register_error.clone();
            let registering = page.registering;
            return Some(
                message(
                    "No design files yet",
                    Some("A design file is a folder on this computer. Its subfolders are pages and its .svg and .html files are frames. Main's turns on it can write only there.".to_owned()),
                    rush,
                )
                .child(div().w(px(320.0)).child(self.render_register_form(false, registering, cx)))
                .children(error.map(|e| div().max_w(px(420.0)).text_size(TYPE_SECONDARY).text_color(rush.danger).child(e)))
                .into_any_element(),
            );
        }
        match &page.detail {
            Load::Ready(_) => None,
            Load::Failed(err) => {
                let err = err.clone();
                let retry = secondary_button("design-retry-file").label("Try again").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(id) = this.app_state.read(cx).space_pages.design.active_file_id() {
                        this.app_state.update(cx, |s, cx| {
                            s.space_pages.design.detail = Load::Loading;
                            s.design_open_file(&id, cx);
                        });
                    }
                }));
                Some(message("Unable to open this design file", Some(err), rush).child(retry).into_any_element())
            }
            _ => Some(message("Opening design file…", None, rush).into_any_element()),
        }
    }
}

/// A centred title with an optional line under it.
fn message(title: &str, body: Option<String>, rush: RushTheme) -> gpui::Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .bg(rush.canvas)
        .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
        .child(div().text_size(TYPE_HEADLINE).font_weight(gpui::FontWeight::MEDIUM).text_color(rush.text).child(title.to_owned()))
        .children(body.map(|b| div().max_w(px(420.0)).text_center().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(b)))
}

impl Render for DesignSpaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sent = self.app_state.read(cx).space_pages.design.sent;
        if sent.clear_composer(&mut self.seen_sent) {
            self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        }
        let rush = *cx.rush_theme();
        let gate = {
            let state = self.app_state.read(cx);
            space_gate("design", &state.spaces, state.space_pages.spaces_loaded)
        };
        if !gate.open() {
            return render_gate(self, &DESIGN_GATE, gate, rush, cx);
        }
        let main = self.main_name(cx);
        self.sync_placeholder(&main, window, cx);
        let body = match self.render_without_file(rush, cx) {
            // A loading, failed or empty screen has no header row: its blank top drags.
            Some(center) => div()
                .relative()
                .size_full()
                .child(crate::shell::blank_top_drag("design-blank-top"))
                .child(center)
                .into_any_element(),
            None => {
                let panel = self.render_panel(rush, window, cx);
                let canvas = self.render_canvas(&main, rush, cx);
                let inspector = self.render_inspector(&main, rush, cx);
                let chat = self.render_chat(&main, rush, window, cx);
                h_flex()
                    .size_full()
                    .child(div().w(px(PANEL_WIDTH)).flex_shrink_0().h_full().child(panel))
                    .child(div().flex_1().min_w_0().h_full().child(canvas))
                    .child(
                        v_flex()
                            .w(px(ASIDE_WIDTH))
                            .flex_shrink_0()
                            .h_full()
                            .border_l_1()
                            .border_color(rush.hair)
                            .bg(rush.canvas)
                            .child(inspector)
                            .child(div().flex_1().min_h_0().child(chat)),
                    )
                    .into_any_element()
            }
        };
        div()
            .id("design-space")
            .key_context("DesignSpace")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(body)
            .into_any_element()
    }
}

impl FeedHost for DesignSpaceView {
    fn feed_state(&mut self) -> &mut FeedState {
        &mut self.feed
    }

    fn answer(&mut self, request_id: String, values: Option<serde_json::Value>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| s.design_answer(request_id, values, cx));
    }
}

impl GateHost for DesignSpaceView {
    fn gate_state(&mut self) -> &mut GateState {
        &mut self.gate
    }

    fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
}
