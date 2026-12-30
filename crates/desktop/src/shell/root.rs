use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement, Render, Styled, Subscription, Window, WindowBounds, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{WindowExt as _, h_flex, v_flex};

use crate::app_menu::{
    CheckForUpdates, CloseWindow, GoBoard, GoBrain, GoChannels, GoHome, GoPlugins, GoSpaces,
    Minimize, NewConversation, OpenSettings, Quit, ToggleBrowser, ToggleSidebar, Zoom,
};
use crate::dev_state::{self, SavedWindowBounds};

use crate::fonts::{UI_BODY_WEIGHT, UI_FONT_FAMILY};
use crate::shell::{
    TRAFFIC_LIGHTS_ORIGIN, TRAFFIC_LIGHTS_REACH, TrafficLightsGuide, window_drag_tracker,
};
use crate::shell::{app_sidebar, notch, status};
use crate::state::{AppState, NavSection, ServerStatus};
use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme, TYPE_BODY, sync_system_appearance};
use crate::views::file_page::Leave;
use crate::views::{
    BrainView, BrowserPane, ChannelsView, ChatView, GroupsView, PluginsView, ServerConnectView,
    SettingsView, SpacesView,
};

/// Root GPUI window shell: the frame (glass, or `chrome`) holding the app sidebar, which runs to
/// the window's edges with the traffic lights in its header row, and the flush `canvas` work
/// area. With the app sidebar hidden the page fills the window edge to edge, and the "Show
/// sidebar" button sits beside the lights on the page's own header row.
pub struct RootShell {
    app_state: Entity<AppState>,
    connect_view: Option<Entity<ServerConnectView>>,
    chat_view: Option<Entity<ChatView>>,
    brain_view: Option<Entity<BrainView>>,
    plugins_view: Option<Entity<PluginsView>>,
    groups_view: Option<Entity<GroupsView>>,
    groups_sub: Option<Subscription>,
    channels_view: Option<Entity<ChannelsView>>,
    spaces_view: Option<Entity<SpacesView>>,
    settings_view: Option<Entity<SettingsView>>,
    browser_pane: Option<Entity<BrowserPane>>,
    browser_resizing: bool,
    /// Keeps window actions (menu bar, shortcuts) on the dispatch path when no control
    /// has focus.
    focus_handle: FocusHandle,
    sidebar_view: Option<Entity<app_sidebar::AppSidebarView>>,
    settings_sub: Option<Subscription>,
    window_title: String,
    _subscriptions: Vec<Subscription>,
}

