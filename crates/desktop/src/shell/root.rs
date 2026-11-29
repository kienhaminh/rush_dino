use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, WindowBounds, div, px,
};
use gpui_component::{TitleBar, h_flex, v_flex};

use crate::dev_state::{self, SavedWindowBounds};

use crate::fonts::UI_FONT_FAMILY;
use crate::shell::{rail, status};
use crate::state::{AppState, NavSection};
use crate::theme::{ActiveRushTheme, RADIUS_LG, TYPE_BODY, sync_system_appearance};
use crate::views::{ChatView, SettingsView, SpacesView};

/// Root GPUI window shell matching the Web workspace shell:
/// quiet top chrome drag strip (traffic lights only), 48px outer rail,
/// and rounded `canvas` work panel with 8px right/bottom inset.
pub struct RootShell {
    app_state: Entity<AppState>,
    chat_view: Entity<ChatView>,
    spaces_view: Entity<SpacesView>,
    settings_view: Entity<SettingsView>,
    _subscriptions: Vec<Subscription>,
}

impl RootShell {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chat_view = cx.new(|cx| ChatView::new(app_state.clone(), window, cx));
        let spaces_view = cx.new(|cx| SpacesView::new(app_state.clone(), window, cx));
        let settings_view = cx.new(|cx| SettingsView::new(app_state.clone(), window, cx));

        let state_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            sync_system_appearance(Some(window), cx);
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

        Self {
            app_state,
            chat_view,
            spaces_view,
            settings_view,
            _subscriptions: vec![state_sub, appearance_sub, bounds_sub],
        }
    }

    fn active_view(&self, section: NavSection) -> AnyElement {
        match section {
            NavSection::Chat | NavSection::Team => self.chat_view.clone().into_any_element(),
            NavSection::Spaces => self.spaces_view.clone().into_any_element(),
            NavSection::Settings => self.settings_view.clone().into_any_element(),
        }
    }
}

impl Render for RootShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let active_section = self.app_state.read(cx).active_section;

        let status_banner = status::render_status_banner(&self.app_state, cx);
        let rail_el = rail::render_rail(&self.app_state, window, cx);
        let active_view = self.active_view(active_section);

        v_flex()
            .size_full()
            .bg(rush.chrome)
            .text_color(rush.text)
            .font_family(UI_FONT_FAMILY)
            .text_size(TYPE_BODY)
            .child(TitleBar::new().h(px(28.0)).bg(rush.chrome).border_b_0())
            .child(
                h_flex().flex_1().min_h_0().w_full().child(rail_el).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .pr(px(8.0))
                        .pb(px(8.0))
                        .child(
                            v_flex()
                                .size_full()
                                .bg(rush.canvas)
                                .rounded(RADIUS_LG)
                                .overflow_hidden()
                                .children(status_banner)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .child(active_view),
                                ),
                        ),
                ),
            )
    }
}
