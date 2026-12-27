//! Global Built-in Browser pane (`BrowserPane`).
//!
//! Lives inside `RootShell` across page switches, renders either side-by-side (Split) or
//! full-width (Expanded), and overlays GPUI comment/mini-thread popovers over `WKWebView`.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, NativeView,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, Selectable as _, h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::browser::pins::{BrowserPin, PinStatus, PinStore, PinTarget};
use crate::browser::{
    BrowserEvent, PickedPoint, annotate_screenshot, canonical_page_key, normalize_url,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, header_icon_button, window_drag};
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{
    ActiveRushTheme as _, DotTone, ICON_SM, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    action_icon, floating_surface, ghost_button, primary_button, status_dot, toolbar_group,
    toolbar_search_with,
};

mod dispatch;
mod popover;

use dispatch::GroupSummary;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const MAX_TAB_ERRORS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewportPreset {
    Full,
    Desktop,
    Tablet,
    Phone,
}

impl ViewportPreset {
    fn width(self) -> Option<f32> {
        match self {
            Self::Full => None,
            Self::Desktop => Some(1440.0),
            Self::Tablet => Some(834.0),
            Self::Phone => Some(390.0),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Full => "Full Width",
            Self::Desktop => "Desktop (1440px)",
            Self::Tablet => "Tablet (834px)",
            Self::Phone => "Phone (390px)",
        }
    }
}

struct TabEntry {
    id: uuid::Uuid,
    url: String,
    title: String,
    can_go_back: bool,
    can_go_forward: bool,
    is_loading: bool,
    progress: f64,
    private: bool,
    errors: Vec<String>,
    selection: String,
    #[cfg(target_os = "macos")]
    tab: Option<crate::browser::BrowserTab>,
    #[cfg(target_os = "macos")]
    view: Option<NativeView>,
    starting: bool,
    last_page_key: String,
}

impl TabEntry {
    fn empty(private: bool) -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            url: String::new(),
            title: if private {
                "Private Tab".to_owned()
            } else {
                "New Tab".to_owned()
            },
            can_go_back: false,
            can_go_forward: false,
            is_loading: false,
            progress: 0.0,
            private,
            errors: Vec::new(),
            selection: String::new(),
            #[cfg(target_os = "macos")]
            tab: None,
            #[cfg(target_os = "macos")]
            view: None,
            starting: false,
            last_page_key: String::new(),
        }
    }

    fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        if !self.url.trim().is_empty() {
            return self
                .url
                .strip_prefix("https://")
                .or_else(|| self.url.strip_prefix("http://"))
                .unwrap_or(&self.url)
                .to_owned();
        }
        if self.private {
            "Private Tab".to_owned()
        } else {
            "New Tab".to_owned()
        }
    }
}

#[derive(Clone)]
struct OpenPinState {
    pin_id: String,
    pos: (f64, f64),
    visible: bool,
}

pub struct BrowserPane {
    app_state: Entity<AppState>,
    tabs: Vec<TabEntry>,
    active_tab: usize,
    url_input: Entity<InputState>,
    draft_input: Entity<TextareaState>,
    reply_input: Entity<TextareaState>,
    viewport: ViewportPreset,
    comment_mode: bool,
    pins: PinStore,
    open_pin: Option<OpenPinState>,
    groups: Vec<GroupSummary>,
    last_target: Option<PinTarget>,
    reloaded_pins: HashSet<String>,
    attach_fresh_shot: bool,
    sending_pin_ids: HashSet<String>,
    notice: Option<(String, std::time::Instant)>,
    show_resolved_panel: bool,
    viewport_bounds: (f32, f32),
    _poll_task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl BrowserPane {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scope = app_state
            .read(cx)
            .server_identity()
            .and_then(|id| serde_json::to_string(&id).ok())
            .unwrap_or_else(|| "default".to_owned());
        let pins = PinStore::load(PinStore::default_path(), scope);
        let url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Enter URL or search…"));
        let draft_input =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("Comment… type @ to tag a bot"));
        let reply_input = cx.new(|cx| TextareaState::new(window, cx).placeholder("Reply…"));

