pub mod build;
pub mod design;
pub mod office;
pub mod research;
mod gate;
mod mission_feed;
pub mod helpers;
mod nav;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
    v_flex,
};
use gpui_kit_assets::IconName as LucideIcon;

use crate::fonts::mono_font;
use crate::models::space_pages::has_desktop_page;
use crate::models::{BundledSpaceSpec, SpaceView};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme, RADIUS_LG, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, TYPE_TITLE, destructive_button, field_area, field_control, field_control_sm,
    ghost_button, icon_button, primary_button, secondary_button, section_label,
};
use helpers::{
    available_space_catalog, display_space_name, format_query_result, format_space_bots_summary,
    format_space_meta, parse_query_input, preset_queries_for_space, validate_install_source,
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
    /// The Build page, made the first time it opens and kept while the app runs.
    build_view: Option<Entity<build::BuildSpaceView>>,
    research_view: Option<Entity<research::ResearchSpaceView>>,
    office_view: Option<Entity<office::OfficeSpaceView>>,
    design_view: Option<Entity<design::DesignSpaceView>>,
    selected_space_id: Option<String>,
    synced_presets_for_space: Option<String>,
    toggling_space_id: Option<String>,
    confirm_uninstall_space_id: Option<String>,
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
            let s = state.read(cx);
            if s.active_section != NavSection::Spaces {
                return;
            }
            let spaces = s.spaces.clone();
            this.reconcile_selection(&spaces);
            cx.notify();
        });

        let preset_window_sub = cx.subscribe_in(
            &query_preset_select,
            window,
            |this, _, event, window, cx| {
                if let SelectEvent::Confirm(Some(tool)) = event {
                    let space_id = this.selected_space_id.clone().unwrap_or_default();
                    let default_args = preset_queries_for_space(&space_id)
                        .iter()
                        .find(|p| p.name == tool)
                        .map(|p| p.default_args)
                        .unwrap_or("{}");
                    this.query_name_input
                        .update(cx, |s, cx| s.set_value(tool.clone(), window, cx));
                    this.query_params_input
                        .update(cx, |s, cx| s.set_value(default_args.to_owned(), window, cx));
                    this.query_error = None;
                    cx.notify();
                }
            },
        );

        let initial_spaces = app_state.read(cx).spaces.clone();
        let initial_selected = initial_spaces.first().map(|s| s.id.clone());

        let mut view = Self {
            app_state,
            build_view: None,
            research_view: None,
            office_view: None,
            design_view: None,
            selected_space_id: initial_selected,
            synced_presets_for_space: None,
            toggling_space_id: None,
            confirm_uninstall_space_id: None,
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
            .map(|p| QuerySelectItem::new(p.name, p.description))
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
                            view.feedback_notice = Some(format!("{state_word} {label}."));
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
        self.feedback_notice = Some(format!("Installing Space from {validated}…"));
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
                            view.feedback_notice = Some(format!("Installed {label}."));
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

        self.confirm_uninstall_space_id = None;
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
                                .map(|path| format!(" and saved a database backup at {path}"))
                                .unwrap_or_default();
                            view.feedback_error = None;
                            view.feedback_notice = Some(format!(
                                "Removed {}{backup_note}.",
                                display_space_name(&resp.id)
                            ));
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
        self.app_state.update(cx, |s, cx| s.open_space(space_id, cx));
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

    /// Page heading block at the top of the content column: title and lead line on the left,
    /// the ghost "Install from package" action bottom-aligned on the right.
    fn render_header(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        crate::shell::window_drag(h_flex().id("spaces-catalog-header"))
            .w_full()
            .items_end()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TYPE_TITLE)
                    .line_height(px(26.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child("Spaces"),
            )
            .child(
                ghost_button("spaces-toggle-package-install")
                    .icon(Icon::new(LucideIcon::Package))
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
                    .gap_1()
                    .child(
                        div()
                            .text_size(TYPE_HEADLINE)
                            .line_height(px(22.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Install a Space from a package"),
                    )
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.text_muted)
                            .child("Paste a local folder path or a git URL that contains a space.toml file."),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(field_control_sm(Input::new(&self.install_source_input))))
                    .child(
                        primary_button("spaces-install-submit")
                            .label(if installing { "Installing…" } else { "Install" })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this.install_source_input.read(cx).value().to_string();
                                this.install_from_source(raw, true, window, cx);
                            })),
                    )
                    .child(
                        ghost_button("spaces-install-cancel")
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
        developer_mode: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let space_id = space.id.clone();
        let busy = self.is_busy();
        let is_toggling = self.toggling_space_id.as_deref() == Some(space_id.as_str());
        let is_uninstalling = self.uninstalling_space_id.as_deref() == Some(space_id.as_str());
        let confirming_uninstall =
            !space.enabled && self.confirm_uninstall_space_id.as_deref() == Some(space_id.as_str());
        let is_inspecting =
            self.query_drawer_open && self.selected_space_id.as_deref() == Some(space_id.as_str());
        let bots_summary = format_space_bots_summary(space);
        let toggle_label = match (is_toggling, space.enabled) {
            (true, true) => "Disabling…",
            (true, false) => "Enabling…",
            (false, true) => "Disable",
            (false, false) => "Enable",
        };

        render_space_card(
            SharedString::from(format!("installed-space-card-{space_id}")),
            &space_id,
            &space.description,
            !space.enabled,
            rush,
        )
        .child(
            v_flex()
                .w_full()
                .mt_auto()
                .gap_2()
                .when_some(bots_summary, |el, summary| {
                    el.child(
                        div()
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.text_subtle)
                            .child(summary),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .flex_wrap()
                        .justify_between()
                        .gap_2()
                        .child(render_version(space.version.as_deref(), rush))
                        .child(
                            h_flex()
                                .ml_auto()
                                .items_center()
                                .gap_1()
                                .when(developer_mode, |this| {
                                    this.child(
                                        ghost_button(SharedString::from(format!(
                                            "space-inspect-{space_id}"
                                        )))
                                        .label(if is_inspecting { "Hide" } else { "Query" })
                                        .on_click({
                                            let space_id = space_id.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                this.open_query_drawer(space_id.clone(), window, cx);
                                            })
                                        }),
                                    )
                                })
                                .when(!space.enabled && !confirming_uninstall, |this| {
                                    this.child(
                                        ghost_button(SharedString::from(format!(
                                            "space-uninstall-{space_id}"
                                        )))
                                        .label(if is_uninstalling {
                                            "Uninstalling…"
                                        } else {
                                            "Uninstall"
                                        })
                                        .disabled(busy)
                                        .on_click({
                                            let space_id = space_id.clone();
                                            cx.listener(move |this, _, _, cx| {
                                                this.confirm_uninstall_space_id =
                                                    Some(space_id.clone());
                                                cx.notify();
                                            })
                                        }),
                                    )
                                })
                                .when(confirming_uninstall, |this| {
                                    this.child(
                                        ghost_button(SharedString::from(format!(
                                            "space-uninstall-cancel-{space_id}"
                                        )))
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_uninstall_space_id = None;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        destructive_button(SharedString::from(format!(
                                            "space-uninstall-confirm-{space_id}"
                                        )))
                                        .label("Uninstall")
                                        .disabled(busy)
                                        .on_click({
                                            let space_id = space_id.clone();
                                            cx.listener(move |this, _, _, cx| {
                                                this.uninstall_space(space_id.clone(), cx);
                                            })
                                        }),
                                    )
                                })
                                .when(!confirming_uninstall, |this| {
                                    this.child(
                                        ghost_button(SharedString::from(format!(
                                            "space-toggle-{space_id}"
                                        )))
                                        .label(toggle_label)
                                        .disabled(busy)
                                        .on_click({
                                            let next_enabled = !space.enabled;
                                            let space_id = space_id.clone();
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_space(space_id.clone(), next_enabled, cx);
                                            })
                                        }),
                                    )
                                })
                                .when(space.enabled && has_desktop_page(&space_id), |this| this.child(
                                    secondary_button(SharedString::from(format!(
                                        "space-open-{space_id}"
                                    )))
                                    .label("Open")
                                    .on_click({
                                        let space_id = space_id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_space_ui(&space_id, cx);
                                        })
                                    }),
                                )),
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

        render_space_card(
            SharedString::from(format!("catalog-space-card-{space_id}")),
            &space_id,
            &spec.description,
            false,
            rush,
        )
        .child(
            h_flex()
                .w_full()
                .mt_auto()
                .items_center()
                .justify_between()
                .gap_2()
                .child(render_version(Some(spec.version.as_str()), rush))
                .child(
                    secondary_button(SharedString::from(format!("catalog-install-{space_id}")))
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
        // One primary per view: the install form owns it while it is open.
        let run_query_button = if self.install_drawer_open {
            secondary_button("space-run-query")
        } else {
            primary_button("space-run-query")
        };

        v_flex()
            .w_full()
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(TYPE_HEADLINE)
                                    .line_height(px(22.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(format!("Query {}", display_space_name(&space_id))),
                            )
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .line_height(px(16.0))
                                    .text_color(rush.text_subtle)
                                    .child(format_space_meta(space)),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                destructive_button("space-drawer-uninstall")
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
                                icon_button("space-drawer-close")
                                    .icon(Icon::new(LucideIcon::Close))
                                    .tooltip("Close")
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
                        .child(section_label("Preset query", &rush))
                        .child(
                            field_control(Select::new(&self.query_preset_select))
                                .placeholder("Choose a preset…"),
                        ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font(mono_font(FontWeight::NORMAL))
                            .child(field_control_sm(Input::new(&self.query_name_input))),
                    )
                    .child(
                        run_query_button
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
                    .child(field_area(Textarea::new(&self.query_params_input))),
            )
            .when_some(self.query_error.clone(), |el, err| {
                el.child(render_inline_feedback(&err, true, &rush))
            })
            .child(match self.query_result.clone() {
                Some(result) => div()
                    .w_full()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font(mono_font(FontWeight::NORMAL))
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text)
                    .child(result)
                    .into_any_element(),
                None => div()
                    .w_full()
                    .text_size(TYPE_SECONDARY)
                    .line_height(px(18.0))
                    .text_color(rush.text_subtle)
                    .child("Run a read-only query to see its JSON output here.")
                    .into_any_element(),
            })
            .into_any_element()
    }
}