impl RootShell {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            sync_system_appearance(Some(window), cx);
        });
        // Reduce transparency and Reduce Motion have no change event GPUI forwards; re-read
        // them on activation.
        let activation_sub = cx.observe_window_activation(window, |_, window, cx| {
            crate::vibrancy::refresh(window, cx);
            crate::menu_bar::main_window_active(window.is_window_active(), cx);
        });
        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            // Full screen comes and goes with the bounds.
            crate::vibrancy::refresh(window, cx);
            let width = window.viewport_size().width;
            this.app_state
                .update(cx, |state, cx| state.set_window_width(width, cx));
            if let WindowBounds::Windowed(bounds) = window.window_bounds() {
                dev_state::update(|saved| {
                    saved.window_bounds = Some(SavedWindowBounds {
                        x: f32::from(bounds.origin.x),
                        y: f32::from(bounds.origin.y),
                        width: f32::from(bounds.size.width),
                        height: f32::from(bounds.size.height),
                    });
                });
            }
        });

        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let leaves = weak
                .update(cx, |this, cx| this.may_leave(Leave::Window, window, cx))
                .unwrap_or(true);
            if leaves && crate::menu_bar::keeps_running(cx) {
                crate::menu_bar::close_window(window, cx);
                return false;
            }
            leaves
        });

        let width = window.viewport_size().width;
        app_state.update(cx, |state, cx| state.set_window_width(width, cx));

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            app_state,
            connect_view: None,
            chat_view: None,
            brain_view: None,
            plugins_view: None,
            groups_view: None,
            groups_sub: None,
            channels_view: None,
            spaces_view: None,
            settings_view: None,
            browser_pane: None,
            browser_resizing: false,
            focus_handle,
            sidebar_view: None,
            settings_sub: None,
            window_title: String::new(),
            _subscriptions: vec![state_sub, appearance_sub, activation_sub, bounds_sub],
        }
    }

    /// Current chat composer text, for visual regression tests verifying keystrokes landed.
    #[cfg(feature = "visual-snapshot")]
    pub fn chat_composer_text(&self, cx: &gpui::App) -> Option<String> {
        self.chat_view
            .as_ref()
            .map(|chat| chat.read(cx).composer_text(cx))
    }

    fn ensure_chat_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChatView> {
        if let Some(chat_view) = &self.chat_view {
            return chat_view.clone();
        }
        let chat_view = cx.new(|cx| ChatView::new(self.app_state.clone(), window, cx));
        self.chat_view = Some(chat_view.clone());
        chat_view
    }

    fn ensure_sidebar_view(
        &mut self,
        chat_view: &Entity<ChatView>,
        groups_view: &Entity<GroupsView>,
        settings_view: Option<Entity<SettingsView>>,
        cx: &mut Context<Self>,
    ) -> Entity<app_sidebar::AppSidebarView> {
        let view = self
            .sidebar_view
            .get_or_insert_with(|| {
                let app_state = self.app_state.clone();
                let chat_view = chat_view.clone();
                let groups_view = groups_view.clone();
                cx.new(|cx| app_sidebar::AppSidebarView::new(app_state, chat_view, groups_view, cx))
            })
            .clone();
        view.update(cx, |sidebar, cx| {
            sidebar.set_settings_view(settings_view, cx);
        });
        view
    }

    fn ensure_groups_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<GroupsView> {
        if let Some(view) = &self.groups_view {
            return view.clone();
        }
        let view = cx.new(|cx| GroupsView::new(self.app_state.clone(), window, cx));
        self.groups_sub = Some(cx.observe(&view, |_, _, cx| cx.notify()));
        self.groups_view = Some(view.clone());
        view
    }

    /// The Settings view, made on first use. Its sidebar list is drawn by the shell (the
    /// "N waiting" count on Server is the view's), so the shell repaints when it changes.
    fn ensure_settings_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SettingsView> {
        if let Some(view) = &self.settings_view {
            return view.clone();
        }
        let app_state = self.app_state.clone();
        let view = cx.new(|cx| SettingsView::new(app_state, window, cx));
        self.settings_sub = Some(cx.observe(&view, |_, _, cx| cx.notify()));
        self.settings_view = Some(view.clone());
        view
    }

    /// ⌘1…⌘5: a page from the Go menu.
    fn go(&mut self, section: NavSection, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| s.navigate(section, cx));
    }

    /// The open file's page, for a capture to fill with a fixture.
    #[cfg(feature = "visual-snapshot")]
    pub fn file_page(&self, cx: &gpui::App) -> Option<Entity<crate::views::file_page::FilePage>> {
        self.spaces_view.as_ref()?.read(cx).file()
    }

    /// The Built-in Browser pane, for visual UI tests.
    #[cfg(feature = "visual-snapshot")]
    pub fn browser_pane(&self) -> Option<Entity<BrowserPane>> {
        self.browser_pane.clone()
    }

    fn ensure_browser_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<BrowserPane> {
        if let Some(pane) = &self.browser_pane {
            return pane.clone();
        }
        let app_state = self.app_state.clone();
        let pane = cx.new(|cx| BrowserPane::new(app_state, window, cx));
        self.browser_pane = Some(pane.clone());
        pane
    }

    /// ⌘W closes what is in front: the browser (or its active tab), then the open file, then the window.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_state.read(cx).browser_open
            && let Some(pane) = self.browser_pane.clone()
        {
            pane.update(cx, |pane, cx| pane.close_active_tab(window, cx));
            return;
        }
        let on_file = {
            let state = self.app_state.read(cx);
            state.active_section == NavSection::Spaces && state.file_page.is_some()
        };
        if on_file && let Some(spaces) = &self.spaces_view {
            spaces.update(cx, |spaces, cx| spaces.leave_file(Leave::Back, window, cx));
        } else if self.may_leave(Leave::Window, window, cx) {
            crate::menu_bar::close_window(window, cx);
        }
    }

    /// Whether the window may go now. With unsaved edits in the open file the answer is no: the
    /// file's page comes to the front, asks about them, and goes on to `to` itself.
    fn may_leave(&mut self, to: Leave, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(spaces) = self
            .spaces_view
            .clone()
            .filter(|spaces| spaces.read(cx).unsaved_file(cx))
        else {
            return true;
        };
        self.app_state
            .update(cx, |s, cx| s.show_section(NavSection::Spaces, cx));
        spaces.update(cx, |spaces, cx| spaces.leave_file(to, window, cx));
        // Quit can come from the menu bar, with this window closed or behind other apps.
        crate::menu_bar::show_app(cx);
        false
    }

    fn active_view(
        &mut self,
        section: NavSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_state = self.app_state.clone();
        match section {
            NavSection::Chat => crate::views::tasks::chat_with_review(
                self.ensure_chat_view(window, cx).into_any_element(),
                &app_state,
                window,
                cx,
            ),
            NavSection::Groups => self.ensure_groups_view(window, cx).into_any_element(),
            NavSection::Board => crate::views::tasks::render_board(&app_state, window, cx),
            NavSection::Brain => self
                .brain_view
                .get_or_insert_with(|| cx.new(|cx| BrainView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
            NavSection::Channels => self
                .channels_view
                .get_or_insert_with(|| cx.new(|cx| ChannelsView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
            NavSection::Spaces => self
                .spaces_view
                .get_or_insert_with(|| cx.new(|cx| SpacesView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
            NavSection::Plugins => self
                .plugins_view
                .get_or_insert_with(|| cx.new(|cx| PluginsView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
            NavSection::Settings => self.ensure_settings_view(window, cx).into_any_element(),
        }
    }
}

impl Render for RootShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let now = std::time::Instant::now();
        let (
            active_section,
            open_in_space,
            server_status,
            show_connect,
            shown,
            sliding,
            covered,
            gated,
            browser_open,
            browser_expanded,
            browser_ratio,
            pending_browser_url,
        ) = {
            let s = self.app_state.read(cx);
            (
                s.active_section,
                match &s.file_page {
                    Some(file) => Some(crate::models::spaces::file_name(&file.path).to_owned()),
                    None => s.spaces.current_folder().map(|space| space.name.clone()),
                },
                s.server_status.clone(),
                s.connection_chooser_visible(),
                s.sidebar.shown(now),
                s.sidebar.sliding(now),
                s.sidebar.covered(),
                // A server behind the app: one page covers the window, and nothing else of
                // the app (sidebar, pages, shortcuts) answers until it updates.
                s.server_gated(),
                s.browser_open,
                s.browser_expanded,
                s.browser_width_ratio,
                s.browser_pending_url.clone(),
            )
        };
        if sliding {
            window.request_animation_frame();
        }
        let is_unconfigured = matches!(server_status, ServerStatus::Unconfigured);
        let window_title = crate::macos_app::window_title(active_section, open_in_space.as_deref());
        if self.window_title != window_title {
            self.window_title = window_title.clone();
            window.set_window_title(&window_title);
        }

        let status_banner = if show_connect || gated {
            None
        } else {
            status::render_status_banner(&self.app_state, cx)
        };
        // The chat view always exists: the app sidebar's roster is rendered through it.
        let chat_view = self.ensure_chat_view(window, cx);
        let groups_view = self.ensure_groups_view(window, cx);
        // Settings lists its own pages in the sidebar, in place of the app's.
        let settings_view = (active_section == NavSection::Settings
            && !(show_connect && is_unconfigured))
            .then(|| self.ensure_settings_view(window, cx));
        // While it slides, the sidebar keeps its full layout and the edge clips it, so its
        // header row (lights, Hide sidebar) stays put as the page follows the edge.
        let sidebar_el = (!is_unconfigured && !gated && shown > 0.0).then(|| {
            let sidebar_view =
                self.ensure_sidebar_view(&chat_view, &groups_view, settings_view, cx);
            div()
                .relative()
                .flex_none()
                .h_full()
                .w(super::sidebar_width_for(shown))
                .overflow_hidden()
                .child(
                    sidebar_view.cached(
                        gpui::StyleRefinement::default()
                            .w(super::sidebar_state::APP_SIDEBAR_WIDTH)
                            .h_full()
                            .flex_shrink_0(),
                    ),
                )
                // The edge between the sidebar and the page, which leaves with the slide.
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(1.0))
                        .bg(rush.hair),
                )
        });
        let notch_el = (!is_unconfigured
            && !gated
            && !covered
            && super::notch_shows(shown, super::traffic_lights_hidden(window)))
        .then(|| notch::show_sidebar_notch(&self.app_state, window));
        // The connection state owns this dialog. A successful connection, a
        // cancelled switch and navigation to Settings all dismiss it here.
        if show_connect != self.connect_view.is_some() {
            cx.defer_in(window, |this, window, cx| {
                if this.app_state.read(cx).connection_chooser_visible() {
                    this.connect_view.get_or_insert_with(|| {
                        ServerConnectView::open(this.app_state.clone(), window, cx)
                    });
                } else if this.connect_view.take().is_some() {
                    window.close_dialog(cx);
                }
            });
        }
        let active_view = if is_unconfigured && show_connect {
            div().size_full().bg(rush.sunken).into_any_element()
        } else if let Some(gate) = gated
            .then(|| super::updates::render_server_gate(&self.app_state, cx))
            .flatten()
        {
            gate
        } else {
            self.active_view(active_section, window, cx)
        };

        let work_content: AnyElement = if !gated && !is_unconfigured && browser_open {
            let browser = self.ensure_browser_pane(window, cx);
            if let Some(url) = pending_browser_url {
                self.app_state.update(cx, |s, _| {
                    s.browser_pending_url = None;
                });
                browser.update(cx, |pane, cx| pane.open_url(url, window, cx));
            }
            browser.update(cx, |pane, _| pane.set_quiet(false));
            if browser_expanded {
                browser.into_any_element()
            } else {
                let sidebar_w = if shown > 0.0 {
                    f32::from(super::sidebar_width_for(shown))
                } else {
                    0.0
                };
                let avail_w = (f32::from(window.viewport_size().width) - sidebar_w).max(640.0);
                let browser_w =
                    (avail_w * browser_ratio).clamp(320.0, (avail_w - 320.0).max(320.0));
                gpui_component::h_flex()
                    .size_full()
                    .min_w_0()
                    .on_mouse_move(cx.listener(
                        move |this, event: &gpui::MouseMoveEvent, window, cx| {
                            if this.browser_resizing {
                                let win_w = f32::from(window.viewport_size().width).max(640.0);
                                let right_w = win_w - f32::from(event.position.x);
                                let avail = (win_w - sidebar_w).max(640.0);
                                this.app_state.update(cx, |s, cx| {
                                    s.set_browser_width_ratio(right_w / avail, cx);
                                });
                            }
                        },
                    ))
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.browser_resizing = false;
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(320.0))
                            .h_full()
                            .overflow_hidden()
                            .child(active_view),
                    )
                    .child(
                        div()
                            .id("browser-split-divider")
                            .w(px(5.0))
                            .h_full()
                            .flex_shrink_0()
                            .cursor_col_resize()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.browser_resizing = true;
                                }),
                            )
                            .child(div().w(px(1.0)).h_full().bg(rush.hair)),
                    )
                    .child(
                        div()
                            .w(px(browser_w))
                            .flex_shrink_0()
                            .h_full()
                            .overflow_hidden()
                            .child(browser),
                    )
                    .into_any_element()
            }
        } else {
            if let Some(browser) = &self.browser_pane {
                browser.update(cx, |pane, _| pane.set_quiet(true));
            }
            active_view
        };

        let page = crate::theme::toolbar_page(v_flex().flex_1().min_w_0().h_full(), &rush);
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                if !crate::views::file_page::check_artifact_edits(cx)
                    && this.may_leave(Leave::Quit, window, cx)
                {
                    cx.quit();
                }
            }))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| {
                this.app_state.update(cx, |s, cx| s.check_for_updates(cx));
            }))
            // Menu items and shortcuts that open the app's pages, none while the gate is up.
            .when(!gated, |root| {
                root.on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                    this.app_state.update(cx, |s, cx| {
                        s.show_server_connect = false;
                        s.navigate(NavSection::Settings, cx);
                        cx.notify();
                    });
                }))
                .on_action(cx.listener(|this, _: &NewConversation, window, cx| {
                    this.app_state
                        .update(cx, |s, cx| s.navigate(NavSection::Chat, cx));
                    this.ensure_chat_view(window, cx)
                        .update(cx, |chat, cx| chat.create_new_chat(cx));
                }))
                .on_action(cx.listener(|this, _: &GoHome, _, cx| this.go(NavSection::Chat, cx)))
                .on_action(cx.listener(|this, _: &GoBrain, _, cx| this.go(NavSection::Brain, cx)))
                .on_action(
                    cx.listener(|this, _: &GoChannels, _, cx| this.go(NavSection::Channels, cx)),
                )
                .on_action(cx.listener(|this, _: &GoSpaces, _, cx| this.go(NavSection::Spaces, cx)))
                .on_action(
                    cx.listener(|this, _: &GoPlugins, _, cx| this.go(NavSection::Plugins, cx)),
                )
                .on_action(cx.listener(|this, _: &GoBoard, _, cx| this.go(NavSection::Board, cx)))
                .on_action(cx.listener(|this, _: &ToggleBrowser, _, cx| {
                    this.app_state.update(cx, |s, cx| s.toggle_browser(cx));
                }))
            })
            // A file's page has no sidebar to toggle: its menu item greys out there.
            .when(!gated && !covered, |root| {
                root.on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                    this.app_state.update(cx, |s, cx| s.toggle_sidebar(cx));
                }))
            })
            // The one layer of the frame: the app sidebar shows it through, so a tint over the
            // desktop is never stacked twice, and glass stays bare.
            .bg(rush.chrome_frame())
            .text_color(rush.text)
            .font_family(UI_FONT_FAMILY)
            .font_weight(UI_BODY_WEIGHT)
            .font_features(crate::fonts::ui_font_features())
            .type_size(TYPE_BODY)
            .children(super::window_titlebar(window_title, cx))
            // On macOS there is no window header row: pages run to the top and their own header
            // rows (which drag the window) share the traffic lights' centre line.
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .children(sidebar_el)
                    .child(
                        page.when(is_unconfigured || gated, |page| page.bg(rush.canvas))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_hidden()
                                    .child(work_content),
                            ),
                    )
                    .children(notch_el),
            )
            .child(window_drag_tracker())
            // The status card floats over the bottom-left of the work area.
            .relative()
            .children(status_banner)
            // Needs you floats at the right, over every page.
            .when(!gated, |root| {
                root.children(super::needs_you::render_sheet(&self.app_state, cx))
            })
            .when_some(
                cx.try_global::<TrafficLightsGuide>()
                    .filter(|_| !window.is_fullscreen()),
                |this, lights| {
                    this.relative().child(
                        h_flex()
                            .absolute()
                            .left(TRAFFIC_LIGHTS_ORIGIN.x)
                            .top(TRAFFIC_LIGHTS_ORIGIN.y)
                            .w(TRAFFIC_LIGHTS_REACH - TRAFFIC_LIGHTS_ORIGIN.x)
                            .h(px(14.0))
                            .justify_between()
                            .children(
                                lights
                                    .0
                                    .map(|color| div().size(px(14.0)).rounded_full().bg(color)),
                            ),
                    )
                },
            )
    }
}