        let url_sub = cx.subscribe_in(&url_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let raw = this.url_input.read(cx).value().to_string();
                if let Some(url) = normalize_url(&raw) {
                    this.navigate_active(url, window, cx);
                } else if !raw.trim().is_empty() {
                    this.set_notice("Only http:// and https:// addresses are allowed.", cx);
                }
            }
        });
        let draft_sub = cx.subscribe_in(&draft_input, window, |this, _, event, _, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            ) && let Some(open) = this.open_pin.clone()
                && let Some(pin) = this.pins.get(&open.pin_id)
                && pin.status == PinStatus::Draft
            {
                let target = pin
                    .target
                    .clone()
                    .or_else(|| this.last_target.clone())
                    .unwrap_or_else(|| this.app_state.read(cx).current_feedback_target());
                let note = this.draft_input.read(cx).value().to_string();
                this.send_pins(vec![open.pin_id], target, Some(note), cx);
            } else {
                cx.notify();
            }
        });
        let reply_sub = cx.subscribe_in(&reply_input, window, |this, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            ) && let Some(open) = this.open_pin.clone()
            {
                this.submit_pin_reply(&open.pin_id, window, cx);
            }
        });

        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let keep = this.update(cx, |this, cx| {
                    this.poll_pin_threads(cx);
                    if let Some((_, at)) = &this.notice
                        && at.elapsed() > Duration::from_secs(4)
                    {
                        this.notice = None;
                        cx.notify();
                    }
                });
                if keep.is_err() {
                    break;
                }
            }
        });

        let mut pane = Self {
            app_state,
            tabs: vec![TabEntry::empty(false)],
            active_tab: 0,
            url_input,
            draft_input,
            reply_input,
            viewport: ViewportPreset::Full,
            comment_mode: false,
            pins,
            open_pin: None,
            groups: Vec::new(),
            last_target: None,
            reloaded_pins: HashSet::new(),
            attach_fresh_shot: false,
            sending_pin_ids: HashSet::new(),
            notice: None,
            show_resolved_panel: false,
            viewport_bounds: (960.0, 640.0),
            _poll_task: poll_task,
            _subscriptions: vec![url_sub, draft_sub, reply_sub],
        };
        pane.refresh_groups(cx);
        pane
    }

    /// Opens `url` in the active tab (if empty) or a new tab.
    pub fn open_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(normalized) = normalize_url(&url) else {
            self.set_notice("Unsupported URL.", cx);
            return;
        };
        if self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| !t.url.is_empty())
        {
            self.new_tab(false, Some(normalized), window, cx);
        } else {
            self.navigate_active(normalized, window, cx);
        }
    }

    pub fn new_tab(
        &mut self,
        private: bool,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entry = TabEntry::empty(private);
        if let Some(url) = url {
            entry.url = url;
        }
        self.tabs.push(entry);
        self.active_tab = self.tabs.len() - 1;
        self.open_pin = None;
        self.sync_url_bar(window, cx);
        self.ensure_active_tab_started(window, cx);
        cx.notify();
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 {
            self.app_state.update(cx, |s, cx| s.close_browser(cx));
            return;
        }
        self.tabs.remove(self.active_tab);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.open_pin = None;
        self.sync_url_bar(window, cx);
        self.sync_overlay_pins();
        cx.notify();
    }

    pub fn set_quiet(&self, quiet: bool) {
        #[cfg(target_os = "macos")]
        for entry in &self.tabs {
            if let Some(tab) = &entry.tab {
                tab.quiet(quiet);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = quiet;
    }

    fn navigate_active(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.tabs.get_mut(self.active_tab) {
            entry.url = url.clone();
            entry.errors.clear();
            entry.selection.clear();
            #[cfg(target_os = "macos")]
            if let Some(tab) = &entry.tab {
                tab.reset_errors();
                tab.navigate(&url);
            }
        }
        self.open_pin = None;
        self.sync_url_bar(window, cx);
        self.ensure_active_tab_started(window, cx);
        cx.notify();
    }

    fn sync_url_bar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.url_input
            .update(cx, |input, cx| input.set_value(url, window, cx));
    }

    fn set_notice(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some((text.into(), std::time::Instant::now()));
        cx.notify();
    }

    fn current_url(&self) -> String {
        self.tabs
            .get(self.active_tab)
            .map(|t| t.url.clone())
            .unwrap_or_default()
    }

    fn set_pin_target(&mut self, pin_id: &str, target: PinTarget, cx: &mut Context<Self>) {
        if let Some(pin) = self.pins.get_mut(pin_id) {
            pin.target = Some(target.clone());
            let _ = self.pins.save();
        }
        self.last_target = Some(target);
        cx.notify();
    }

    fn apply_draft_mention(
        &mut self,
        pin_id: &str,
        target: PinTarget,
        handle: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_pin_target(pin_id, target, cx);
        let current = self.draft_input.read(cx).value().to_string();
        if let Some(at_idx) = current.rfind('@') {
            let next = format!("{}@{handle} ", &current[..at_idx]);
            self.draft_input
                .update(cx, |input, cx| input.set_value(next, window, cx));
        }
    }

    fn save_draft_note(&mut self, pin_id: &str, cx: &mut Context<Self>) {
        let note = self.draft_input.read(cx).value().to_string();
        if let Some(pin) = self.pins.get_mut(pin_id)
            && pin.status == PinStatus::Draft
        {
            pin.note = note;
            let _ = self.pins.save();
        }
    }

    fn toggle_pin_screenshot(&mut self, pin_id: &str, cx: &mut Context<Self>) {
        if let Some(pin) = self.pins.get_mut(pin_id) {
            pin.attach_screenshot = !pin.attach_screenshot;
            let _ = self.pins.save();
            cx.notify();
        }
    }

    fn delete_pin(&mut self, pin_id: &str, cx: &mut Context<Self>) {
        if let Some(removed) = self.pins.remove(pin_id) {
            crate::browser::pins::remove_screenshot(removed.screenshot_path.as_deref());
        }
        if self.open_pin.as_ref().is_some_and(|o| o.pin_id == pin_id) {
            self.open_pin = None;
        }
        self.sync_overlay_pins();
        cx.notify();
    }

    fn resolve_pin(&mut self, pin_id: &str, cx: &mut Context<Self>) {
        self.pins.resolve(pin_id);
        if self.open_pin.as_ref().is_some_and(|o| o.pin_id == pin_id) {
            self.open_pin = None;
        }
        self.sync_overlay_pins();
        cx.notify();
    }

    fn reopen_pin(&mut self, pin_id: &str, cx: &mut Context<Self>) {
        self.pins.reopen(pin_id);
        self.sync_overlay_pins();
        cx.notify();
    }

    fn close_pin_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open_pin.take() {
            self.save_draft_note(&open.pin_id, cx);
        }
        self.sync_overlay_pins();
        cx.notify();
    }

    fn open_pin_at(
        &mut self,
        pin_id: String,
        pos: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pin) = self.pins.get_mut(&pin_id) else {
            return;
        };
        pin.unread = false;
        let is_draft = pin.status == PinStatus::Draft;
        let note = pin.note.clone();
        let _ = self.pins.save();

        self.attach_fresh_shot = self.reloaded_pins.contains(&pin_id);
        if is_draft {
            self.draft_input
                .update(cx, |input, cx| input.set_value(note, window, cx));
        } else {
            self.reply_input
                .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        }
        self.open_pin = Some(OpenPinState {
            pin_id: pin_id.clone(),
            pos,
            visible: true,
        });
        self.sync_overlay_pins();
        self.poll_pin_threads(cx);
        cx.notify();
    }

    fn submit_pin_reply(&mut self, pin_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let pin_id = pin_id.to_owned();
        self.reply_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));

        #[cfg(target_os = "macos")]
        if self.attach_fresh_shot
            && let Some(tab) = self.tabs.get(self.active_tab).and_then(|t| t.tab.as_ref())
        {
            let (tx, rx) = futures::channel::oneshot::channel();
            tab.snapshot(move |shot| {
                let _ = tx.send(shot);
            });
            let pid = pin_id.clone();
            cx.spawn(async move |this, cx| {
                let png = rx.await.ok().and_then(Result::ok);
                let _ = this.update(cx, |this, cx| {
                    this.send_pin_followup(pid, text, png, cx);
                });
            })
            .detach();
            return;
        }
        self.send_pin_followup(pin_id, text, None, cx);
    }

    fn toggle_comment_mode(&mut self, cx: &mut Context<Self>) {
        self.comment_mode = !self.comment_mode;
        #[cfg(target_os = "macos")]
        if let Some(tab) = self.tabs.get(self.active_tab).and_then(|t| t.tab.as_ref()) {
            tab.set_comment_mode(self.comment_mode);
        }
        cx.notify();
    }

    fn sync_overlay_pins(&self) {
        #[cfg(target_os = "macos")]
        if let Some(entry) = self.tabs.get(self.active_tab)
            && let Some(tab) = &entry.tab
        {
            let specs: Vec<_> = self
                .pins
                .active_pins_for_page(&entry.url)
                .into_iter()
                .map(BrowserPin::overlay_spec)
                .collect();
            let active = self.open_pin.as_ref().map(|o| o.pin_id.as_str());
            tab.sync_pins(&specs, active);
        }
    }

    fn create_pin_from_point(
        &mut self,
        point: PickedPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page_url = if point.url.is_empty() {
            self.current_url()
        } else {
            point.url.clone()
        };
        if page_url.is_empty() {
            return;
        }
        let pin_id = uuid::Uuid::new_v4().to_string();
        let number = self.pins.next_number_for_page(&page_url);
        let errors = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.errors.clone())
            .unwrap_or_default();
        let target = if !self.app_state.read(cx).browser_expanded {
            self.app_state.read(cx).current_feedback_target()
        } else {
            self.last_target
                .clone()
                .unwrap_or_else(|| self.app_state.read(cx).current_feedback_target())
        };
        let anchor_x = point.rect[0] + point.rect[2] * point.rel[0];
        let anchor_y = point.rect[1] + point.rect[3] * point.rel[1];
        let viewport = point.viewport;
        let rect = point.rect;
        let region = point.region;

        let pin = BrowserPin {
            id: pin_id.clone(),
            number,
            page_key: canonical_page_key(&page_url),
            url: page_url,
            title: point.title.clone(),
            point,
            note: String::new(),
            screenshot_path: None,
            attach_screenshot: true,
            attach_errors: !errors.is_empty(),
            console_errors: errors,
            target: Some(target),
            batch_id: None,
            thread: None,
            replies: Vec::new(),
            unread: false,
            status: PinStatus::Draft,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        self.pins.add(pin);
        self.comment_mode = false;
        #[cfg(target_os = "macos")]
        if let Some(tab) = self.tabs.get(self.active_tab).and_then(|t| t.tab.as_ref()) {
            tab.set_comment_mode(false);
        }
        self.open_pin_at(pin_id.clone(), (anchor_x, anchor_y), window, cx);

        #[cfg(target_os = "macos")]
        if let Some(tab) = self.tabs.get(self.active_tab).and_then(|t| t.tab.as_ref()) {
            let (tx, rx) = futures::channel::oneshot::channel();
            tab.snapshot(move |res| {
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                let Ok(Ok(raw_png)) = rx.await else {
                    return;
                };
                let annotated =
                    annotate_screenshot(&raw_png, viewport, Some(rect), region).unwrap_or(raw_png);
                let Ok(path) = PinStore::save_screenshot(&pin_id, &annotated) else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(pin) = this.pins.get_mut(&pin_id) {
                        pin.screenshot_path = Some(path);
                        let _ = this.pins.save();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (viewport, rect, region);
    }

    fn ensure_active_tab_started(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let Some(entry) = self.tabs.get_mut(self.active_tab) else {
                return;
            };
            if entry.tab.is_some() || entry.starting || entry.url.is_empty() {
                return;
            }
            let tab_id = entry.id;
            let private = entry.private;
            let url = entry.url.clone();
            let api_url = self.app_state.read(cx).active_server_api_url();
            let blocked_port = crate::browser::loopback_api_port(api_url.as_deref());
            let dark = cx.rush_theme().is_dark;
            let size = (
                f64::from(self.viewport_bounds.0.max(320.0)),
                f64::from(self.viewport_bounds.1.max(240.0)),
            );
            let (tell, mut told) = mpsc::unbounded();
            let (tab, view) = match crate::browser::BrowserTab::new_attached(
                size,
                &url,
                private,
                blocked_port,
                dark,
                move |event| {
                    let _ = tell.unbounded_send(event);
                },
                window,
                cx,
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    self.set_notice(format!("Could not start browser: {err}"), cx);
                    return;
                }
            };
            keep_browser_keys(&view);
            if let Some(entry) = self.tabs.get_mut(self.active_tab) {
                entry.tab = Some(tab);
                entry.view = Some(view);
                entry.starting = false;
            }
            cx.spawn_in(window, async move |this, cx| {
                while let Some(event) = told.next().await {
                    let ok = this.update_in(cx, |this, window, cx| {
                        this.handle_event(tab_id, event, window, cx);
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            })
            .detach();
            self.sync_overlay_pins();
            cx.notify();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (window, cx);
    }

    #[cfg(target_os = "macos")]
    fn handle_event(
        &mut self,
        tab_id: uuid::Uuid,
        event: BrowserEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let is_active = idx == self.active_tab;
        match event {
            BrowserEvent::Navigated {
                url,
                title,
                can_go_back,
                can_go_forward,
                is_loading,
                progress,
            } => {
                let page_key = canonical_page_key(&url);
                let reloaded_same =
                    !page_key.is_empty() && page_key == self.tabs[idx].last_page_key && !is_loading;
                let entry = &mut self.tabs[idx];
                entry.url = url.clone();
                if !title.is_empty() {
                    entry.title = title;
                }
                entry.can_go_back = can_go_back;
                entry.can_go_forward = can_go_forward;
                entry.is_loading = is_loading;
                entry.progress = progress;
                if !is_loading && !page_key.is_empty() {
                    entry.last_page_key = page_key;
                }
                if reloaded_same {
                    for pin in self.pins.active_pins_for_page(&url) {
                        if pin.status == PinStatus::Replied || pin.status == PinStatus::Waiting {
                            self.reloaded_pins.insert(pin.id.clone());
                        }
                    }
                }
                if is_active {
                    self.sync_url_bar(window, cx);
                    if !is_loading {
                        self.sync_overlay_pins();
                    }
                }
                cx.notify();
            }
            BrowserEvent::PageError(err) => {
                let errors = &mut self.tabs[idx].errors;
                if errors.len() < MAX_TAB_ERRORS && !errors.contains(&err) {
                    errors.push(err);
                    cx.notify();
                }
            }
            BrowserEvent::SelectionChanged(text) => {
                self.tabs[idx].selection = text;
                if is_active {
                    cx.notify();
                }
            }
            BrowserEvent::PointPicked(point) => {
                if is_active {
                    self.create_pin_from_point(*point, window, cx);
                }
            }
            BrowserEvent::PinClicked { pin_id, x, y } => {
                if is_active {
                    self.open_pin_at(pin_id, (x, y), window, cx);
                }
            }
            BrowserEvent::PinPosition {
                pin_id,
                x,
                y,
                visible,
            } => {
                if is_active
                    && let Some(open) = &mut self.open_pin
                    && open.pin_id == pin_id
                {
                    open.pos = (x, y);
                    open.visible = visible;
                    cx.notify();
                }
            }
            BrowserEvent::OpenUrlInNewTab(url) => {
                self.new_tab(false, Some(url), window, cx);
            }
            BrowserEvent::DownloadFinished { filename, .. } => {
                self.set_notice(format!("Downloaded {filename}"), cx);
            }
            BrowserEvent::DownloadFailed(err) => {
                self.set_notice(format!("Download failed: {err}"), cx);
            }
            BrowserEvent::ProcessTerminated => {
                self.tabs[idx].tab = None;
                self.tabs[idx].view = None;
                self.set_notice("This page stopped responding.", cx);
            }
        }
    }

    fn render_header(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entry = self.tabs.get(self.active_tab);
        let can_back = entry.is_some_and(|e| e.can_go_back);
        let can_fwd = entry.is_some_and(|e| e.can_go_forward);
        let loading = entry.is_some_and(|e| e.is_loading);
        let url = entry.map(|e| e.url.clone()).unwrap_or_default();
        let error_count = entry.map_or(0, |e| e.errors.len());
        let active_pin_count = if url.is_empty() {
            0
        } else {
            self.pins.active_pins_for_page(&url).len()
        };
        let expanded = self.app_state.read(cx).browser_expanded;
        let pane = cx.entity().downgrade();
        let viewport = self.viewport;
        let show_resolved = self.show_resolved_panel;

        let wide_header = self.viewport_bounds.0 >= 620.0;
        let pane_for_vp = pane.clone();
        let build_viewport_menu = move |menu: Menu| {
            [
                ViewportPreset::Full,
                ViewportPreset::Desktop,
                ViewportPreset::Tablet,
                ViewportPreset::Phone,
            ]
            .into_iter()
            .fold(menu, |menu, preset| {
                let pane = pane_for_vp.clone();
                menu.item(
                    MenuItem::new(preset.label())
                        .checked(preset == viewport)
                        .on_click(move |_, _, cx| {
                            let _ = pane.update(cx, |this, cx| {
                                this.viewport = preset;
                                cx.notify();
                            });
                        }),
                )
            })
        };
        let reload_suffix = action_icon(
            "browser-reload",
            if loading {
                KitIcon::X
            } else {
                KitIcon::RotateCw
            },
            if loading { "Stop" } else { "Reload page" },
        )
        .on_click(cx.listener(move |this, _, _, _| {
            #[cfg(target_os = "macos")]
            if let Some(tab) = this.tabs.get(this.active_tab).and_then(|t| t.tab.as_ref()) {
                if loading {
                    tab.stop();
                } else {
                    tab.reload();
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = this;
        }));
        let more_btn = header_icon_button("browser-more", KitIcon::Ellipsis, "More")
            .dropdown_menu({
                let pane = cx.entity().downgrade();
                let url_ext = url.clone();
                let url_copy = url.clone();
                let vp_menu = build_viewport_menu.clone();
                move |menu: Menu, _, _| {
                    let p1 = pane.clone();
                    let p2 = pane.clone();
                    let p3 = pane.clone();
                    let p4 = pane.clone();
                    let p5 = pane.clone();
                    let ext = url_ext.clone();
                    let copy = url_copy.clone();
                    menu.item(MenuItem::new("New Tab").on_click(move |_, window, cx| {
                        let _ = p1.update(cx, |this, cx| {
                            this.new_tab(false, None, window, cx);
                        });
                    }))
                    .item(
                        MenuItem::new("New Private Tab").on_click(move |_, window, cx| {
                            let _ = p2.update(cx, |this, cx| {
                                this.new_tab(true, None, window, cx);
                            });
                        }),
                    )
                    .when(!wide_header, |menu| {
                        menu.separator()
                            .submenu("Viewport", vp_menu(Menu::default()))
                    })
                    .when(error_count > 0, |menu| {
                        let label = if error_count == 1 {
                            "Console Errors (1)".to_owned()
                        } else {
                            format!("Console Errors ({error_count})")
                        };
                        menu.separator().item(MenuItem::new(label).disabled(true))
                    })
                    .separator()
                    .item(
                        MenuItem::new("Open DevTools")
                            .disabled(ext.is_empty())
                            .on_click(move |_, _, cx| {
                                let _ = p5.update(cx, |this, _| {
                                    #[cfg(target_os = "macos")]
                                    if let Some(tab) =
                                        this.tabs.get(this.active_tab).and_then(|t| t.tab.as_ref())
                                    {
                                        tab.open_devtools();
                                    }
                                    #[cfg(not(target_os = "macos"))]
                                    let _ = this;
                                });
                            }),
                    )
                    .item(
                        MenuItem::new("Open in External Browser")
                            .disabled(ext.is_empty())
                            .on_click(move |_, _, _| {
                                crate::views::links::open_external_link(&ext);
                            }),
                    )
                    .item(
                        MenuItem::new("Copy Link")
                            .disabled(copy.is_empty())
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy.clone(),
                                ));
                            }),
                    )
                    .separator()
                    .item(
                        MenuItem::new("Show Resolved Pins")
                            .checked(show_resolved)
                            .on_click(move |_, _, cx| {
                                let _ = p3.update(cx, |this, cx| {
                                    this.show_resolved_panel = !this.show_resolved_panel;
                                    cx.notify();
                                });
                            }),
                    )
                    .item(
                        MenuItem::new("Clear Resolved Pins").destructive().on_click(
                            move |_, _, cx| {
                                let _ = p4.update(cx, |this, cx| {
                                    let cur = this.current_url();
                                    let removed = this.pins.clear_resolved_for_page(&cur);
                                    this.set_notice(
                                        if removed == 1 {
                                            "Cleared 1 resolved pin.".to_owned()
                                        } else {
                                            format!("Cleared {removed} resolved pins.")
                                        },
                                        cx,
                                    );
                                });
                            },
                        ),
                    )
                }
            })
            .into_any_element();
        let comment_btn = header_icon_button(
            "browser-comment",
            KitIcon::MessageSquareText,
            if active_pin_count > 0 {
                "Comment on page"
            } else {
                "Comment"
            },
        )
        .selected(self.comment_mode)
        .toggled(self.comment_mode)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_comment_mode(cx)))
        .into_any_element();
        let tools_group = if wide_header {
            let vp_btn = header_icon_button("browser-viewport", KitIcon::Monitor, viewport.label())
                .dropdown_menu(move |menu: Menu, _, _| build_viewport_menu(menu))
                .into_any_element();
            toolbar_group([comment_btn, vp_btn, more_btn], &rush)
        } else {
            toolbar_group([comment_btn, more_btn], &rush)
        };

        window_drag(h_flex().id("browser-header"))
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px(crate::shell::HEADER_EDGE_INSET)
            .gap_2()
            .items_center()
            .child(toolbar_group(
                [
                    header_icon_button("browser-back", KitIcon::ArrowLeft, "Back")
                        .disabled(!can_back)
                        .on_click(cx.listener(|this, _, _, _| {
                            #[cfg(target_os = "macos")]
                            if let Some(tab) =
                                this.tabs.get(this.active_tab).and_then(|t| t.tab.as_ref())
                            {
                                tab.go_back();
                            }
                            #[cfg(not(target_os = "macos"))]
                            let _ = this;
                        })),
                    header_icon_button("browser-forward", KitIcon::ArrowRight, "Forward")
                        .disabled(!can_fwd)
                        .on_click(cx.listener(|this, _, _, _| {
                            #[cfg(target_os = "macos")]
                            if let Some(tab) =
                                this.tabs.get(this.active_tab).and_then(|t| t.tab.as_ref())
                            {
                                tab.go_forward();
                            }
                            #[cfg(not(target_os = "macos"))]
                            let _ = this;
                        })),
                ],
                &rush,
            ))
            .child(div().flex_1().min_w_0().child(toolbar_search_with(
                &self.url_input,
                &rush,
                |input| {
                    input.cleanable(false).w_full().suffix(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .when(error_count > 0 && wide_header, |row| {
                                row.child(status_dot(DotTone::Bad, &rush)).child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(if error_count == 1 {
                                            "1 error".to_owned()
                                        } else {
                                            format!("{error_count} errors")
                                        }),
                                )
                            })
                            .when(error_count > 0 && !wide_header, |row| {
                                row.child(status_dot(DotTone::Bad, &rush))
                            })
                            .child(reload_suffix),
                    )
                },
            )))
            .child(tools_group)
            .child(toolbar_group(
                [
                    header_icon_button(
                        "browser-expand",
                        if expanded {
                            KitIcon::PanelLeft
                        } else {
                            KitIcon::Maximize
                        },
                        if expanded {
                            "Split view"
                        } else {
                            "Expand browser"
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state
                            .update(cx, |s, cx| s.set_browser_expanded(!expanded, cx));
                    })),
                    header_icon_button("browser-close", KitIcon::X, "Close browser").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.app_state.update(cx, |s, cx| s.close_browser(cx));
                        }),
                    ),
                ],
                &rush,
            ))
            .into_any_element()
    }

    fn render_tab_bar(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tabs.len() <= 1 {
            return None;
        }
        Some(
            div()
                .px(crate::shell::HEADER_EDGE_INSET)
                .pb_2()
                .flex_shrink_0()
                .child(
                    crate::theme::toolbar_face(h_flex(), &rush)
                        .w_full()
                        .p(crate::theme::toolbar_padding(&rush))
                        .gap_1()
                        .items_center()
                        .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                            let active = i == self.active_tab;
                            h_flex()
                                .id(("browser-tab", i))
                                .max_w(px(180.0))
                                .h(crate::theme::CONTROL_HEIGHT)
                                .min_w_0()
                                .px_2()
                                .gap_1()
                                .rounded(RADIUS_PILL)
                                .items_center()
                                .cursor_pointer()
                                .when(active, |el| el.bg(rush.selection))
                                .when(!active, |el| el.hover(|s| s.bg(rush.fill)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.active_tab = i;
                                    this.open_pin = None;
                                    this.sync_url_bar(window, cx);
                                    this.sync_overlay_pins();
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .type_size(TYPE_MICRO)
                                        .text_color(if active {
                                            rush.text
                                        } else {
                                            rush.text_muted
                                        })
                                        .child(tab.display_title()),
                                )
                                .child(
                                    div()
                                        .id(("browser-tab-close", i))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.active_tab = i;
                                            this.close_active_tab(window, cx);
                                        }))
                                        .child(
                                            Icon::new(KitIcon::X)
                                                .size(ICON_SM)
                                                .text_color(rush.icon),
                                        ),
                                )
                        }))
                        .child(
                            header_icon_button("browser-tab-add", KitIcon::Plus, "New tab")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.new_tab(false, None, window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_empty_tab(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.pins.recent_page_urls(5);
        let quick = ["http://localhost:3000", "http://localhost:5173"];
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(if crate::browser::AVAILABLE {
                        "Enter a URL above to browse and leave pinned feedback for your bots."
                    } else {
                        "Built-in Browser runs on macOS. Use External Browser to open links."
                    }),
            )
            .when(crate::browser::AVAILABLE, |col| {
                col.child(h_flex().gap_2().children(quick.into_iter().enumerate().map(
                    |(i, url)| {
                        ghost_button(("browser-quick", i))
                            .label(url)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.navigate_active(url.to_owned(), window, cx);
                            }))
                    },
                )))
            })
            .when(!recent.is_empty() && crate::browser::AVAILABLE, |col| {
                col.child(v_flex().pt_2().gap_1().items_center().children(
                    recent.into_iter().enumerate().map(|(i, (url, title))| {
                        let open_url = url.clone();
                        let label = if title.is_empty() { url } else { title };
                        ghost_button(("browser-recent", i))
                            .label(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.navigate_active(open_url.clone(), window, cx);
                            }))
                    }),
                ))
            })
            .into_any_element()
    }

    fn render_batch_bar(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let url = self.current_url();
        if url.is_empty() {
            return None;
        }
        let drafts: Vec<String> = self
            .pins
            .draft_pins_for_page(&url)
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        if drafts.len() < 2 {
            return None;
        }
        let count = drafts.len();
        let target = self
            .last_target
            .clone()
            .unwrap_or_else(|| self.app_state.read(cx).current_feedback_target());
        let send_ids = drafts.clone();
        let discard_ids = drafts;
        Some(
            h_flex()
                .id("browser-batch-wrap")
                .absolute()
                .bottom(px(16.0))
                .left_0()
                .right_0()
                .justify_center()
                .child(crate::theme::floating_toolbar(
                    h_flex()
                        .id("browser-batch-bar")
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .rounded_full()
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                            window.prevent_default()
                        })
                        .child(
                            ghost_button("browser-batch-discard")
                                .label("Discard Drafts")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    for id in &discard_ids {
                                        this.delete_pin(id, cx);
                                    }
                                })),
                        )
                        .child(
                            primary_button("browser-batch-send")
                                .label(format!("Send {count} to {}", target.display_name()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send_pins(send_ids.clone(), target.clone(), None, cx);
                                })),
                        ),
                    &rush,
                    1.,
                ))
                .into_any_element(),
        )
    }

    fn render_selection_pill(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.open_pin.is_some() {
            return None;
        }
        let selection = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.selection.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let url = self.current_url();
        let title = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.title.clone())
            .unwrap_or_default();
        Some(
            crate::theme::floating_toolbar(
                h_flex()
                    .id("browser-selection-pill")
                    .px_2()
                    .py_1()
                    .rounded_full()
                    .child(
                        ghost_button("browser-comment-selection")
                            .label("Comment on Selection")
                            .icon(KitIcon::MessageSquareText)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let point = PickedPoint {
                                    url: url.clone(),
                                    title: title.clone(),
                                    selector: String::new(),
                                    tag: "selection".to_owned(),
                                    label: selection.chars().take(48).collect(),
                                    text: selection.clone(),
                                    aria_label: String::new(),
                                    styles: BTreeMap::new(),
                                    rect: [40.0, 80.0, 200.0, 24.0],
                                    rel: [0.5, 0.5],
                                    doc: [140.0, 92.0],
                                    viewport: [
                                        this.viewport_bounds.0.max(320.0) as u32,
                                        this.viewport_bounds.1.max(240.0) as u32,
                                    ],
                                    region: None,
                                };
                                this.create_pin_from_point(point, window, cx);
                            })),
                    ),
                &rush,
                1.,
            )
            .absolute()
            .bottom(px(16.0))
            .left_4()
            .into_any_element(),
        )
    }

    fn render_resolved_drawer(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.show_resolved_panel {
            return None;
        }
        let url = self.current_url();
        let resolved: Vec<BrowserPin> = self
            .pins
            .pins_for_page(&url)
            .into_iter()
            .filter(|p| p.status == PinStatus::Resolved)
            .cloned()
            .collect();
        Some(
            floating_surface(
                v_flex()
                    .id("browser-resolved-drawer")
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .w(px(280.0))
                    .max_h(px(320.0))
                    .p_3()
                    .gap_2(),
                &rush,
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child("Resolved Pins"),
                    )
                    .child(
                        action_icon("browser-resolved-close", KitIcon::X, "Close").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.show_resolved_panel = false;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .when(resolved.is_empty(), |col| {
                col.child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("No resolved pins on this page."),
                )
            })
            .children(resolved.into_iter().map(|pin| {
                let id = pin.id.clone();
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(format!("#{} {}", pin.number, pin.note)),
                    )
                    .child(
                        ghost_button(SharedString::from(format!("reopen-pin-{id}")))
                            .label("Reopen")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reopen_pin(&id, cx);
                            })),
                    )
            }))
            .into_any_element(),
        )
    }
}

