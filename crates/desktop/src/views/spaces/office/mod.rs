//! The Office Space page (docs/features/office.md): the page tree on the left, Home, Trash or the
//! open page's block editor in the middle, and Dino beside a live page on the right.

pub mod api;
mod blocks;
mod bot;
pub mod load;
mod page;
mod tree;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled, Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
};

use crate::models::space_office::{Focus, OfficeView, PagePatch, SAVE_DELAY_MS, is_live};
use crate::models::space_pages::space_gate;
use crate::state::AppState;
use crate::theme::ActiveRushTheme;
use crate::views::spaces::gate::{GateCopy, GateHost, GateState, render_gate};
use crate::views::spaces::mission_feed::{FeedHost, FeedState};

pub(crate) const TREE_WIDTH: f32 = 244.0;
pub(crate) const BOT_WIDTH: f32 = 300.0;
/// Narrower than this, Dino's panel is left out (docs: no layout below about 1000 px yet).
pub(crate) const BOT_MIN_WINDOW: f32 = 1000.0;
/// The page list, the open page and its conversation are reread this often.
const REFRESH: Duration = Duration::from_secs(3);
/// The Spaces list (installed / on) is reread every tenth refresh.
const SPACES_EVERY: u32 = 10;

const OFFICE_GATE: GateCopy = GateCopy {
    space_id: "office",
    source: "builtin:office",
    missing: (
        "Office is not installed",
        "Office keeps your pages in a tree, edits them as blocks, and puts Dino beside every page.",
        "Install Office",
    ),
    off: (
        "Office is turned off",
        "Office keeps your pages in a tree, edits them as blocks, and puts Dino beside every page.",
        "Enable Office",
    ),
};

pub struct OfficeSpaceView {
    pub(crate) app_state: Entity<AppState>,
    /// Accepted sends already cleared from the composer.
    seen_sent: crate::models::space_pages::SentCount,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) gate: GateState,
    pub(crate) feed: FeedState,
    pub(crate) search: Entity<InputState>,
    /// Tree pages whose children are folded away.
    pub(crate) folded: HashSet<String>,
    /// The page whose fields the editor inputs hold.
    pub(crate) editing: Option<String>,
    pub(crate) title: Entity<InputState>,
    pub(crate) block_inputs: HashMap<String, Entity<TextareaState>>,
    pub(crate) cell_inputs: HashMap<String, Entity<InputState>>,
    pub(crate) input_subs: HashMap<String, Subscription>,
    pub(crate) tags_input: Option<Entity<InputState>>,
    pub(crate) ship_input: Entity<InputState>,
    pub(crate) ship_error: Option<&'static str>,
    pub(crate) pending_focus: Option<Focus>,
    /// The Trash page awaiting the second click of Delete.
    pub(crate) confirm_delete: Option<String>,
    pub(crate) composer: Entity<TextareaState>,
    placeholder_working: bool,
    save_generation: u64,
    ticks: u32,
    _subscriptions: Vec<Subscription>,
}

