//! The app sidebar: the one column on the window's frame, left of every page and on glass where
//! the system has it (`crate::vibrancy`), so it draws with `RushTheme::on_frame`. Top to
//! bottom: the header row (hide, search, new chat), the page navigation, the Bots roster
//! (scrolls) and the footer (quota rings, the update button, Settings). While Settings shows,
//! the column lists Settings' own pages instead (see [`crate::views::SettingsView`]).
//!
//! The roster belongs to the chat view (search input, selection, presence animation); the
//! shell always owns that view and renders the roster through it, see
//! [`crate::views::chat::roster`].

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::header_icon_button;
use super::notch::hide_sidebar_button;
use super::sidebar_state::SIDEBAR_INSET;
use super::{WINDOW_HEADER_HEIGHT, lights_padding, quota, updates, window_drag};
use crate::app_menu::NewConversation;
use crate::models::ConversationRun;
use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme as _, DotTone, RADIUS_PILL, icon_button, sidebar_icon, status_dot,
};
use crate::views::chat::message_row::operator_avatar_sized;
use crate::views::chat::roster;
use crate::views::{ChatView, GroupsView, SettingsView};

const FOOTER_HEIGHT: f32 = 44.0;
const FOOTER_BUTTON: f32 = 28.0;

/// The pages the navigation lists, in order (⌘1…⌘6 open them in the same order).
const NAV_ITEMS: [NavItem; 6] = [
    NavItem {
        section: NavSection::Chat,
        id: "nav-home",
        icon: KitIcon::House,
    },
    NavItem {
        section: NavSection::Brain,
        id: "nav-brain",
        icon: KitIcon::Brain,
    },
    NavItem {
        section: NavSection::Channels,
        id: "nav-channels",
        icon: KitIcon::MessagesSquare,
    },
    NavItem {
        section: NavSection::Spaces,
        id: "nav-spaces",
        icon: KitIcon::Boxes,
    },
    NavItem {
        section: NavSection::Plugins,
        id: "nav-plugins",
        icon: KitIcon::Plug,
    },
    NavItem {
        section: NavSection::Board,
        id: "nav-board",
        icon: KitIcon::Columns3,
    },
];

struct NavItem {
    section: NavSection,
    id: &'static str,
    icon: KitIcon,
}

#[cfg(any(test, feature = "visual-snapshot"))]
static SIDEBAR_RENDER_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(any(test, feature = "visual-snapshot"))]
pub fn sidebar_render_count() -> usize {
    SIDEBAR_RENDER_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(test, feature = "visual-snapshot"))]
pub fn reset_sidebar_render_count() {
    SIDEBAR_RENDER_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// Independent view wrapping the app sidebar so typing in the composer or animating the chat
/// inspector's mascot does not re-render the roster and navigation column.
pub struct AppSidebarView {
    app_state: Entity<AppState>,
    chat_view: Entity<ChatView>,
    groups_view: Entity<GroupsView>,
    settings_view: Option<Entity<SettingsView>>,
    settings_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl AppSidebarView {
    pub fn new(
        app_state: Entity<AppState>,
        chat_view: Entity<ChatView>,
        groups_view: Entity<GroupsView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let state_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        let chat_sub = cx.observe(&chat_view, |_, _, cx| cx.notify());
        let groups_sub = cx.observe(&groups_view, |_, _, cx| cx.notify());
        let theme_sub = cx.observe_global::<crate::theme::RushTheme>(|_, cx| cx.notify());
        Self {
            app_state,
            chat_view,
            groups_view,
            settings_view: None,
            settings_sub: None,
            _subscriptions: vec![state_sub, chat_sub, groups_sub, theme_sub],
        }
    }

    pub fn set_settings_view(
        &mut self,
        settings_view: Option<Entity<SettingsView>>,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.settings_view, &settings_view) {
            (Some(a), Some(b)) => a.entity_id() == b.entity_id(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.settings_sub = settings_view
            .as_ref()
            .map(|view| cx.observe(view, |_, _, cx| cx.notify()));
        self.settings_view = settings_view;
        cx.notify();
    }
}

impl Render for AppSidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "visual-snapshot"))]
        SIDEBAR_RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        render(
            &self.app_state,
            &self.chat_view,
            &self.groups_view,
            self.settings_view.as_ref(),
            window,
            cx,
        )
    }
}

