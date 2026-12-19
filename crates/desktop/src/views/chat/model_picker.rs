//! Bot model picker (web `ModelPicker`): one two-column popover — a provider logo rail on the
//! left, the browsed provider's searchable model list on the right — closed by "Manage
//! providers". There is no Auto choice: a bot shows its saved model, or the model it resolves to.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnimationExt as _, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _,
    px, uniform_list,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};

use crate::brand_logos::render_provider_logo;
use crate::models::{
    AgentSetupPatch, AvailableModel, ProviderProfileSummary, effort_label, effort_options,
    saved_effort, selected_effort_index,
};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, EmbeddedField, RADIUS_LG, RADIUS_MD, RushTheme, SmoothDiv,
    SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY, embedded_search, segmented,
};

/// Compact width: the 48px rail plus the list column.
const PICKER_WIDTH: f32 = 340.0;
const PICKER_MAX_HEIGHT: f32 = 384.0;
const MODEL_ROW_HEIGHT: f32 = 36.0;
const MODEL_ROW_GAP: f32 = 2.0;

fn picker_height(has_profile: bool, has_effort: bool) -> f32 {
    if has_profile {
        PICKER_MAX_HEIGHT
    } else {
        16.0 + if has_effort { 112.0 } else { 36.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IndexedModel {
    pub id: String,
    pub label: SharedString,
    pub search_key: String,
    pub is_free: bool,
}

pub(crate) fn build_indexed_models(models: &[AvailableModel]) -> Vec<IndexedModel> {
    models
        .iter()
        .map(|m| {
            let label = m.label();
            let search_key = format!("{}\0{}", m.id.to_lowercase(), label.to_lowercase());
            IndexedModel {
                id: m.id.clone(),
                label: SharedString::from(label),
                search_key,
                is_free: m.is_free(),
            }
        })
        .collect()
}

pub(crate) fn filter_indexed_models(models: &[IndexedModel], query_lower: &str) -> Vec<usize> {
    if query_lower.is_empty() {
        return (0..models.len()).collect();
    }
    models
        .iter()
        .enumerate()
        .filter_map(|(ix, m)| m.search_key.contains(query_lower).then_some(ix))
        .collect()
}

pub struct ModelPicker {
    app_state: Entity<AppState>,
    open: bool,
    open_generation: usize,
    /// Provider shown on the right; defaults to the chosen one, then the first.
    browsing: Option<String>,
    search: Entity<InputState>,
    list_scroll: UniformListScrollHandle,
    cached_catalog_key: Option<(String, usize, usize, u64)>,
    cached_models: Arc<Vec<IndexedModel>>,
    cached_query: String,
    cached_filtered: Arc<Vec<usize>>,
    _subscriptions: Vec<Subscription>,
}

impl ModelPicker {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models…"));
        let search_sub = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.open {
                this.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        let state_sub = cx.observe(&app_state, |this, _, cx| {
            if this.open {
                cx.notify();
            }
        });
        Self {
            app_state,
            open: false,
            open_generation: 0,
            browsing: None,
            search,
            list_scroll: UniformListScrollHandle::new(),
            cached_catalog_key: None,
            cached_models: Arc::new(Vec::new()),
            cached_query: String::new(),
            cached_filtered: Arc::new(Vec::new()),
            _subscriptions: vec![search_sub, state_sub],
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open && !self.open {
            self.open_generation += 1;
        }
        self.open = open;
        if open {
            self.browsing = None;
            self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.search.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn browse(&mut self, profile_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.browsing = Some(profile_id);
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn sync_model_cache(
        &mut self,
        profile_id: &str,
        raw_models: Option<&Vec<AvailableModel>>,
        conn_gen: u64,
        query_lower: &str,
    ) {
        let key = (
            profile_id.to_owned(),
            raw_models.map_or(0, |v| v.as_ptr() as usize),
            raw_models.map_or(0, Vec::len),
            conn_gen,
        );
        let catalog_changed = self.cached_catalog_key.as_ref() != Some(&key);
        if catalog_changed {
            self.cached_catalog_key = Some(key);
            self.cached_models = Arc::new(
                raw_models
                    .map(|list| build_indexed_models(list))
                    .unwrap_or_default(),
            );
        }
        if catalog_changed || self.cached_query != query_lower {
            self.cached_query = query_lower.to_owned();
            self.cached_filtered =
                Arc::new(filter_indexed_models(&self.cached_models, query_lower));
        }
    }

    /// Saves the pick for the active bot and closes; drops a saved effort the new model
    /// does not offer (web `handleModelChange`).
    fn pick(&mut self, choice: (String, String), window: &mut Window, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        let agent_id = state
            .active_bot_id
            .clone()
            .unwrap_or_else(|| "main".to_owned());
        let saved_effort = state
            .agents
            .iter()
            .find(|a| a.matches_id(&agent_id))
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
        let agent_id = state
            .active_bot_id
            .clone()
            .unwrap_or_else(|| "main".to_owned());
        let agent = state.agents.iter().find(|a| a.matches_id(&agent_id));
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
        let conn_gen = state.connection_generation;
        let has_models = profile
            .as_ref()
            .is_some_and(|p| state.provider_models.contains_key(&p.id));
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

        if let Some(p) = &profile {
            let raw_models = state.provider_models.get(&p.id);
            self.sync_model_cache(&p.id, raw_models, conn_gen, &query_lower);
        }

        // Keep the picker height fixed when a provider is active so switching providers or
        // toggling effort never shifts or pushes the popover upward.
        let height = picker_height(profile.is_some(), effort_row.is_some());

        // Left rail (mock `.mp-rail`): one logo tab per provider profile.
        let mut rail = v_flex()
            .id("model-picker-rail")
            .overflow_y_scroll()
            .flex_shrink_0()
            .w(px(48.0))
            .border_r_1()
            .border_color(rush.hair)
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
                                .size(crate::theme::ICON_TILE)
                                .text_color(rush.icon)
                                .into_any_element()
                        }),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.browse(id.clone(), window, cx)),
                    ),
            );
        }

        // Right: search, the browsed provider's name, then the filtered model list.
        let body = profile.map(|profile| {
            let shown = self.cached_filtered.len();
            let list_content = if shown > 0 {
                let indexed_models = Arc::clone(&self.cached_models);
                let filtered_indices = Arc::clone(&self.cached_filtered);
                let profile_id = profile.id.clone();
                let is_chosen_profile = chosen_profile.as_deref() == Some(profile.id.as_str());
                let chosen_model_id = chosen_model.clone();
                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .child(
                        uniform_list(
                            "model-picker-list",
                            shown,
                            cx.processor(move |_this, range: Range<usize>, _window, cx| {
                                range
                                    .map(|vis_ix| {
                                        let model_ix = filtered_indices[vis_ix];
                                        let item = &indexed_models[model_ix];
                                        let checked = is_chosen_profile
                                            && chosen_model_id.as_deref() == Some(item.id.as_str());
                                        let choice = (profile_id.clone(), item.id.clone());
                                        let tooltip_id = item.id.clone();
                                        div().w_full().pb(px(MODEL_ROW_GAP)).child(
                                            model_row(
                                                ("model-picker-model", vis_ix),
                                                item.label.clone(),
                                                item.is_free,
                                                checked,
                                                rush,
                                            )
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tooltip_id.clone()).build(window, cx)
                                            })
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    this.pick(choice.clone(), window, cx)
                                                }),
                                            ),
                                        )
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.list_scroll)
                        .h_full()
                        .w_full(),
                    )
                    .vertical_scrollbar(&self.list_scroll)
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            let status = match (has_models, models_failed) {
                (false, true) => Some("Unable to load models."),
                (false, false) => Some("Loading models…"),
                (true, _) if shown == 0 && !query.is_empty() => Some("No matching model."),
                (true, _) if shown == 0 => Some("No models listed."),
                _ => None,
            };
            v_flex()
                .w_full()
                .flex_1()
                .min_h_0()
                .child(EmbeddedField::new(
                    embedded_search(&self.search, &rush)
                        .bg(rush.canvas)
                        .border_color(rush.hair),
                    self.search.clone(),
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .truncate()
                        .px_2()
                        .pt(px(10.0))
                        .pb_1()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(profile.name.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .child(list_content)
                        .when_some(status, |this, text| {
                            this.child(
                                div()
                                    .p_2()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_muted)
                                    .child(text),
                            )
                        }),
                )
        });

        let has_effort = effort_row.is_some();
        let panel = h_flex()
            .w(px(PICKER_WIDTH))
            .h(px(height))
            .flex_shrink_0()
            .items_stretch()
            .rounded(RADIUS_LG)
            .bg(rush.raised)
            .shadow(rush.shadow_float())
            .overflow_hidden()
            .child(rail)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_2()
                    .justify_end()
                    .children(body)
                    .children(effort_row)
                    .child(
                        h_flex()
                            .id("model-picker-manage")
                            .flex_shrink_0()
                            .w_full()
                            .h(px(32.0))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .when(!has_effort, |this| {
                                this.mt_1().border_t_1().border_color(rush.hair)
                            })
                            .cursor_pointer()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .smooth()
                            .hover_text(rush.text)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.app_state.update(cx, |s, cx| {
                                    s.navigate_settings(SettingsSectionKind::Providers, cx)
                                });
                                this.set_open(false, window, cx);
                            }))
                            .child(
                                Icon::new(IconName::Settings)
                                    .size(crate::theme::ICON_MD)
                                    .text_color(rush.icon),
                            )
                            .child("Manage providers"),
                    ),
            );

        if !crate::theme::motion_allowed(cx) {
            return panel.into_any_element();
        }
        panel
            .with_animation(
                ("model-picker-enter", self.open_generation),
                crate::theme::popover_entrance(),
                |panel, t| {
                    panel
                        .relative()
                        .top(crate::theme::POPOVER_TRAVEL * (1.0 - t))
                        .opacity(t)
                },
            )
            .into_any_element()
    }
}

