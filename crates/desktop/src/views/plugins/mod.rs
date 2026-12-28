//! Plugins page (Sidebar › Plugins, `⌘6`): browse official plugin packs, install or remove
//! them, and toggle installed plugins on or off.

mod load;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::plugins::{PluginRecord, PluginsLoad};
use crate::shell::{
    HEADER_EDGE_INSET, WINDOW_HEADER_HEIGHT, header_glass_button, page_width, window_drag,
};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, CONTROL_HEIGHT, Confirm, ICON_SM, KeyboardStop as _, RADIUS_MD,
    RushTheme, SmoothHoverExt as _, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
    choice_grid_with_gap, confirm_dialog, destructive_button, error_line, kv_row, load_failed,
    loading_line, notice, page_content_padding, secondary_button, segmented_labeled, side_panel,
    side_panel_share, toggle, toolbar_search, toolbar_title,
};

const GRID_GAP: gpui::Pixels = px(12.0);
const INSPECTOR_WIDTH: f32 = 324.0;
const INSPECTOR_DOCK_MIN: f32 = 1100.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum PluginsFilter {
    #[default]
    All,
    Installed,
    Catalog,
}

impl PluginsFilter {
    const ALL: [Self; 3] = [Self::All, Self::Installed, Self::Catalog];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Installed => "Installed",
            Self::Catalog => "Catalog",
        }
    }
}