impl Render for SpacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(page) = self.app_state.read(cx).space_pages.active.clone()
            && let Some(view) = self.space_page(&page, window, cx)
        {
            return view;
        }
        self.render_catalog(window, cx).into_any_element()
    }
}

/// The Spaces catalog's centred column width.
const CATALOG_MAX_WIDTH: gpui::Pixels = px(960.0);

impl SpacesView {
    /// The open Space's desktop page, made on first use.
    fn space_page(&mut self, space_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match space_id {
            "build" => {
                let app_state = self.app_state.clone();
                let view = self
                    .build_view
                    .get_or_insert_with(|| cx.new(|cx| build::BuildSpaceView::new(app_state, window, cx)));
                Some(view.clone().into_any_element())
            }
            "research" => {
                let app_state = self.app_state.clone();
                let view = self
                    .research_view
                    .get_or_insert_with(|| cx.new(|cx| research::ResearchSpaceView::new(app_state, window, cx)));
                Some(view.clone().into_any_element())
            }
            "office" => {
                let app_state = self.app_state.clone();
                let view = self
                    .office_view
                    .get_or_insert_with(|| cx.new(|cx| office::OfficeSpaceView::new(app_state, window, cx)));
                Some(view.clone().into_any_element())
            }
            "design" => {
                let app_state = self.app_state.clone();
                let view = self
                    .design_view
                    .get_or_insert_with(|| cx.new(|cx| design::DesignSpaceView::new(app_state, window, cx)));
                Some(view.clone().into_any_element())
            }
            _ => None,
        }
    }