impl OfficeSpaceView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let ship_input = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let composer = cx.new(|cx| TextareaState::new(window, cx).placeholder("Ask Dino…").auto_grow(1, 6).submit_on_enter(true));
        let subs = vec![
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&title, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().replace('\n', " ");
                    this.edit_if_changed(|page| (page.summary.title != text).then(|| PagePatch { title: Some(text.clone()), ..Default::default() }), cx);
                }
            }),
            cx.subscribe_in(&ship_input, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_ship_date(cx),
                _ => {}
            }),
            cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.app_state.update(cx, |s, _| s.space_pages.office.ask_error = None);
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => this.ask(window, cx),
                _ => {}
            }),
            cx.observe(&app_state, |_, _, cx| cx.notify()),
        ];
        app_state.update(cx, |s, cx| s.load_office(cx));
        Self::start_refresh(app_state.clone(), cx);
        let seen_sent = app_state.read(cx).space_pages.office.sent;
        Self {
            seen_sent,
            app_state,
            focus_handle: cx.focus_handle(),
            gate: GateState::default(),
            feed: FeedState::default(),
            search,
            folded: HashSet::new(),
            editing: None,
            title,
            block_inputs: HashMap::new(),
            cell_inputs: HashMap::new(),
            input_subs: HashMap::new(),
            tags_input: None,
            ship_input,
            ship_error: None,
            pending_focus: None,
            confirm_delete: None,
            composer,
            placeholder_working: false,
            save_generation: 0,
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
        if !state.server_status.is_ready() || !state.space_page_open("office") {
            return;
        }
        let open = space_gate("office", &state.spaces, state.space_pages.spaces_loaded).open();
        self.ticks = self.ticks.wrapping_add(1);
        app_state.update(cx, |s, cx| {
            if self.ticks.is_multiple_of(SPACES_EVERY) {
                s.refresh_spaces(cx);
            }
            if open {
                s.load_office(cx);
            }
        });
    }

    /// Records an edit of the open page (when `make` returns one) and schedules its save.
    pub(crate) fn edit_if_changed(&mut self, make: impl FnOnce(&crate::models::space_office::Page) -> Option<PagePatch>, cx: &mut Context<Self>) {
        let Some(page) = self.app_state.read(cx).space_pages.office.shown_page() else {
            return;
        };
        if self.editing.as_deref() != Some(page.summary.id.as_str()) {
            return;
        }
        let Some(patch) = make(&page) else {
            return;
        };
        let id = page.summary.id.clone();
        self.app_state.update(cx, |s, cx| s.office_edit(&id, patch, cx));
        self.schedule_save(cx);
    }

    /// Saves about a second after typing stops.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_generation += 1;
        let generation = self.save_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(SAVE_DELAY_MS)).await;
            let _ = this.update(cx, |view, cx| {
                if view.save_generation == generation {
                    view.app_state.update(cx, |s, cx| s.office_flush(cx));
                }
            });
        })
        .detach();
    }

    fn commit_ship_date(&mut self, cx: &mut Context<Self>) {
        let text = self.ship_input.read(cx).value().to_string();
        match crate::models::space_office::parse_ship_date(&text) {
            Ok(date) => {
                self.ship_error = None;
                self.edit_if_changed(
                    |page| {
                        (page.properties.ship_date != date).then(|| {
                            let mut properties = page.properties.clone();
                            properties.ship_date = date.clone();
                            PagePatch { properties: Some(properties), ..Default::default() }
                        })
                    },
                    cx,
                );
            }
            Err(err) => self.ship_error = Some(err),
        }
        cx.notify();
    }

    pub(crate) fn ask(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        // The composer empties once the server accepts the question (see `render`).
        self.app_state.update(cx, |s, cx| s.office_ask(text, cx));
    }

    fn sync_placeholder(&mut self, main: &str, window: &mut Window, cx: &mut Context<Self>) {
        let working = self.app_state.read(cx).space_pages.office.working();
        if working != self.placeholder_working {
            self.placeholder_working = working;
            let text = if working { format!("Steer {main}…") } else { format!("Ask {main}…") };
            self.composer.update(cx, |c, cx| c.set_placeholder(text, window, cx));
        }
    }

    /// The block whose `/` menu is open, and the highlighted option.
    pub(crate) fn slash(&self, cx: &gpui::App) -> Option<(String, usize)> {
        self.app_state.read(cx).space_pages.office.slash.clone()
    }

    pub(crate) fn set_slash(&mut self, slash: Option<(String, usize)>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, _| s.space_pages.office.slash = slash);
        cx.notify();
    }

    pub(crate) fn take_slash(&mut self, cx: &mut Context<Self>) -> Option<(String, usize)> {
        let open = self.slash(cx);
        if open.is_some() {
            self.set_slash(None, cx);
        }
        open
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.take_slash(cx).is_some() || self.confirm_delete.take().is_some() || self.tags_input.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Render for OfficeSpaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sent = self.app_state.read(cx).space_pages.office.sent;
        if sent.clear_composer(&mut self.seen_sent) {
            self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        }
        let rush = *cx.rush_theme();
        let gate = {
            let state = self.app_state.read(cx);
            space_gate("office", &state.spaces, state.space_pages.spaces_loaded)
        };
        if !gate.open() {
            return render_gate(self, &OFFICE_GATE, gate, rush, cx);
        }
        let (show_bot, main) = {
            let state = self.app_state.read(cx);
            let page = &state.space_pages.office;
            let live = page.shown_page().is_some_and(|p| !p.summary.trashed && is_live(&page.pages, &p.summary.id));
            let main = crate::models::space_office::office_team(&state.agents)[0].1.clone();
            (page.view == OfficeView::Page && live, main)
        };
        self.sync_placeholder(&main, window, cx);
        let wide = f32::from(window.viewport_size().width) >= BOT_MIN_WINDOW;
        let tree = self.render_tree(rush, window, cx);
        let center = self.render_center(rush, window, cx);
        let bot = (show_bot && wide).then(|| self.render_bot(&main, rush, window, cx));
        h_flex()
            .id("office-space")
            .key_context("OfficeSpace")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(tree)
            .child(div().flex_1().min_w_0().h_full().bg(rush.canvas).child(center))
            .children(bot.map(|b| div().w(px(BOT_WIDTH)).flex_shrink_0().h_full().child(b)))
            .into_any_element()
    }
}

impl FeedHost for OfficeSpaceView {
    fn feed_state(&mut self) -> &mut FeedState {
        &mut self.feed
    }

    fn answer(&mut self, request_id: String, values: Option<serde_json::Value>, command: Option<String>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| s.office_answer(request_id, values, command, cx));
    }
}

impl GateHost for OfficeSpaceView {
    fn gate_state(&mut self) -> &mut GateState {
        &mut self.gate
    }

    fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
}
