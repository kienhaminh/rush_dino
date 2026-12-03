//! Bot model picker (web `ModelPicker`): one two-column popover — a provider logo rail on the
//! left, the browsed provider's searchable model list on the right — closed by "Manage
//! providers". There is no Auto choice: a bot shows its saved model, or the model it resolves to.

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};

use crate::brand_logos::render_provider_logo;
use crate::models::{
    AgentSetupPatch, DEFAULT_EFFORT, ProviderProfileSummary, effort_label, effort_options,
    saved_effort,
};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_MD, RushTheme, TYPE_EYEBROW,
    TYPE_MICRO, TYPE_SECONDARY, segmented,
};

/// Compact width: the 48px rail plus the list column.
const PICKER_WIDTH: f32 = 340.0;
/// About six model rows before the list scrolls.
const LIST_HEIGHT: f32 = 216.0;

pub struct ModelPicker {
    app_state: Entity<AppState>,
    open: bool,
    /// Provider shown on the right; defaults to the chosen one, then the first.
    browsing: Option<String>,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl ModelPicker {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models…"));
        let search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let state_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        Self {
            app_state,
            open: false,
            browsing: None,
            search,
            _subscriptions: vec![search_sub, state_sub],
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        if open {
            self.browsing = None;
            self.search.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn browse(&mut self, profile_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.browsing = Some(profile_id);
        self.search
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// Saves the pick for the active bot and closes; drops a saved effort the new model
    /// does not offer (web `handleModelChange`).
    fn pick(&mut self, choice: (String, String), window: &mut Window, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        let agent_id = state.active_bot_id.clone().unwrap_or_else(|| "main".to_owned());
        let saved_effort = state
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .and_then(|a| saved_effort(a.effort.as_deref()).map(str::to_owned));
        let (profile_id, model) = &choice;
        let mut patch = AgentSetupPatch::model(&agent_id, profile_id, model);
        if let Some(effort) = &saved_effort {
            let catalog = state.provider_models.get(profile_id).map(Vec::as_slice);
            let (efforts, _) = effort_options(catalog, Some(model), None);
            if catalog.is_some() && !efforts.iter().any(|e| e == effort) {
                patch = patch.clearing_effort();
            }
        }
        self.app_state
            .update(cx, |s, cx| s.update_bot_setup(patch, cx));
        self.set_open(false, window, cx);
    }
}

impl Render for ModelPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let agent_id = state.active_bot_id.clone().unwrap_or_else(|| "main".to_owned());
        let agent = state.agents.iter().find(|a| a.id == agent_id);
        let non_empty = |v: Option<&String>| v.filter(|s| !s.trim().is_empty()).cloned();
        let chosen_model = agent.and_then(|a| {
            non_empty(a.model.as_ref()).or_else(|| non_empty(a.resolved_model.as_ref()))
        });
        let profiles: Vec<ProviderProfileSummary> = state.provider_profiles.clone();
        let chosen_profile = chosen_model.as_ref().and_then(|_| {
            agent
                .and_then(|a| non_empty(a.profile_id.as_ref()))
                .or_else(|| profiles.first().map(|p| p.id.clone()))
        });
        let profile = self
            .browsing
            .as_ref()
            .and_then(|id| profiles.iter().find(|p| &p.id == id))
            .or_else(|| {
                chosen_profile
                    .as_ref()
                    .and_then(|id| profiles.iter().find(|p| &p.id == id))
            })
            .or(profiles.first())
            .cloned();
        let models = profile
            .as_ref()
            .and_then(|p| state.provider_models.get(&p.id))
            .cloned();
        let models_failed = profile
            .as_ref()
            .is_some_and(|p| state.failed_provider_models.contains(&p.id));
        let effort_row = chosen_model.as_ref().and_then(|model| {
            effort_row(
                &self.app_state,
                agent_id.clone(),
                agent,
                chosen_profile.as_deref(),
                model,
                state,
                rush,
            )
        });
        let query = self.search.read(cx).value().trim().to_owned();
        let query_lower = query.to_lowercase();

        // Left rail (mock `.mp-rail`): one logo tab per provider profile on the `item` shell.
        let mut rail = v_flex()
            .flex_shrink_0()
            .w(px(48.0))
            .py_2()
            .items_center()
            .gap_1();
        for (index, p) in profiles.iter().enumerate() {
            let active = profile.as_ref().is_some_and(|cur| cur.id == p.id);
            let id = p.id.clone();
            rail = rail.child(
                rail_tab(("model-picker-provider", index), active, rush)
                    .tooltip({
                        let name = p.name.clone();
                        move |window, cx| Tooltip::new(name.clone()).build(window, cx)
                    })
                    .child(
                        render_provider_logo(&p.provider_kind, 20.0, cx).unwrap_or_else(|| {
                            Icon::new(IconName::Cpu)
                                .size(px(20.0))
                                .text_color(rush.icon)
                                .into_any_element()
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.browse(id.clone(), window, cx)
                    })),
            );
        }

        // Right: search, the browsed provider's name, then the filtered model list.
        let body = profile.map(|profile| {
            let mut list = v_flex().w_full().gap_0p5();
            let mut shown = 0usize;
            for (index, m) in models.iter().flatten().enumerate() {
                let label = m.label();
                if !query_lower.is_empty()
                    && !m.id.to_lowercase().contains(&query_lower)
                    && !label.to_lowercase().contains(&query_lower)
                {
                    continue;
                }
                let checked = chosen_profile.as_deref() == Some(profile.id.as_str())
                    && chosen_model.as_deref() == Some(m.id.as_str());
                let choice = (profile.id.clone(), m.id.clone());
                list = list.child(
                    model_row(("model-picker-model", index), label, m.is_free(), checked, rush)
                        .tooltip({
                            let id = m.id.clone();
                            move |window, cx| Tooltip::new(id.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick(choice.clone(), window, cx)
                        })),
                );
                shown += 1;
            }
            let status = match &models {
                None if models_failed => Some("Unable to load models."),
                None => Some("Loading models…"),
                Some(_) if shown == 0 && !query.is_empty() => Some("No matching model."),
                Some(_) if shown == 0 => Some("No models listed."),
                _ => None,
            };
            v_flex()
                .w_full()
                // Search field (mock `.mp-q`): a `canvas` well with a `hair` edge and no
                // hover or focus outline.
                .child(
                    h_flex()
                        .w_full()
                        .h(px(32.0))
                        .pl(px(10.0))
                        .gap_1p5()
                        .items_center()
                        .rounded(px(10.0))
                        .bg(rush.canvas)
                        .border_1()
                        .border_color(rush.hair)
                        .child(Icon::new(IconName::Search).size(px(14.0)).text_color(rush.icon))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.search).appearance(false).cleanable(true),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .truncate()
                        .px_2()
                        .pt(px(10.0))
                        .pb_1()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(profile.name.clone()),
                )
                .child(
                    div()
                        .id("model-picker-list")
                        .max_h(px(LIST_HEIGHT))
                        .overflow_y_scrollbar()
                        .child(list)
                        .when_some(status, |this, text| {
                            this.child(
                                div()
                                    .p_2()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_muted)
                                    .child(text),
                            )
                        }),
                )
        });

        // Two layers (mock `.mp`): the rail sits on the `item` shell, and search, list, effort
        // and "Manage providers" sit on a `raised` panel inset into it.
        let has_effort = effort_row.is_some();
        h_flex()
            .w(px(PICKER_WIDTH))
            .items_stretch()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .shadow(rush.shadow_float())
            .overflow_hidden()
            .child(rail)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_2()
                    .rounded(px(12.0))
                    .bg(rush.raised)
                    .children(body)
                    .children(effort_row)
                    .child(
                        h_flex()
                            .id("model-picker-manage")
                            .w_full()
                            .h(px(32.0))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .when(!has_effort, |this| {
                                this.mt_1().border_t_1().border_color(rush.hair)
                            })
                            .cursor_pointer()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .hover(|s| s.text_color(rush.text))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.app_state.update(cx, |s, cx| {
                                    s.navigate_settings(SettingsSectionKind::Providers, cx)
                                });
                                this.set_open(false, window, cx);
                            }))
                            .child(Icon::new(IconName::Settings).size(px(14.0)).text_color(rush.icon))
                            .child("Manage providers"),
                    ),
            )
    }
}