/// Renders the app sidebar. Observed directly by [`AppSidebarView`].
fn render(
    app_state: &Entity<AppState>,
    chat_view: &Entity<ChatView>,
    groups_view: &Entity<GroupsView>,
    settings_view: Option<&Entity<SettingsView>>,
    window: &mut Window,
    cx: &mut Context<AppSidebarView>,
) -> AnyElement {
    if let Some(settings_view) = settings_view {
        let nav = settings_view.update(cx, |view, cx| view.render_sidebar_nav(cx));
        return v_flex()
            .id("app-sidebar")
            .size_full()
            .child(settings_header(window, cx.rush_theme()))
            .child(nav)
            .into_any_element();
    }
    let roster = chat_view.update(cx, |view, cx| roster::render(view, window, cx));
    let groups = groups_view.update(cx, |view, cx| view.render_sidebar(cx));
    v_flex()
        .id("app-sidebar")
        .size_full()
        .child(header(
            app_state,
            chat_view,
            window,
            cx.rush_theme(),
            app_state.read(cx).plugins.view_enabled("browser"),
        ))
        .child(navigation(app_state, cx))
        .children(
            super::needs_you::nav_row(app_state, cx)
                .map(|row| div().w_full().flex_shrink_0().px_2().pt(px(2.0)).child(row)),
        )
        .child(div().h(px(14.0)).flex_shrink_0())
        .child(groups)
        .child(roster)
        .child(footer(app_state, cx))
        .into_any_element()
}

/// The header row: drags the window, clears the traffic lights, and ends with Hide sidebar,
/// Browser, Search and New chat.
fn header(
    app_state: &Entity<AppState>,
    chat_view: &Entity<ChatView>,
    window: &Window,
    rush: &crate::theme::RushTheme,
    browser: bool,
) -> AnyElement {
    let chat_view = chat_view.clone();
    let app_state = app_state.clone();
    window_drag(h_flex().id("app-sidebar-header"))
        .w_full()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(lights_padding(
            px(12.0),
            px(0.0),
            super::traffic_lights_hidden(window),
        ))
        .pr_2()
        .gap(px(2.0))
        .items_center()
        .child(div().flex_1())
        .child(crate::theme::toolbar_navigation(
            h_flex()
                .items_center()
                .gap(px(2.0))
                .child(hide_sidebar_button("sidebar-hide"))
                .when(browser, |row| {
                    row.child(
                        header_icon_button("sidebar-browser", KitIcon::AppWindow, "Open Browser")
                            .on_click(move |_, _, cx| {
                                app_state.update(cx, |s, cx| s.toggle_browser(cx));
                            }),
                    )
                })
                .child(
                    header_icon_button("sidebar-search", KitIcon::Search, "Search bots and chats")
                        .on_click(move |_, window, cx| {
                            chat_view.update(cx, |view, cx| view.toggle_search(window, cx));
                        }),
                )
                .child(
                    header_icon_button("sidebar-new-chat", KitIcon::SquarePen, "New chat")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(NewConversation), cx);
                        }),
                ),
            rush,
        ))
        .into_any_element()
}

/// Settings' header row: drags the window, clears the traffic lights, and ends with Hide
/// sidebar (search and new chat belong to the app's pages).
fn settings_header(window: &Window, rush: &crate::theme::RushTheme) -> AnyElement {
    window_drag(h_flex().id("app-sidebar-header"))
        .w_full()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(lights_padding(
            px(12.0),
            px(0.0),
            super::traffic_lights_hidden(window),
        ))
        .pr_2()
        .items_center()
        .child(div().flex_1())
        .child(crate::theme::toolbar_navigation(
            h_flex()
                .items_center()
                .child(hide_sidebar_button("sidebar-hide")),
            rush,
        ))
        .into_any_element()
}

/// All pages keep their outline icon when selected. Home also carries the chat dot.
fn navigation(app_state: &Entity<AppState>, cx: &App) -> AnyElement {
    let rush = cx.rush_theme().on_frame();
    let state = app_state.read(cx);
    // Keep a directly opened document reachable when there is no folder browser.
    let direct = state
        .file_page
        .as_ref()
        .filter(|_| !state.plugins.view_enabled("space"));
    let chat_dot = state.conversation_state.as_ref().and_then(|conv| {
        if !conv.pending_input_requests.is_empty() {
            Some(DotTone::Attention)
        } else if conv
            .active_run
            .as_ref()
            .is_some_and(ConversationRun::is_active)
        {
            Some(DotTone::Live)
        } else {
            None
        }
    });
    v_flex()
        .w_full()
        .flex_shrink_0()
        .px_2()
        .gap(px(2.0))
        .children(
            NAV_ITEMS
                .iter()
                .filter(|item| state.plugins.section_enabled(item.section))
                .map(|item| {
                    let selected = state.active_section == item.section;
                    let section = item.section;
                    let app_state = app_state.clone();
                    // On Home the open bot or group further down holds the selection fill, so the sidebar
                    // marks one place at a time; Home itself keeps a strong label.
                    let is_home = section == NavSection::Chat;
                    let dot = is_home.then_some(chat_dot).flatten();
                    crate::theme::sidebar_row(item.id, selected && !is_home, &rush)
                        .when(selected && is_home, |row| {
                            row.text_color(rush.text)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |s, cx| s.navigate(section, cx));
                        })
                        .child(sidebar_icon(Icon::new(item.icon), &rush))
                        .child(div().flex_1().min_w_0().truncate().child(section.label()))
                        .when_some(dot, |row, tone| row.child(status_dot(tone, &rush)))
                        .into_any_element()
                }),
        )
        .when_some(direct, |column, file| {
            let app_state = app_state.clone();
            let icon =
                crate::views::composer::kind_icon(state.file_kind(&file.space_id, &file.path));
            let name = crate::models::spaces::file_name(&file.path).to_owned();
            column.child(
                crate::theme::sidebar_row("nav-open-file", state.file_host_active(), &rush)
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, |state, cx| {
                            if state.file_page.is_some() {
                                state.show_section(NavSection::Spaces, cx);
                            }
                        });
                    })
                    .child(sidebar_icon(Icon::new(icon), &rush))
                    .child(div().flex_1().min_w_0().truncate().child(name)),
            )
        })
        .into_any_element()
}