    fn render_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.synced_presets_for_space != self.selected_space_id {
            if let Some(space_id) = self.selected_space_id.clone() {
                self.sync_query_presets_for_space(&space_id, window, cx);
            } else {
                self.synced_presets_for_space = None;
            }
        }
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let developer_mode = state.developer_mode;
        let spaces = state.spaces.clone();
        let catalog = state.space_catalog.clone();
        let available = available_space_catalog(&catalog, &spaces);
        let selected_space = self.selected_space(&spaces).cloned();
        let empty_copy = if available.is_empty() {
            "No Spaces installed. Install one from a package folder or git URL."
        } else {
            "No Spaces installed yet. Install one below, or from a package."
        };

        // The centred column's left edge in the window.
        let page_width = window.viewport_size().width - crate::shell::rail::RAIL_WIDTH;
        let column_left =
            crate::shell::rail::RAIL_WIDTH + ((page_width - CATALOG_MAX_WIDTH).max(px(0.0)) / 2.0);
        v_flex().relative().size_full().child(
            div().flex_1().min_h_0().overflow_y_scrollbar().child(
                div()
                    .w_full()
                    .max_w(CATALOG_MAX_WIDTH)
                    .mx_auto()
                    .px_8()
                    // Only at narrow widths, where the column starts at the rail, would the
                    // title sit against the traffic lights.
                    .pl(crate::shell::clear_lights(px(32.0), column_left, window))
                    .pb_6()
                    // The catalog's blank top drags the window; it scrolls away with the page.
                    .child(
                        crate::shell::window_drag(div().id("spaces-catalog-top"))
                            .w_full()
                            .h(px(24.0)),
                    )
                    .child(
                        v_flex()
                            .gap_6()
                            .child(
                                v_flex()
                                    .gap_3()
                                    .child(self.render_header(&rush, cx))
                                    .when(self.install_drawer_open, |el| {
                                        el.child(self.render_install_package_drawer(&rush, cx))
                                    })
                                    .when_some(self.feedback_error.clone(), |el, err| {
                                        el.child(render_inline_feedback(&err, true, &rush))
                                    })
                                    .when_some(self.feedback_notice.clone(), |el, note| {
                                        // An install still running is progress, not success.
                                        if self.installing_source.is_some() {
                                            el.child(
                                                div()
                                                    .text_size(TYPE_SECONDARY)
                                                    .line_height(px(18.0))
                                                    .text_color(rush.text_muted)
                                                    .child(note),
                                            )
                                        } else {
                                            el.child(render_inline_feedback(&note, false, &rush))
                                        }
                                    }),
                            )
                            .child(
                                v_flex()
                                    .gap_3()
                                    .child(section_label("Your Spaces", &rush))
                                    .child(if spaces.is_empty() {
                                        div()
                                            .text_size(TYPE_BODY)
                                            .line_height(px(21.0))
                                            .text_color(rush.text_muted)
                                            .child(empty_copy)
                                            .into_any_element()
                                    } else {
                                        render_card_grid(
                                            spaces
                                                .iter()
                                                .map(|space| {
                                                    self.render_installed_card(
                                                        space,
                                                        developer_mode,
                                                        &rush,
                                                        cx,
                                                    )
                                                })
                                                .collect(),
                                        )
                                    }),
                            )
                            .when(developer_mode && self.query_drawer_open, |el| {
                                el.when_some(selected_space, |el, space| {
                                    el.child(self.render_query_drawer(&space, cx))
                                })
                            })
                            .when(!available.is_empty(), |el| {
                                el.child(
                                    v_flex()
                                        .gap_3()
                                        .child(section_label("More Spaces", &rush))
                                        .child(render_card_grid(
                                            available
                                                .into_iter()
                                                .map(|spec| {
                                                    self.render_catalog_card(spec, &rush, cx)
                                                })
                                                .collect(),
                                        )),
                                )
                            }),
                    ),
            ),
        )
    }
}