impl Render for BrowserPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let dark = rush.is_dark;
        let size = window.viewport_size();
        let (ratio, expanded, sidebar_w) = {
            let s = self.app_state.read(cx);
            let shown = s.sidebar.shown(std::time::Instant::now());
            let sw = if shown > 0.0 {
                f32::from(crate::shell::sidebar_width_for(shown))
            } else {
                0.0
            };
            (s.browser_width_ratio, s.browser_expanded, sw)
        };
        let avail_w = (f32::from(size.width) - sidebar_w).max(320.0);
        let est_width = if expanded {
            avail_w
        } else {
            (avail_w * ratio).clamp(320.0, (avail_w - 320.0).max(320.0))
        };
        let chrome_h = if self.tabs.len() > 1 { 84.0 } else { 52.0 };
        self.viewport_bounds = (
            est_width.max(320.0),
            (f32::from(size.height) - chrome_h).max(240.0),
        );

        #[cfg(target_os = "macos")]
        if let Some(entry) = self.tabs.get(self.active_tab)
            && let Some(tab) = &entry.tab
        {
            tab.set_dark(dark);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = dark;

        let has_url = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|e| !e.url.is_empty());
        let preset_width = self.viewport.width();

        #[cfg(target_os = "macos")]
        let web_el: Option<AnyElement> = self
            .tabs
            .get(self.active_tab)
            .and_then(|e| e.view.clone())
            .map(|v| {
                let inner = div().size_full().child(v);
                match preset_width {
                    Some(w) => div()
                        .size_full()
                        .flex()
                        .justify_center()
                        .bg(rush.sunken)
                        .child(div().w(px(w)).max_w_full().h_full().child(inner))
                        .into_any_element(),
                    None => inner.into_any_element(),
                }
            });
        #[cfg(not(target_os = "macos"))]
        let web_el: Option<AnyElement> = {
            let _ = preset_width;
            None
        };

        let content = match (has_url, web_el) {
            (true, Some(el)) => el,
            _ => self.render_empty_tab(rush, cx),
        };
        let popover =
            self.render_pin_popover(self.viewport_bounds.0, self.viewport_bounds.1, window, cx);
        let batch_bar = self.render_batch_bar(rush, cx);
        let selection_pill = self.render_selection_pill(rush, cx);
        let resolved_drawer = self.render_resolved_drawer(rush, cx);
        let notice = self.notice.as_ref().map(|(text, _)| {
            floating_surface(
                div()
                    .id("browser-notice")
                    .absolute()
                    .top(px(12.0))
                    .left_4()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text)
                    .child(text.clone()),
                &rush,
            )
            .into_any_element()
        });

        v_flex()
            .id("browser-pane")
            .size_full()
            .when(!rush.native_toolbar, |area| area.bg(rush.canvas))
            .child(self.render_header(rush, cx))
            .children(self.render_tab_bar(rush, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(content)
                    .children(popover)
                    .children(batch_bar)
                    .children(selection_pill)
                    .children(resolved_drawer)
                    .children(notice),
            )
    }
}