/// 32px rail tab holding a 20px provider logo (mock `.mp-pv`); `active` is the browsed
/// provider (`selection`). The saved choice is marked by its model row's check, not here.
fn rail_tab(
    id: impl Into<gpui::ElementId>,
    active: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .when(active, |this| this.bg(rush.selection))
        .when(!active, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection))
}

/// One model in the list: readable name, check when it is the saved choice.
fn model_row(
    id: impl Into<gpui::ElementId>,
    label: String,
    free: bool,
    checked: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .w_full()
        .h(px(36.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rush.text)
        .hover(|s| s.bg(rush.fill))
        .active(|s| s.bg(rush.selection))
        .child(div().min_w_0().truncate().child(label))
        .when(free, |this| this.child(free_tag(rush)))
        .child(div().flex_1())
        .when(checked, |this| {
            this.child(Icon::new(IconName::Check).size(px(16.0)).text_color(rush.text))
        })
}

/// Small green tag beside a model its catalog marks free (11px medium badge, `sm` badge radius).
fn free_tag(rush: RushTheme) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .h(px(18.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(RADIUS_CONTROL_SM)
        .bg(rush.success_surface)
        .text_color(rush.success)
        .text_size(TYPE_EYEBROW)
        .line_height(px(14.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child("Free")
}

/// Reasoning effort for the chosen model, under the model list (mock `.mp-ef`): a label naming
/// the model, then one segment per effort it offers; hidden when it offers none. Saves on pick,
/// like the Setup Effort row.
fn effort_row(
    app_state: &Entity<AppState>,
    agent_id: String,
    agent: Option<&crate::models::AgentSummary>,
    profile_id: Option<&str>,
    model: &str,
    state: &AppState,
    rush: RushTheme,
) -> Option<gpui::AnyElement> {
    let catalog = profile_id.and_then(|id| state.provider_models.get(id));
    let saved = agent
        .and_then(|a| a.effort.clone())
        .filter(|e| !e.trim().is_empty());
    let (efforts, unsupported) =
        effort_options(catalog.map(Vec::as_slice), Some(model), saved.as_deref());
    if unsupported {
        return None;
    }
    let current = saved_effort(saved.as_deref()).unwrap_or(DEFAULT_EFFORT);
    let selected = efforts.iter().position(|e| e == current).unwrap_or(0);
    let options: Vec<(usize, &'static str)> = efforts
        .iter()
        .enumerate()
        .map(|(index, e)| (index, effort_label(e)))
        .collect();
    let model_label = catalog
        .and_then(|models| models.iter().find(|m| m.id == model))
        .map(|m| m.label())
        .unwrap_or_else(|| model.to_owned());
    let app_state = app_state.clone();
    Some(
        v_flex()
            .w_full()
            .gap_1p5()
            .mt_1p5()
            .pt(px(10.0))
            .px_2()
            .pb_2()
            .border_t_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_between()
                    .items_baseline()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Effort"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.text_subtle)
                            .child(format!("for {model_label}")),
                    ),
            )
            .child(
                segmented("model-picker-effort", &options, selected, &rush, move |index, _, cx| {
                    let patch = AgentSetupPatch::effort(&agent_id, &efforts[index]);
                    app_state.update(cx, |s, cx| s.update_bot_setup(patch, cx));
                })
                .fill(true),
            )
            .into_any_element(),
    )
}