pub struct PluginsView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    focus_handle: FocusHandle,
    filter: PluginsFilter,
    query: String,
    search_open: bool,
    selected: Option<String>,
    leaving: Option<String>,
    inspector_share: f32,
    was_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl PluginsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search plugins"));
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if value != this.query {
                    this.query = value;
                    cx.notify();
                }
            }
            InputEvent::Blur if this.query.trim().is_empty() && this.search_open => {
                this.search_open = false;
                cx.notify();
            }
            _ => {}
        });
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let open = state.read(cx).active_section == NavSection::Plugins;
            if open && !this.was_open {
                state.update(cx, |s, cx| s.load_plugins(cx));
            }
            this.was_open = open;
            cx.notify();
        });
        let open = app_state.read(cx).active_section == NavSection::Plugins;
        if open {
            app_state.update(cx, |s, cx| s.load_plugins(cx));
        }
        Self {
            app_state,
            search,
            focus_handle: cx.focus_handle(),
            filter: PluginsFilter::All,
            query: String::new(),
            search_open: false,
            selected: None,
            leaving: None,
            inspector_share: 0.0,
            was_open: open,
            _subscriptions: vec![search_sub, state_sub],
        }
    }

    fn search_shown(&self) -> bool {
        self.search_open || !self.query.trim().is_empty()
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.selected != id {
            if self.selected.is_some() && id.is_none() {
                self.leaving = self.selected.clone();
            }
            self.selected = id;
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "/" && !self.search_shown() {
            self.open_search(window, cx);
            cx.stop_propagation();
        } else if key == "escape" {
            if self.search_shown() {
                self.close_search(window, cx);
            } else if self.selected.is_some() {
                self.select(None, cx);
            }
        }
    }

    fn filtered<'a>(&self, items: &'a [PluginRecord]) -> Vec<&'a PluginRecord> {
        let q = self.query.trim().to_ascii_lowercase();
        items
            .iter()
            .filter(|plugin| match self.filter {
                PluginsFilter::All => true,
                PluginsFilter::Installed => plugin.installed,
                PluginsFilter::Catalog => !plugin.installed,
            })
            .filter(|plugin| {
                if q.is_empty() {
                    return true;
                }
                plugin.name.to_ascii_lowercase().contains(&q)
                    || plugin.id.to_ascii_lowercase().contains(&q)
                    || plugin.description.to_ascii_lowercase().contains(&q)
                    || plugin.category.to_ascii_lowercase().contains(&q)
                    || plugin
                        .skills
                        .iter()
                        .any(|s| s.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    fn confirm_remove(&self, plugin: PluginRecord, window: &mut Window, cx: &mut Context<Self>) {
        let app_state = self.app_state.clone();
        let name = plugin.name.clone();
        let id = plugin.id.clone();
        let view = cx.entity().downgrade();
        confirm_dialog(
            Confirm {
                title: format!("Remove {name}?").into(),
                body: "Its skills will be removed from your bots. You can install it again from the catalog.".into(),
                action: "Remove".into(),
                destructive: true,
            },
            move |_, cx| {
                app_state.update(cx, |s, cx| s.uninstall_plugin(id.clone(), cx));
                let _ = view.update(cx, |this, cx| {
                    if this.selected.as_deref() == Some(id.as_str()) {
                        this.select(None, cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    fn top_row(&self, rush: RushTheme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let pad = page_content_padding(window);
        let start = crate::shell::row_start(pad, state, window);
        let view = cx.entity();
        let search_view = view.clone();
        let options: Vec<(PluginsFilter, gpui::SharedString)> = PluginsFilter::ALL
            .iter()
            .map(|&f| (f, f.label().into()))
            .collect();
        let tabs = segmented_labeled(
            "plugins-filter",
            options,
            self.filter,
            &rush,
            move |filter, _, cx| {
                view.update(cx, |this, cx| {
                    this.filter = filter;
                    cx.notify();
                });
            },
        )
        .toolbar()
        .fill(true);
        let search = if self.search_shown() {
            div()
                .min_w_0()
                .w(px(220.0))
                .child(toolbar_search(&self.search, &rush))
                .into_any_element()
        } else {
            header_glass_button(
                &self.app_state,
                "plugins-search",
                IconName::Search.into(),
                "Search plugins",
                move |window, cx| {
                    search_view.update(cx, |this, cx| this.open_search(window, cx));
                },
            )
            .into_any_element()
        };
        h_flex()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(start)
            .pr(HEADER_EDGE_INSET)
            .gap_2()
            .items_center()
            .child(
                toolbar_title(div())
                    .pr_1()
                    .text_color(rush.text)
                    .child("Plugins"),
            )
            .child(div().w(px(240.0)).flex_shrink_0().child(tabs))
            .child(window_drag(div().id("plugins-drag")).flex_1().h_full())
            .child(search)
            .into_any_element()
    }

    fn plugin_card(
        &self,
        plugin: &PluginRecord,
        busy: Option<&str>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected.as_deref() == Some(plugin.id.as_str());
        let is_busy = busy == Some(plugin.id.as_str());
        let select_id = plugin.id.clone();
        let app_state = self.app_state.clone();
        let action_id = plugin.id.clone();
        let skill_count = plugin.skills.len();
        let meta = if skill_count == 1 {
            "1 skill".to_owned()
        } else {
            format!("{skill_count} skills")
        };

        let trailing: AnyElement = if plugin.installed {
            let app_state = app_state.clone();
            let id = action_id.clone();
            let label = format!("Enable {}", plugin.name);
            div()
                .id(gpui::SharedString::from(format!("plugin-toggle-wrap-{id}")))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    toggle(format!("plugin-toggle-{id}"), &rush)
                        .checked(plugin.enabled)
                        .disabled(is_busy)
                        .accessibility_label(label)
                        .on_change(move |&next_enabled, _, cx| {
                            app_state.update(cx, |s, cx| {
                                s.set_plugin_enabled(id.clone(), next_enabled, cx)
                            });
                        }),
                )
                .into_any_element()
        } else {
            let id = action_id.clone();
            secondary_button(format!("plugin-install-{id}"))
                .label(if is_busy { "Installing…" } else { "Install" })
                .disabled(is_busy)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    app_state.update(cx, |s, cx| s.install_plugin(id.clone(), cx));
                })
                .into_any_element()
        };

        v_flex()
            .id(gpui::SharedString::from(format!(
                "plugin-card-{}",
                plugin.id
            )))
            .w_full()
            .min_w_0()
            .p_4()
            .gap_2()
            .keyboard_stop_on(&self.focus_handle)
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.focus_edge()))
            .bg(if selected {
                rush.selection
            } else {
                rush.inset()
            })
            .cursor_pointer()
            .smooth()
            .when(!selected, |card| card.hover_bg(rush.fill))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select(Some(select_id.clone()), cx);
            }))
            .child(
                div()
                    .type_size(TYPE_BODY)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(plugin.name.clone()),
            )
            .child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .h(crate::theme::line_height(TYPE_SECONDARY) * 2.0)
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(plugin.description.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .h(CONTROL_HEIGHT)
                    .when(!plugin.category.is_empty(), |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(category_label(&plugin.category)),
                        )
                    })
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .flex_shrink_0()
                            .child(meta),
                    )
                    .child(div().flex_1())
                    .child(div().flex_shrink_0().child(trailing)),
            )
            .into_any_element()
    }

    fn render_inspector(
        &self,
        plugin: &PluginRecord,
        busy: Option<&str>,
        floating: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_busy = busy == Some(plugin.id.as_str());
        let app_state = self.app_state.clone();
        let id = plugin.id.clone();

        let action_row: AnyElement = if plugin.installed {
            let remove_plugin = plugin.clone();
            let toggle_id = id.clone();
            let next_enabled = !plugin.enabled;
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    secondary_button(format!("plugin-ins-toggle-{toggle_id}"))
                        .label(if plugin.enabled { "Disable" } else { "Enable" })
                        .disabled(is_busy)
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |s, cx| {
                                s.set_plugin_enabled(toggle_id.clone(), next_enabled, cx)
                            });
                        }),
                )
                .child(
                    destructive_button(format!("plugin-ins-remove-{id}"))
                        .label("Remove…")
                        .disabled(is_busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_remove(remove_plugin.clone(), window, cx);
                        })),
                )
                .into_any_element()
        } else {
            secondary_button(format!("plugin-ins-install-{id}"))
                .label(if is_busy { "Installing…" } else { "Install" })
                .disabled(is_busy)
                .on_click(move |_, _, cx| {
                    app_state.update(cx, |s, cx| s.install_plugin(id.clone(), cx));
                })
                .into_any_element()
        };

        let mut details = vec![
            kv_row("Version", plugin.version.clone(), &rush),
            kv_row(
                "Source",
                if plugin.official {
                    "Official catalog".to_owned()
                } else {
                    plugin.source.clone()
                },
                &rush,
            ),
            kv_row(
                "Status",
                match (plugin.installed, plugin.enabled) {
                    (false, _) => "Not installed",
                    (true, true) => "Enabled",
                    (true, false) => "Disabled",
                }
                .to_owned(),
                &rush,
            ),
        ];
        if !plugin.category.is_empty() {
            details.push(kv_row("Category", category_label(&plugin.category), &rush));
        }

        let body = v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p_4()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .type_size(TYPE_HEADLINE)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(plugin.name.clone()),
                    )
                    .when(!plugin.description.is_empty(), |col| {
                        col.child(
                            div()
                                .type_size(TYPE_BODY)
                                .text_color(rush.text_muted)
                                .child(plugin.description.clone()),
                        )
                    })
                    .child(action_row),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section_heading("Details", rush))
                    .children(details),
            )
            .when(!plugin.skills.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_1p5()
                        .child(section_heading("Included Skills", rush))
                        .children(plugin.skills.iter().map(|skill| {
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Icon::new(IconName::BookOpen)
                                        .size(ICON_SM)
                                        .text_color(rush.icon),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .child(skill.clone()),
                                )
                        })),
                )
            });

        let header = h_flex()
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl_4()
            .pr_2()
            .gap_2()
            .items_center()
            .justify_between()
            .child(toolbar_title(div()).text_color(rush.text).child("Plugin"))
            .child(crate::theme::glass_button(
                "plugins-inspector-close",
                KitIcon::X,
                "Close",
                {
                    let view = cx.weak_entity();
                    move |_, cx| {
                        let _ = view.update(cx, |this, cx| this.select(None, cx));
                    }
                },
            ));

        let shadow = cx.rush_theme().shadow_float();
        v_flex()
            .w(px(INSPECTOR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .map(|this| {
                if floating {
                    this.bg(rush.raised).shadow(shadow)
                } else {
                    this.when(!rush.native_toolbar, |panel| panel.bg(rush.canvas))
                        .border_l_1()
                        .border_color(rush.hair)
                }
            })
            .child(header)
            .child(body)
            .into_any_element()
    }
}