#[cfg(target_os = "macos")]
fn keep_browser_keys(view: &NativeView) {
    use crate::app_menu::{CloseWindow, Hide, Minimize, Quit, ToggleBrowser};
    view.reserve_action::<CloseWindow>();
    view.reserve_action::<Quit>();
    view.reserve_action::<Hide>();
    view.reserve_action::<Minimize>();
    view.reserve_action::<ToggleBrowser>();
}

#[cfg(feature = "visual-snapshot")]
impl BrowserPane {
    pub fn snapshot_is_loaded(&self) -> bool {
        self.tabs.get(self.active_tab).is_some_and(|t| {
            #[cfg(target_os = "macos")]
            let has_tab = t.tab.is_some();
            #[cfg(not(target_os = "macos"))]
            let has_tab = true;
            has_tab && !t.url.is_empty() && !t.is_loading
        })
    }

    pub fn snapshot_error_count(&self) -> usize {
        self.tabs.get(self.active_tab).map_or(0, |t| t.errors.len())
    }

    pub fn snapshot_set_groups(&mut self, groups: Vec<(String, String)>, cx: &mut Context<Self>) {
        self.groups = groups
            .into_iter()
            .map(|(id, title)| GroupSummary { id, title })
            .collect();
        cx.notify();
    }

    pub fn snapshot_pick_point(
        &mut self,
        point: PickedPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.create_pin_from_point(point, window, cx);
    }

