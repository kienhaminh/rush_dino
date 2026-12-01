use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement, Render, Styled, Subscription, Window, WindowBounds, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};

use crate::app_menu::{CloseWindow, Minimize, NewConversation, OpenSettings, Zoom};
use crate::dev_state::{self, SavedWindowBounds};

use crate::fonts::UI_FONT_FAMILY;
use crate::shell::{
    PageLightsInset, TRAFFIC_LIGHTS_ORIGIN, TRAFFIC_LIGHTS_REACH, TrafficLightsGuide, lights_inset,
    rail_top_padding, window_drag, window_drag_tracker,
};
use crate::shell::{rail, status};
use crate::state::{AppState, NavSection, ServerStatus};
use crate::theme::{ActiveRushTheme, TYPE_BODY, sync_system_appearance};
use crate::views::{
    BoardView, BrainView, ChannelsView, ChatView, ServerConnectView, SettingsView, SpacesView,
};

/// Root GPUI window shell: the 48px `chrome` rail and the flush `canvas` work area, both
/// running to the window's top edge with the traffic lights floating over the top-left
/// corner; page sidebars show the same `chrome` frame and run on from the rail without a
/// divider.
pub struct RootShell {
    app_state: Entity<AppState>,
    connect_view: Entity<ServerConnectView>,
    chat_view: Entity<ChatView>,
    brain_view: Entity<BrainView>,
    board_view: Entity<BoardView>,
    channels_view: Entity<ChannelsView>,
    spaces_view: Entity<SpacesView>,
    settings_view: Entity<SettingsView>,
    /// Keeps window actions (menu bar, shortcuts) on the dispatch path when no control
    /// has focus.
    focus_handle: FocusHandle,
    window_title: String,
    _subscriptions: Vec<Subscription>,
}

impl RootShell {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connect_view = cx.new(|cx| ServerConnectView::new(app_state.clone(), window, cx));
        let chat_view = cx.new(|cx| ChatView::new(app_state.clone(), window, cx));
        let brain_view = cx.new(|cx| BrainView::new(app_state.clone(), window, cx));
        let board_view = cx.new(|cx| BoardView::new(app_state.clone(), window, cx));
        let channels_view = cx.new(|cx| ChannelsView::new(app_state.clone(), window, cx));
        let spaces_view = cx.new(|cx| SpacesView::new(app_state.clone(), window, cx));
        let settings_view = cx.new(|cx| SettingsView::new(app_state.clone(), window, cx));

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
            connect_view,
            chat_view,
            brain_view,
            board_view,
            channels_view,
            spaces_view,
            settings_view,
            focus_handle,
            window_title: String::new(),
            _subscriptions: vec![state_sub, appearance_sub, activation_sub, bounds_sub],
        }
    }

    fn active_view(&self, section: NavSection) -> AnyElement {
        match section {
            NavSection::Chat | NavSection::Team => self.chat_view.clone().into_any_element(),
            NavSection::Brain => self.brain_view.clone().into_any_element(),
            NavSection::Board => self.board_view.clone().into_any_element(),
            NavSection::Channels => self.channels_view.clone().into_any_element(),
            NavSection::Spaces => self.spaces_view.clone().into_any_element(),
            NavSection::Settings => self.settings_view.clone().into_any_element(),
        }
    }
}

/// Pages whose sidebar sits on the window frame (`chrome`) beside their `canvas` content.
fn has_page_sidebar(section: NavSection, space_page_open: bool) -> bool {
    matches!(
        section,
        NavSection::Chat | NavSection::Team | NavSection::Brain | NavSection::Settings
    ) || (section == NavSection::Spaces && space_page_open)
}

impl Render for RootShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (active_section, active_space, server_status, show_server_connect) = {
            let s = self.app_state.read(cx);
            (
                s.active_section,
                s.space_pages.active.clone(),
                s.server_status.clone(),
                s.show_server_connect,
            )
        };
        let is_unconfigured = matches!(server_status, ServerStatus::Unconfigured);
        let show_connect = is_unconfigured || show_server_connect;
        let space_page_open = active_space.is_some();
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
        let fullscreen = window.is_fullscreen();
        // Pages read this to clear the traffic lights from their top-left rows.
        let page_left = if rail_el.is_some() {
            rail::RAIL_WIDTH
        } else {
            px(0.0)
        };
        let inset = PageLightsInset(lights_inset(page_left, fullscreen));
        if cx.try_global::<PageLightsInset>() != Some(&inset) {
            cx.set_global(inset);
        }
        let active_view = if show_connect {
            self.connect_view.clone().into_any_element()
        } else {
            self.active_view(active_section)
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.app_state
                    .update(cx, |s, cx| s.navigate(NavSection::Settings, cx));
            }))
            .on_action(cx.listener(|this, _: &NewConversation, _, cx| {
                this.app_state
                    .update(cx, |s, cx| s.navigate(NavSection::Chat, cx));
                this.chat_view
                    .update(cx, |chat, cx| chat.create_new_chat(cx));
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            // The one `chrome` layer: rail and page sidebars show it through, so a vibrant
            // tint is never stacked twice.
            .bg(rush.chrome_frame())
            .text_color(rush.text)
            .font_family(UI_FONT_FAMILY)
            .text_size(TYPE_BODY)
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .when_some(rail_el, |this, rail| {
                        // The rail's empty top, beside and under the lights, drags the window.
                        this.child(div().relative().h_full().flex_shrink_0().child(rail).when(
                            !fullscreen,
                            |this| {
                                this.child(
                                    window_drag(div().id("rail-drag"))
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .w_full()
                                        .h(rail_top_padding(false)),
                                )
                            },
                        ))
                    })
                    .child(
                        // Flush work area. A page with a sidebar leaves it unpainted so the
                        // sidebar shows the frame, and paints `canvas` on its own content.
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when(
                                show_connect || !has_page_sidebar(active_section, space_page_open),
                                |this| this.bg(rush.canvas),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_hidden()
                                    .child(active_view),
                            )
                            .children(status_banner),
                    ),
            )
            .child(window_drag_tracker())
            .when(cx.has_global::<TrafficLightsGuide>(), |this| {
                this.relative().child(
                    div()
                        .absolute()
                        .left(TRAFFIC_LIGHTS_ORIGIN.x)
                        .top(TRAFFIC_LIGHTS_ORIGIN.y)
                        .w(TRAFFIC_LIGHTS_REACH - TRAFFIC_LIGHTS_ORIGIN.x)
                        .h(px(14.0))
                        .rounded(px(7.0))
                        .bg(gpui::red().opacity(0.45)),
                )
            })
    }
}