/// 32px rail tab holding a 20px provider logo (mock `.mp-pv`); `active` is the browsed
/// provider (`selection`). The saved choice is marked by its model row's check, not here.
fn rail_tab(id: impl Into<gpui::ElementId>, active: bool, rush: RushTheme) -> SmoothDiv {
    div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .bg(if active {
            rush.selection
        } else {
            gpui::transparent_black()
        })
        .smooth()
        .transition_bg()
        .when(!active, |this| this.hover_bg(rush.fill))
        .active_bg(rush.selection)
}

/// One model in the list: readable name, check when it is the saved choice.
fn model_row(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    free: bool,
    checked: bool,
    rush: RushTheme,
) -> SmoothDiv {
    h_flex()
        .rounded(crate::theme::RADIUS_SM)
        .id(id)
        .w_full()
        .h(px(MODEL_ROW_HEIGHT))
        .px_2()
        .gap_2()
        .items_center()
        .cursor_pointer()
        .type_size(TYPE_SECONDARY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rush.text)
        .smooth()
        .hover_bg(rush.fill)
        .active_bg(rush.selection)
        .child(div().min_w_0().truncate().child(label))
        .when(free, |this| this.child(free_tag(rush)))
        .child(div().flex_1())
        .when(checked, |this| {
            this.child(
                Icon::new(IconName::Check)
                    .size(crate::theme::ICON_LG)
                    .text_color(rush.text),
            )
        })
}