    pub fn snapshot_set_draft_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft_input
            .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        cx.notify();
    }

    pub fn snapshot_keep_open_draft(&mut self, cx: &mut Context<Self>) {
        self.close_pin_popover(cx);
    }

    pub fn snapshot_open_replied_thread(
        &mut self,
        pin_id: &str,
        author_id: &str,
        author_name: &str,
        reply_body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self
            .pins
            .get(pin_id)
            .map(|p| {
                (
                    p.point.rect[0] + p.point.rect[2] * p.point.rel[0],
                    p.point.rect[1] + p.point.rect[3] * p.point.rel[1],
                )
            })
            .unwrap_or((180.0, 220.0));
        if let Some(pin) = self.pins.get_mut(pin_id) {
            pin.target = Some(PinTarget::Peer {
                bot_id: author_id.to_owned(),
                name: author_name.to_owned(),
            });
            pin.status = PinStatus::Replied;
            pin.unread = false;
            pin.replies = vec![crate::browser::pins::PinReply {
                id: "reply-demo-1".to_owned(),
                author_id: author_id.to_owned(),
                author_name: author_name.to_owned(),
                is_operator: false,
                body: reply_body.to_owned(),
                created_at: chrono::Utc::now().to_rfc3339(),
            }];
            let _ = self.pins.save();
        }
        self.reloaded_pins.insert(pin_id.to_owned());
        self.open_pin_at(pin_id.to_owned(), pos, window, cx);
    }

    pub fn snapshot_set_phone_viewport(&mut self, cx: &mut Context<Self>) {
        self.viewport = ViewportPreset::Phone;
        cx.notify();
    }

    pub fn snapshot_use_temp_pins(&mut self, path: std::path::PathBuf) {
        self.pins = PinStore::load(path, "snapshot-demo");
    }

    pub fn snapshot_active_pin_id(&self) -> Option<String> {
        self.open_pin.as_ref().map(|o| o.pin_id.clone())
    }

    pub fn snapshot_pin_has_screenshot(&self, pin_id: &str) -> bool {
        self.pins
            .get(pin_id)
            .and_then(|p| p.screenshot_path.as_ref())
            .is_some_and(|p| p.is_file())
    }

    pub fn snapshot_webview_png(
        &self,
    ) -> Option<futures::channel::oneshot::Receiver<Result<Vec<u8>, String>>> {
        #[cfg(target_os = "macos")]
        {
            let tab = self.tabs.get(self.active_tab)?.tab.as_ref()?;
            let (tx, rx) = futures::channel::oneshot::channel();
            tab.snapshot(move |res| {
                let _ = tx.send(res);
            });
            Some(rx)
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    pub fn snapshot_set_webview_size(&self, w: f64, h: f64) {
        #[cfg(target_os = "macos")]
        if let Some(tab) = self.tabs.get(self.active_tab).and_then(|t| t.tab.as_ref()) {
            tab.set_frame_size_for_snapshot(w, h);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (w, h);
    }
}
