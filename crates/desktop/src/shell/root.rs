use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement, Render, Styled, Subscription, Window, WindowBounds, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};

use crate::app_menu::{CloseWindow, Minimize, NewConversation, OpenSettings, ToggleSidebar, Zoom};
use crate::dev_state::{self, SavedWindowBounds};

use crate::fonts::UI_FONT_FAMILY;
use crate::shell::{
    TRAFFIC_LIGHTS_ORIGIN, TRAFFIC_LIGHTS_REACH, TrafficLightsGuide, window_drag_tracker,
};
use crate::shell::{rail, status};
use crate::state::{AppState, NavSection, ServerStatus};
use crate::theme::{ActiveRushTheme, TYPE_BODY, sync_system_appearance};
use crate::views::{
    BoardView, BrainView, ChannelsView, ChatView, ServerConnectView, SettingsView, SpacesView,
};

/// Root GPUI window shell: a full-width `chrome` window header row holding the traffic
/// lights, and under it the 48px `chrome` rail and the flush `canvas` work area; page
/// sidebars show the same `chrome` frame and run on from the rail without a divider.
pub struct RootShell {
    app_state: Entity<AppState>,
    connect_view: Option<Entity<ServerConnectView>>,
    chat_view: Option<Entity<ChatView>>,
    brain_view: Option<Entity<BrainView>>,
    board_view: Option<Entity<BoardView>>,
    channels_view: Option<Entity<ChannelsView>>,
    spaces_view: Option<Entity<SpacesView>>,
    settings_view: Option<Entity<SettingsView>>,
    /// Keeps window actions (menu bar, shortcuts) on the dispatch path when no control
    /// has focus.
    focus_handle: FocusHandle,
    window_title: String,
    _subscriptions: Vec<Subscription>,
}

impl RootShell {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            sync_system_appearance(Some(window), cx);
        });
        // Reduce transparency has no change event GPUI forwards; re-read it on activation.
        let activation_sub = cx.observe_window_activation(window, |_, window, cx| {
            crate::vibrancy::refresh(window, cx);
        });
        let bounds_sub = cx.observe_window_bounds(window, |_, window, _| {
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

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            app_state,
            connect_view: None,
            chat_view: None,
            brain_view: None,
            board_view: None,
            channels_view: None,
            spaces_view: None,
            settings_view: None,
            focus_handle,
            window_title: String::new(),
            _subscriptions: vec![state_sub, appearance_sub, activation_sub, bounds_sub],
        }
    }

    fn ensure_chat_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChatView> {
        let app_state = self.app_state.clone();
        self.chat_view
            .get_or_insert_with(|| cx.new(|cx| ChatView::new(app_state, window, cx)))
            .clone()
    }

    fn active_view(
        &mut self,
        section: NavSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_state = self.app_state.clone();
        match section {
            NavSection::Chat => self.ensure_chat_view(window, cx).into_any_element(),
            NavSection::Brain => self
                .brain_view
                .get_or_insert_with(|| cx.new(|cx| BrainView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
            NavSection::Board => self
                .board_view
                .get_or_insert_with(|| cx.new(|cx| BoardView::new(app_state, window, cx)))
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
            NavSection::Settings => self
                .settings_view
                .get_or_insert_with(|| cx.new(|cx| SettingsView::new(app_state, window, cx)))
                .clone()
                .into_any_element(),
        }
    }
}

/// Pages whose sidebar sits on the window frame (`chrome`) beside their `canvas` content.
fn has_page_sidebar(section: NavSection) -> bool {
    matches!(
        section,
        NavSection::Chat
            | NavSection::Brain
            | NavSection::Board
            | NavSection::Channels
            | NavSection::Spaces
            | NavSection::Settings
    )
}

impl Render for RootShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (active_section, active_space, server_status, show_server_connect, sidebar_collapsed) = {
            let s = self.app_state.read(cx);
            (
                s.active_section,
                s.spaces.selected_space().map(|space| space.name.clone()),
                s.server_status.clone(),
                s.show_server_connect,
                s.page_sidebars.is_collapsed(s.active_section),
            )
        };
        let is_unconfigured = matches!(server_status, ServerStatus::Unconfigured);
        let show_connect =
            show_server_connect || (is_unconfigured && active_section != NavSection::Settings);
        let window_title = crate::macos_app::window_title(active_section, active_space.as_deref());
        if self.window_title != window_title {
            self.window_title = window_title.clone();
            window.set_window_title(&window_title);
        }

        let status_banner = if show_connect {
            None
        } else {
            status::render_status_banner(&self.app_state, cx)
        };
        let rail_el = (!is_unconfigured).then(|| rail::render_rail(&self.app_state, window, cx));
        let active_view = if show_connect {
            let app_state = self.app_state.clone();
            self.connect_view
                .get_or_insert_with(|| cx.new(|cx| ServerConnectView::new(app_state, window, cx)))
                .clone()
                .into_any_element()
        } else {
            self.active_view(active_section, window, cx)
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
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
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.app_state.update(cx, |s, cx| s.toggle_page_sidebar(cx));
            }))
            // The one `chrome` layer: rail and page sidebars show it through, so a vibrant
            // tint is never stacked twice.
            .bg(rush.chrome_frame())
            .text_color(rush.text)
            .font_family(UI_FONT_FAMILY)
            .text_size(TYPE_BODY)
            // No window header row: pages run to the top and their own header rows (which
            // drag the window) share the traffic lights' centre line.
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .when_some(rail_el, |this, rail| {
                        this.child(div().h_full().flex_shrink_0().child(rail))
                    })
                    .child(
                        // Flush work area. A page with a sidebar leaves it unpainted so the
                        // sidebar shows the frame, and paints `canvas` on its own content.
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when(is_unconfigured, |page| page.bg(rush.canvas))
                            .when(
                                !is_unconfigured
                                    && (show_connect || !has_page_sidebar(active_section)),
                                |page| rush.work_panel(page),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    // A collapsed page clips its own content, leaving the
                                    // panel shadow free to extend across the rail.
                                    .when(show_connect || !sidebar_collapsed, |page| {
                                        page.overflow_hidden()
                                    })
                                    .child(active_view),
                            ),
                    ),
            )
            .child(window_drag_tracker())
            // The status card floats over the bottom-left of the work area.
            .relative()
            .children(status_banner)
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