/// The green tag beside a model its catalog marks free.
fn free_tag(rush: RushTheme) -> impl IntoElement {
    crate::theme::tag("Free", crate::theme::TagTone::Success, &rush)
}

/// Reasoning effort for the chosen model, under the model list (mock `.mp-ef`): a label naming
/// the model, then one segment per effort it offers; hidden when it offers none. Saves on pick.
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
    let selected = selected_effort_index(&efforts, saved.as_deref());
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
            .flex_shrink_0()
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
                            .type_size(TYPE_SECONDARY)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Effort"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(format!("for {model_label}")),
                    ),
            )
            .child(
                segmented(
                    "model-picker-effort",
                    &options,
                    selected,
                    &rush,
                    move |index, _, cx| {
                        let patch = AgentSetupPatch::effort(&agent_id, &efforts[index]);
                        app_state.update(cx, |s, cx| s.update_bot_setup(patch, cx));
                    },
                )
                .fill(true),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_model_cache_builds_lowercase_keys_and_filters_accurately() {
        let models = vec![
            AvailableModel {
                id: "anthropic/claude-opus-4-6".to_owned(),
                name: Some("Anthropic: Claude Opus 4.6".to_owned()),
                reasoning_efforts: None,
                is_free: Some(false),
            },
            AvailableModel {
                id: "deepseek/deepseek-chat:free".to_owned(),
                name: None,
                reasoning_efforts: None,
                is_free: Some(true),
            },
        ];

        let indexed = build_indexed_models(&models);
        assert_eq!(indexed.len(), 2);
        assert_eq!(indexed[0].label.as_ref(), "Claude Opus 4.6");
        assert_eq!(indexed[1].label.as_ref(), "DeepSeek Chat");
        assert!(indexed[1].is_free);

        assert_eq!(filter_indexed_models(&indexed, ""), vec![0, 1]);
        assert_eq!(filter_indexed_models(&indexed, "opus"), vec![0]);
        assert_eq!(filter_indexed_models(&indexed, "anthropic/"), vec![0]);
        assert_eq!(filter_indexed_models(&indexed, "deepseek"), vec![1]);
        assert!(filter_indexed_models(&indexed, "nonexistent").is_empty());
    }

    #[test]
    fn picker_height_stays_fixed_across_provider_catalogs() {
        assert_eq!(picker_height(true, false), 384.0);
        assert_eq!(picker_height(true, true), 384.0);
        assert_eq!(picker_height(false, false), 52.0);
    }
}
