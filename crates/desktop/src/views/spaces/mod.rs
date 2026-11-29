pub mod helpers;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
    v_flex,
};
use gpui_kit_assets::IconName as LucideIcon;

use crate::fonts::mono_font;
use crate::models::{BundledSpaceSpec, SpaceView};
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_EYEBROW,
    TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
};
use helpers::{
    available_space_catalog, display_space_name, format_query_result, format_space_bots_summary,
    parse_query_input, preset_queries_for_space, validate_install_source,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct QuerySelectItem {
    value: String,
    title: SharedString,
}

impl QuerySelectItem {
    fn new(value: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
        }
    }
}

impl SelectItem for QuerySelectItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

pub struct SpacesView {
    app_state: Entity<AppState>,
    selected_space_id: Option<String>,
    synced_presets_for_space: Option<String>,
    toggling_space_id: Option<String>,
    uninstalling_space_id: Option<String>,
    installing_source: Option<String>,
    install_drawer_open: bool,
    query_drawer_open: bool,

    install_source_input: Entity<InputState>,

    query_preset_select: Entity<SelectState<Vec<QuerySelectItem>>>,
    query_name_input: Entity<InputState>,
    query_params_input: Entity<TextareaState>,
    query_running: bool,
    query_result: Option<String>,
    query_error: Option<String>,

    feedback_error: Option<String>,
    feedback_notice: Option<String>,

    _subscriptions: Vec<Subscription>,
}