impl Focusable for PluginsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PluginsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let padding = page_content_padding(window);
        let floating = window.viewport_size().width < px(INSPECTOR_DOCK_MIN);
        let (items_state, busy, error) = {
            let state = self.app_state.read(cx);
            (
                state.plugins.items.clone(),
                state.plugins.busy.clone(),
                state.plugins.error.clone(),
            )
        };

        let top_row = self.top_row(rush, window, cx);
        let body: AnyElement = match &items_state {
            PluginsLoad::Idle | PluginsLoad::Loading => div()
                .p(padding)
                .child(loading_line("Loading plugins…", &rush))
                .into_any_element(),
            PluginsLoad::Failed(detail) => {
                let app_state = self.app_state.clone();
                div()
                    .p(padding)
                    .child(load_failed(
                        "plugins-retry",
                        "Couldn't load plugins",
                        detail,
                        move |_, _, cx| {
                            app_state.update(cx, |s, cx| s.load_plugins(cx));
                        },
                        &rush,
                    ))
                    .into_any_element()
            }
            PluginsLoad::Ready(items) => {
                let mut shown = self.filtered(items);
                if shown.is_empty() {
                    div()
                        .p(padding)
                        .child(notice(
                            if self.query.trim().is_empty() {
                                "No plugins here"
                            } else {
                                "Nothing matches"
                            },
                            if self.query.trim().is_empty() {
                                "Switch tabs to browse available plugin packs."
                            } else {
                                "Try another search."
                            },
                            None,
                            &rush,
                        ))
                        .into_any_element()
                } else {
                    shown.sort_by_key(|plugin| !plugin.installed);
                    let panel_width = if floating {
                        0.0
                    } else {
                        INSPECTOR_WIDTH * self.inspector_share
                    };
                    let width = page_width(self.app_state.read(cx), window)
                        - padding * 2.0
                        - px(panel_width);
                    let grid = choice_grid_with_gap(
                        plugin_columns(width),
                        GRID_GAP,
                        shown
                            .into_iter()
                            .map(|p| self.plugin_card(p, busy.as_deref(), rush, cx)),
                    );
                    div()
                        .id("plugins-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(
                            v_flex()
                                .w_full()
                                .gap_4()
                                .px(padding)
                                .py(padding)
                                .when_some(error, |col, msg| col.child(error_line(&msg, &rush)))
                                .child(grid),
                        )
                        .into_any_element()
                }
            }
        };

        let shown_id = self.selected.as_deref().or(self.leaving.as_deref());
        let inspector = match (&items_state, shown_id) {
            (PluginsLoad::Ready(items), Some(id)) => items
                .iter()
                .find(|p| p.id == id)
                .map(|p| self.render_inspector(p, busy.as_deref(), floating, rush, cx)),
            _ => None,
        };
        let open = self.selected.is_some() && inspector.is_some();
        self.inspector_share = side_panel_share("plugins-inspector", open, window, cx);
        if !open && self.inspector_share == 0.0 {
            self.leaving = None;
        }

        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(top_row)
            .child(div().flex_1().min_h_0().child(body));

        let layout = h_flex().relative().size_full().child(main).when_some(
            inspector.filter(|_| self.inspector_share > 0.0),
            |row, panel| {
                if !floating {
                    row.children(side_panel(self.inspector_share, px(INSPECTOR_WIDTH), panel))
                } else {
                    row.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-INSPECTOR_WIDTH * (1.0 - self.inspector_share)))
                            .w(px(INSPECTOR_WIDTH))
                            .child(panel),
                    )
                }
            },
        );

        div()
            .id("plugins")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .child(crate::shell::work_area(layout.into_any_element(), rush))
    }
}

fn section_heading(title: impl Into<gpui::SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .px_3()
        .pb_1()
        .type_size(TYPE_MICRO)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rush.text_subtle)
        .child(title.into())
        .into_any_element()
}

fn category_label(raw: &str) -> String {
    let mut chars = raw.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn plugin_columns(width: gpui::Pixels) -> usize {
    let min_card = px(288.0);
    (((width + GRID_GAP) / (min_card + GRID_GAP)) as usize).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_grid_adapts_to_available_space() {
        assert_eq!(plugin_columns(px(280.0)), 1);
        assert_eq!(plugin_columns(px(587.0)), 1);
        assert_eq!(plugin_columns(px(588.0)), 2);
        assert_eq!(plugin_columns(px(960.0) - px(INSPECTOR_WIDTH)), 2);
        assert_eq!(plugin_columns(px(800.0)), 2);
        assert_eq!(plugin_columns(px(960.0)), 3);
        assert_eq!(plugin_columns(px(1550.0)), 4);
    }
}