/// The footer: a quota ring per subscription, a spacer, the update button (when there is
/// something to do), then Settings. No text.
fn footer(app_state: &Entity<AppState>, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(FOOTER_HEIGHT))
        .flex_shrink_0()
        .px(SIDEBAR_INSET)
        .gap(px(2.0))
        .items_center()
        .children(quota::quota_rings(
            app_state,
            cx.rush_theme().on_frame(),
            cx,
        ))
        .child(div().flex_1())
        .children(background_button(app_state, cx))
        .children(updates::footer_button(app_state, cx))
        .child(operator_avatar_button(app_state, cx))
        .child(settings_button(app_state, cx))
        .into_any_element()
}

fn background_button(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let count = app_state.read(cx).active_background_runs;
    if count == 0 {
        return None;
    }
    let rush = cx.rush_theme().on_frame();
    let app_state = app_state.clone();
    let tooltip = crate::views::settings::count_noun(
        count,
        "background task running",
        "background tasks running",
    );
    Some(
        div()
            .relative()
            .flex_shrink_0()
            .size(px(FOOTER_BUTTON))
            .child(
                icon_button("sidebar-background-active")
                    .p_0()
                    .tooltip(tooltip)
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, |s, cx| {
                            s.navigate_settings(SettingsSectionKind::Background, cx)
                        });
                    })
                    .child(Icon::new(KitIcon::Activity).size(crate::theme::ICON_LG)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .right(px(4.0))
                    .child(status_dot(DotTone::Live, &rush)),
            )
            .into_any_element(),
    )
}

fn operator_avatar_button(app_state: &Entity<AppState>, cx: &App) -> AnyElement {
    let rush = cx.rush_theme().on_frame();
    let app_state = app_state.clone();
    div()
        .id("sidebar-operator-avatar")
        .flex_shrink_0()
        .size(px(FOOTER_BUTTON))
        .rounded(RADIUS_PILL)
        .cursor_pointer()
        .tooltip(|window, cx| Tooltip::new("Change your avatar").build(window, cx))
        .on_click(move |_, _, cx| {
            app_state.update(cx, |s, cx| {
                s.navigate_settings(SettingsSectionKind::App, cx)
            });
        })
        .child(operator_avatar_sized(FOOTER_BUTTON, rush, cx))
        .into_any_element()
}

/// Settings: the 28px icon button with the server's status dot; the tooltip says how the
/// server is doing. Chosen while the Settings page shows.
fn settings_button(app_state: &Entity<AppState>, cx: &App) -> AnyElement {
    let rush = cx.rush_theme().on_frame();
    let state = app_state.read(cx);
    let selected = state.active_section == NavSection::Settings;
    let (dot, tooltip) = match &state.server_status {
        ServerStatus::Ready(_) if state.feed_error.is_none() => {
            (DotTone::Ok, "Settings (Connected)")
        }
        ServerStatus::Ready(_) => (DotTone::Attention, "Settings (Feed reconnecting)"),
        ServerStatus::Starting => (DotTone::Attention, "Settings (Connecting)"),
        ServerStatus::Error(_) => (DotTone::Bad, "Settings (Connection error)"),
        ServerStatus::Stopped => (DotTone::Stopped, "Settings (Stopped)"),
        ServerStatus::Unconfigured => (DotTone::Stopped, "Settings (Not connected)"),
    };
    let app_state = app_state.clone();
    div()
        .relative()
        .flex_shrink_0()
        .size(px(FOOTER_BUTTON))
        .rounded(RADIUS_PILL)
        .when(selected, |this| this.bg(rush.selection))
        .child(
            icon_button("sidebar-settings")
                .p_0()
                .tooltip(tooltip)
                .on_click(move |_, _, cx| {
                    app_state.update(cx, |s, cx| s.navigate(NavSection::Settings, cx));
                })
                .child(Icon::new(KitIcon::Settings).size(crate::theme::ICON_LG)),
        )
        .child(
            div()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .child(status_dot(dot, &rush)),
        )
        .into_any_element()
}