impl SpacesView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let install_source_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("/path/to/space or https://github.com/...")
        });

        let query_preset_select =
            cx.new(|cx| SelectState::new(Vec::<QuerySelectItem>::new(), None, window, cx));
        let query_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. build_list_repos"));
        let query_params_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .default_value("{}")
                .placeholder("{\"limit\": 20}")
        });

        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let spaces = state.read(cx).spaces.clone();
            this.reconcile_selection(&spaces);
            cx.notify();
        });

        let preset_window_sub =
            cx.subscribe_in(&query_preset_select, window, |this, _, event, window, cx| {
                if let SelectEvent::Confirm(Some(tool)) = event {
                    let space_id = this.selected_space_id.clone().unwrap_or_default();
                    let default_args = preset_queries_for_space(&space_id)
                        .iter()
                        .find(|p| p.name == tool)
                        .map(|p| p.default_args)
                        .unwrap_or("{}");
                    this.query_name_input
                        .update(cx, |s, cx| s.set_value(tool.clone(), window, cx));
                    this.query_params_input.update(cx, |s, cx| {
                        s.set_value(default_args.to_owned(), window, cx)
                    });
                    this.query_error = None;
                    cx.notify();
                }
            });

        let initial_spaces = app_state.read(cx).spaces.clone();
        let initial_selected = initial_spaces.first().map(|s| s.id.clone());

        let mut view = Self {
            app_state,
            selected_space_id: initial_selected,
            synced_presets_for_space: None,
            toggling_space_id: None,
            uninstalling_space_id: None,
            installing_source: None,
            install_drawer_open: false,
            query_drawer_open: false,
            install_source_input,
            query_preset_select,
            query_name_input,
            query_params_input,
            query_running: false,
            query_result: None,
            query_error: None,
            feedback_error: None,
            feedback_notice: None,
            _subscriptions: vec![state_sub, preset_window_sub],
        };

        if let Some(id) = view.selected_space_id.clone() {
            view.sync_query_presets_for_space(&id, window, cx);
        }

        view
    }

    fn reconcile_selection(&mut self, spaces: &[SpaceView]) {
        let still_exists = self
            .selected_space_id
            .as_deref()
            .is_some_and(|id| spaces.iter().any(|s| s.id == id));
        if !still_exists {
            self.selected_space_id = spaces.first().map(|s| s.id.clone());
            self.query_result = None;
            self.query_error = None;
            if self.selected_space_id.is_none() {
                self.query_drawer_open = false;
            }
        }
    }

    fn open_query_drawer(&mut self, space_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_space_id.as_deref() == Some(space_id.as_str()) && self.query_drawer_open {
            self.query_drawer_open = false;
            cx.notify();
            return;
        }
        if self.selected_space_id.as_deref() != Some(space_id.as_str()) {
            self.selected_space_id = Some(space_id.clone());
            self.query_result = None;
            self.query_error = None;
            self.sync_query_presets_for_space(&space_id, window, cx);
        }
        self.query_drawer_open = true;
        cx.notify();
    }

    fn sync_query_presets_for_space(
        &mut self,
        space_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.synced_presets_for_space = Some(space_id.to_owned());
        let presets = preset_queries_for_space(space_id);
        let items: Vec<QuerySelectItem> = presets
            .iter()
            .map(|p| QuerySelectItem::new(p.name, format!("{} — {}", p.name, p.description)))
            .collect();
        self.query_preset_select.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            if let Some(first) = presets.first() {
                s.set_selected_value(&first.name.to_owned(), window, cx);
            } else {
                s.set_selected_index(None, window, cx);
            }
        });
        if let Some(first) = presets.first() {
            self.query_name_input
                .update(cx, |s, cx| s.set_value(first.name, window, cx));
            self.query_params_input
                .update(cx, |s, cx| s.set_value(first.default_args, window, cx));
        } else {
            self.query_name_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.query_params_input
                .update(cx, |s, cx| s.set_value("{}", window, cx));
        }
    }

    fn selected_space<'a>(&self, spaces: &'a [SpaceView]) -> Option<&'a SpaceView> {
        let id = self.selected_space_id.as_deref()?;
        spaces.iter().find(|s| s.id == id)
    }

    fn is_busy(&self) -> bool {
        self.installing_source.is_some()
            || self.toggling_space_id.is_some()
            || self.uninstalling_space_id.is_some()
    }

    fn toggle_space(&mut self, space_id: String, next_enabled: bool, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            self.feedback_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let runtime = state.runtime().clone();

        self.toggling_space_id = Some(space_id.clone());
        self.feedback_error = None;
        self.feedback_notice = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.toggle_space(&space_id, Some(next_enabled)).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.toggling_space_id = None;
                    match result {
                        Ok(updated) => {
                            let label = display_space_name(&updated.id);
                            let state_word = if updated.enabled {
                                "Enabled"
                            } else {
                                "Disabled"
                            };
                            view.feedback_error = None;
                            view.feedback_notice = Some(format!("{state_word} `{label}`."));
                            view.app_state.update(cx, |s, cx| {
                                if let Some(slot) =
                                    s.spaces.iter_mut().find(|sp| sp.id == updated.id)
                                {
                                    *slot = updated;
                                }
                                s.refresh_spaces(cx);
                                s.refresh_agents(cx);
                            });
                        }
                        Err(err) => {
                            view.feedback_error = Some(err.message);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn install_from_source(
        &mut self,
        source: String,
        clear_input: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let validated = match validate_install_source(&source) {
            Ok(val) => val,
            Err(err) => {
                self.feedback_error = Some(err);
                cx.notify();
                return;
            }
        };
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            self.feedback_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let runtime = state.runtime().clone();

        self.installing_source = Some(validated.clone());
        self.feedback_error = None;
        self.feedback_notice = Some(format!("Installing Space from `{validated}`…"));
        if clear_input {
            self.install_source_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.install_space(&validated).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.installing_source = None;
                    match result {
                        Ok(installed) => {
                            let id = installed.id.clone();
                            let label = display_space_name(&id);
                            view.selected_space_id = Some(id);
                            view.synced_presets_for_space = None;
                            view.install_drawer_open = false;
                            view.query_result = None;
                            view.query_error = None;
                            view.feedback_error = None;
                            view.feedback_notice = Some(format!("Installed Space `{label}`."));
                            view.app_state.update(cx, |s, cx| {
                                if let Some(slot) =
                                    s.spaces.iter_mut().find(|sp| sp.id == installed.id)
                                {
                                    *slot = installed;
                                } else {
                                    s.spaces.push(installed);
                                }
                                s.refresh_spaces(cx);
                                s.refresh_agents(cx);
                            });
                        }
                        Err(err) => {
                            view.feedback_error = Some(err.message);
                            view.feedback_notice = None;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn uninstall_space(&mut self, space_id: String, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            self.feedback_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let runtime = state.runtime().clone();

        self.uninstalling_space_id = Some(space_id.clone());
        self.feedback_error = None;
        self.feedback_notice = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.uninstall_space(&space_id).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.uninstalling_space_id = None;
                    match result {
                        Ok(resp) => {
                            let backup_note = resp
                                .backup
                                .as_ref()
                                .and_then(|v| v.as_str())
                                .map(|path| format!(" (backup saved at `{path}`)"))
                                .unwrap_or_default();
                            view.feedback_error = None;
                            view.feedback_notice =
                                Some(format!("Uninstalled `{}`{backup_note}.", resp.id));
                            if view.selected_space_id.as_deref() == Some(resp.id.as_str()) {
                                view.selected_space_id = None;
                                view.query_drawer_open = false;
                                view.query_result = None;
                                view.query_error = None;
                            }
                            view.app_state.update(cx, |s, cx| {
                                s.refresh_spaces(cx);
                                s.refresh_agents(cx);
                            });
                        }
                        Err(err) => {
                            view.feedback_error = Some(err.message);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_space_ui(&mut self, space_id: &str, cx: &mut Context<Self>) {
        let path = format!("/spaces/{space_id}");
        self.app_state.update(cx, |s, cx| {
            s.open_web_workspace(path, cx);
        });
    }

    fn run_query(&mut self, space_id: String, cx: &mut Context<Self>) {
        if self.query_running {
            return;
        }
        let tool_name = self.query_name_input.read(cx).value().to_string();
        let params_json = self.query_params_input.read(cx).value().to_string();
        let (tool, args) = match parse_query_input(&tool_name, &params_json) {
            Ok(parsed) => parsed,
            Err(err) => {
                self.query_error = Some(err);
                cx.notify();
                return;
            }
        };

        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            self.query_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let runtime = state.runtime().clone();

        self.query_running = true;
        self.query_error = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.query_space(&space_id, &tool, args).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.query_running = false;
                    match result {
                        Ok(val) => {
                            view.query_error = None;
                            view.query_result = Some(format_query_result(&val));
                        }
                        Err(err) => {
                            view.query_error = Some(err.message);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn render_header(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .w_full()
            .h(px(56.0))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_6()
            .child(
                div()
                    .text_size(TYPE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child("Spaces"),
            )
            .child(
                Button::new("spaces-toggle-package-install")
                    .outline()
                    .small()
                    .icon(Icon::new(LucideIcon::Package).size_3p5())
                    .label("Install from package")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.install_drawer_open = !this.install_drawer_open;
                        this.feedback_error = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_install_package_drawer(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.is_busy();
        let installing = self.installing_source.is_some();

        v_flex()
            .w_full()
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(TYPE_HEADLINE)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Install Space from package"),
                    )
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child("Paste a local directory path or a Git repository URL containing `space.toml`."),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.install_source_input)))
                    .child(
                        Button::new("spaces-install-submit")
                            .primary()
                            .small()
                            .label(if installing { "Installing…" } else { "Install" })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this.install_source_input.read(cx).value().to_string();
                                this.install_from_source(raw, true, window, cx);
                            })),
                    )
                    .child(
                        Button::new("spaces-install-cancel")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.install_drawer_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_installed_card(
        &self,
        space: &SpaceView,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let space_id = space.id.clone();
        let busy = self.is_busy();
        let is_toggling = self.toggling_space_id.as_deref() == Some(space_id.as_str());
        let is_inspecting =
            self.query_drawer_open && self.selected_space_id.as_deref() == Some(space_id.as_str());
        let bots_summary = format_space_bots_summary(space);
        let toggle_label = if is_toggling {
            "Saving…"
        } else if space.enabled {
            "Disable"
        } else {
            "Enable"
        };

        v_flex()
            .id(SharedString::from(format!("installed-space-card-{space_id}")))
            .w(px(284.0))
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .gap_3()
            .justify_between()
            .child(
                v_flex()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2p5()
                            .child(render_space_icon_tile(&space_id, space.enabled, rush))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(TYPE_HEADLINE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(display_space_name(&space_id)),
                                    )
                                    .child(render_status_pill(
                                        if space.enabled { "Enabled" } else { "Disabled" },
                                        space.enabled,
                                        rush,
                                    ))
                                    .when(space.installed && space.error.is_none(), |el| {
                                        el.child(render_outline_pill("Tables ready", rush))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .line_height(px(19.0))
                            .child(space.description.clone()),
                    )
                    .when_some(bots_summary, |el, summary| {
                        el.child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(
                                    Icon::new(LucideIcon::Bot)
                                        .size(px(12.0))
                                        .text_color(rush.text_subtle),
                                )
                                .child(summary),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .child(
                        div()
                            .font(mono_font(FontWeight::NORMAL))
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(
                                space
                                    .version
                                    .as_deref()
                                    .map(|v| format!("v{v}"))
                                    .unwrap_or_else(|| "v0.1.0".to_owned()),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(SharedString::from(format!("space-inspect-{space_id}")))
                                    .ghost()
                                    .xsmall()
                                    .label(if is_inspecting { "Hide" } else { "Query" })
                                    .on_click({
                                        let space_id = space_id.clone();
                                        cx.listener(move |this, _, window, cx| {
                                            this.open_query_drawer(space_id.clone(), window, cx);
                                        })
                                    }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("space-open-{space_id}")))
                                    .ghost()
                                    .xsmall()
                                    .label("Open")
                                    .on_click({
                                        let space_id = space_id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_space_ui(&space_id, cx);
                                        })
                                    }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("space-toggle-{space_id}")))
                                    .outline()
                                    .xsmall()
                                    .label(toggle_label)
                                    .disabled(busy)
                                    .on_click({
                                        let next_enabled = !space.enabled;
                                        let space_id = space_id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_space(space_id.clone(), next_enabled, cx);
                                        })
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_catalog_card(
        &self,
        spec: &BundledSpaceSpec,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let space_id = spec.id.clone();
        let source = spec.source.clone();
        let busy = self.is_busy();
        let is_installing_this = self.installing_source.as_deref() == Some(source.as_str());

        v_flex()
            .id(SharedString::from(format!("catalog-space-card-{space_id}")))
            .w(px(284.0))
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .gap_3()
            .justify_between()
            .child(
                v_flex()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2p5()
                            .child(render_space_icon_tile(&space_id, false, rush))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(TYPE_HEADLINE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(display_space_name(&space_id)),
                                    )
                                    .child(render_outline_pill("Built-in", rush)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .line_height(px(19.0))
                            .child(spec.description.clone()),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .child(
                        div()
                            .font(mono_font(FontWeight::NORMAL))
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(format!("v{}", spec.version)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("catalog-install-{space_id}")))
                            .outline()
                            .xsmall()
                            .label(if is_installing_this {
                                "Installing…"
                            } else {
                                "Install"
                            })
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.install_from_source(source.clone(), false, window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_query_drawer(&self, space: &SpaceView, cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let space_id = space.id.clone();
        let busy = self.is_busy();
        let is_uninstalling = self.uninstalling_space_id.as_deref() == Some(space_id.as_str());
        let presets = preset_queries_for_space(&space_id);

        v_flex()
            .w_full()
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(TYPE_HEADLINE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(format!("{} inspector & query runner", display_space_name(&space_id))),
                            )
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(format!(
                                        "{} screens · {} bots",
                                        space.screens.len(),
                                        space.bots.len()
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("space-drawer-uninstall")
                                    .ghost()
                                    .xsmall()
                                    .label(if is_uninstalling {
                                        "Uninstalling…"
                                    } else {
                                        "Uninstall"
                                    })
                                    .disabled(busy)
                                    .on_click({
                                        let space_id = space_id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.uninstall_space(space_id.clone(), cx);
                                        })
                                    }),
                            )
                            .child(
                                Button::new("space-drawer-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(LucideIcon::Close).size_3p5())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.query_drawer_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(!presets.is_empty(), |el| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(TYPE_EYEBROW)
                                .text_color(rush.text_subtle)
                                .child("Preset query"),
                        )
                        .child(Select::new(&self.query_preset_select).placeholder("Choose preset…")),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.query_name_input)))
                    .child(
                        Button::new("space-run-query")
                            .primary()
                            .small()
                            .label(if self.query_running {
                                "Running…"
                            } else {
                                "Run query"
                            })
                            .disabled(self.query_running || !space.enabled)
                            .on_click({
                                let space_id = space_id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    this.run_query(space_id.clone(), cx);
                                })
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .font(mono_font(FontWeight::NORMAL))
                    .child(Textarea::new(&self.query_params_input)),
            )
            .when_some(self.query_error.clone(), |el, err| {
                el.child(render_inline_banner(&err, true, &rush))
            })
            .child(
                div()
                    .w_full()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font(mono_font(FontWeight::NORMAL))
                    .text_size(TYPE_MICRO)
                    .text_color(if self.query_result.is_some() {
                        rush.text
                    } else {
                        rush.text_subtle
                    })
                    .child(self.query_result.clone().unwrap_or_else(|| {
                        "Run a read-only query to inspect formatted JSON output.".to_owned()
                    })),
            )
            .into_any_element()
    }
}

impl Render for SpacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.synced_presets_for_space != self.selected_space_id {
            if let Some(space_id) = self.selected_space_id.clone() {
                self.sync_query_presets_for_space(&space_id, window, cx);
            } else {
                self.synced_presets_for_space = None;
            }
        }
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let spaces = state.spaces.clone();
        let catalog = state.space_catalog.clone();
        let available = available_space_catalog(&catalog, &spaces);
        let selected_space = self.selected_space(&spaces).cloned();

        v_flex()
            .size_full()
            .bg(rush.canvas)
            .child(self.render_header(&rush, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(960.0))
                            .mx_auto()
                            .px_8()
                            .pt_1()
                            .pb_10()
                            .child(
                                v_flex()
                                    .gap_6()
                                    .child(
                                        div()
                                            .text_size(TYPE_BODY)
                                            .text_color(rush.text_muted)
                                            .child("Install spaces that add tools, tables, and starter bots to your workspace."),
                                    )
                                    .when(self.install_drawer_open, |el| {
                                        el.child(self.render_install_package_drawer(&rush, cx))
                                    })
                                    .when_some(self.feedback_error.clone(), |el, err| {
                                        el.child(render_inline_banner(&err, true, &rush))
                                    })
                                    .when_some(self.feedback_notice.clone(), |el, note| {
                                        el.child(render_inline_banner(&note, false, &rush))
                                    })
                                    .child(
                                        v_flex()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .text_size(TYPE_BODY)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rush.text_muted)
                                                    .child("Your Spaces"),
                                            )
                                            .child(if spaces.is_empty() {
                                                div()
                                                    .p_4()
                                                    .rounded(RADIUS_LG)
                                                    .bg(rush.item)
                                                    .text_size(TYPE_SECONDARY)
                                                    .text_color(rush.text_subtle)
                                                    .child("No Spaces installed yet. Pick one from Available Spaces below.")
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_3()
                                                    .children(
                                                        spaces
                                                            .iter()
                                                            .map(|space| self.render_installed_card(space, &rush, cx)),
                                                    )
                                                    .into_any_element()
                                            }),
                                    )
                                    .when(self.query_drawer_open, |el| {
                                        el.when_some(selected_space, |el, space| {
                                            el.child(self.render_query_drawer(&space, cx))
                                        })
                                    })
                                    .when(!available.is_empty(), |el| {
                                        el.child(
                                            v_flex()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .text_size(TYPE_BODY)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rush.text_muted)
                                                        .child("Available Spaces"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap_3()
                                                        .children(
                                                            available
                                                                .into_iter()
                                                                .map(|spec| self.render_catalog_card(spec, &rush, cx)),
                                                        ),
                                                ),
                                        )
                                    }),
                            ),
                    ),
            )
    }
}

fn render_space_icon_tile(space_id: &str, active: bool, rush: &RushTheme) -> AnyElement {
    let icon = match space_id {
        "build" => LucideIcon::CodeXml,
        "research" => LucideIcon::Search,
        "office" => LucideIcon::FileText,
        _ => LucideIcon::Boxes,
    };

    div()
        .w(px(36.0))
        .h(px(36.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_MD)
        .bg(rush.fill)
        .border_1()
        .border_color(rush.hair)
        .child(
            Icon::new(icon)
                .size(px(17.0))
                .text_color(if active { rush.text } else { rush.text_muted }),
        )
        .into_any_element()
}

fn render_status_pill(label: &str, active: bool, rush: &RushTheme) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded(RADIUS_PILL)
        .bg(if active {
            rush.success_surface
        } else {
            rush.fill
        })
        .text_size(TYPE_EYEBROW)
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            rush.success
        } else {
            rush.text_muted
        })
        .child(label.to_owned())
        .into_any_element()
}

fn render_outline_pill(label: &str, rush: &RushTheme) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded(RADIUS_PILL)
        .border_1()
        .border_color(rush.hair)
        .text_size(TYPE_EYEBROW)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_muted)
        .child(label.to_owned())
        .into_any_element()
}

fn render_inline_banner(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(RADIUS_MD)
        .bg(if is_error {
            rush.danger_surface
        } else {
            rush.success_surface
        })
        .text_size(TYPE_SECONDARY)
        .text_color(if is_error { rush.danger } else { rush.success })
        .child(message.to_owned())
        .into_any_element()
}