/// Three equal columns with a 16px gap (mock `.grid`).
fn render_card_grid(cards: Vec<AnyElement>) -> AnyElement {
    div()
        .w_full()
        .grid()
        .grid_cols(3)
        .gap_4()
        .children(cards)
        .into_any_element()
}

/// Space card shell: `item` fill, `lg` corners, no border or shadow. The header carries the
/// Space's icon (plain, no tile), its name and, when it is off, a plain "Disabled" state; the
/// description sits under it. Callers append the footer.
fn render_space_card(
    id: SharedString,
    space_id: &str,
    description: &str,
    disabled: bool,
    rush: &RushTheme,
) -> gpui::Stateful<gpui::Div> {
    let icon = match space_id {
        "build" => LucideIcon::CodeXml,
        "research" => LucideIcon::Search,
        "office" => LucideIcon::FileText,
        "design" => LucideIcon::Palette,
        _ => LucideIcon::Boxes,
    };

    v_flex()
        .id(id)
        .min_w_0()
        .p_4()
        .gap_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(icon)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(rush.icon),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(TYPE_HEADLINE)
                                .line_height(px(22.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(display_space_name(space_id)),
                        )
                        .when(disabled, |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(TYPE_MICRO)
                                    .line_height(px(16.0))
                                    .text_color(rush.text_subtle)
                                    .child("Disabled"),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text_muted)
                        .child(description.to_owned()),
                ),
        )
}

/// Version as Micro mono `textSubtle`; nothing when the Space reports no version.
fn render_version(version: Option<&str>, rush: &RushTheme) -> AnyElement {
    match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => div()
            .flex_shrink_0()
            .font(mono_font(FontWeight::NORMAL))
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(rush.text_subtle)
            .child(format!("v{v}"))
            .into_any_element(),
        None => div().into_any_element(),
    }
}

/// Inline borderless feedback (DESIGN.md: routine feedback is an inline Alert): status icon and
/// message in the status colour, no tinted box.
fn render_inline_feedback(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    let (fg, icon) = if is_error {
        (rush.danger, IconName::CircleAlert)
    } else {
        (rush.success, IconName::CircleCheck)
    };
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(Icon::new(icon).size_3p5().flex_shrink_0().text_color(fg))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(fg)
                .child(message.to_owned()),
        )
        .into_any_element()
}
