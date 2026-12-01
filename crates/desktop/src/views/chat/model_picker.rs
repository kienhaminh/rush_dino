//! Bot model picker (web `ModelPicker`): one two-column popover — Auto and a provider logo
//! rail on the left, the browsed provider's searchable model list on the right — closed by
//! "Manage providers".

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
use gpui_kit_assets::IconName as KitIcon;

use crate::brand_logos::render_provider_logo;
use crate::models::{AgentSetupPatch, ProviderProfileSummary, effort_options};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    field_control,
};

const PICKER_WIDTH: f32 = 416.0;
const LIST_HEIGHT: f32 = 320.0;

pub struct ModelPicker {
    app_state: Entity<AppState>,
    open: bool,
    /// Provider shown on the right; defaults to the chosen one, then the first.
    browsing: Option<String>,
    search: Entity<InputState>,
    _search_sub: Subscription,
}

impl ModelPicker {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models…"));
        let _search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            app_state,
            open: false,
            browsing: None,
            search,
            _search_sub,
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
    fn pick(&mut self, choice: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        let agent_id = state.active_bot_id.clone().unwrap_or_else(|| "main".to_owned());
        let saved_effort = state
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .and_then(|a| a.effort.clone())
            .filter(|e| !e.is_empty());
        let mut patch = AgentSetupPatch::model(
            &agent_id,
            choice.as_ref().map(|(p, m)| (p.as_str(), m.as_str())),
        );
        if let (Some((profile_id, model)), Some(effort)) = (&choice, &saved_effort) {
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
        let chosen_model = agent.and_then(|a| non_empty(a.model.as_ref()));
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
        let query = self.search.read(cx).value().trim().to_owned();
        let query_lower = query.to_lowercase();

        // Left rail: Auto, then one logo tab per provider profile.
        let auto_selected = chosen_model.is_none();
        let mut rail = v_flex().flex_shrink_0().items_center().gap_1().child(
            rail_tab("model-picker-auto", auto_selected, false, rush)
                .child(Icon::new(KitIcon::Sparkles).size(px(16.0)).text_color(rush.icon))
                .on_click(cx.listener(|this, _, window, cx| this.pick(None, window, cx))),
        );
        if !profiles.is_empty() {
            rail = rail.child(div().w(px(20.0)).h(px(1.0)).my_0p5().bg(rush.hair));
        }
        for (index, p) in profiles.iter().enumerate() {
            let active = profile.as_ref().is_some_and(|cur| cur.id == p.id);
            let current = chosen_profile.as_deref() == Some(p.id.as_str());
            let id = p.id.clone();
            rail = rail.child(
                rail_tab(("model-picker-provider", index), current, active, rush)
                    .tooltip({
                        let name = p.name.clone();
                        move |window, cx| Tooltip::new(name.clone()).build(window, cx)
                    })
                    .child(
                        render_provider_logo(&p.provider_kind, 16.0, cx).unwrap_or_else(|| {
                            Icon::new(IconName::Cpu)
                                .size(px(16.0))
                                .text_color(rush.icon)
                                .into_any_element()
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.browse(id.clone(), window, cx)
                    })),
            );
        }

        // Right: provider name, search, then the filtered model list.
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
                    model_row(("model-picker-model", index), label, checked, rush)
                        .tooltip({
                            let id = m.id.clone();
                            move |window, cx| Tooltip::new(id.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick(Some(choice.clone()), window, cx)
                        })),
                );
                shown += 1;
            }
            let status = match &models {
                None => Some("Loading models…"),
                Some(_) if shown == 0 && !query.is_empty() => Some("No matching model."),
                Some(_) if shown == 0 => Some("No models listed."),
                _ => None,
            };
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .pb_1()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text_muted)
                        .child(profile.name.clone()),
                )
                .child(field_control(Input::new(&self.search)).cleanable(true))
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

        v_flex()
            .w(px(PICKER_WIDTH))
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Choose model"),
                    )
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.text_muted)
                            .child(
                                "Applies to the next turn. Auto uses the harness default model \
                                 and connection.",
                            ),
                    ),
            )
            .child(h_flex().items_start().gap_3().child(rail).children(body))
            .child(div().w_full().h(px(1.0)).bg(rush.hair))
            .child(
                div()
                    .id("model-picker-manage")
                    .cursor_pointer()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text_muted)
                    .underline()
                    .hover(|s| s.text_color(rush.text))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.app_state.update(cx, |s, cx| {
                            s.navigate_settings(SettingsSectionKind::Providers, cx)
                        });
                        this.set_open(false, window, cx);
                    }))
                    .child("Manage providers"),
            )
    }
}

/// 36px rail tab; `active` is the browsed provider (`selection`), `current` adds the check
/// mark of the saved choice.
fn rail_tab(
    id: impl Into<gpui::ElementId>,
    current: bool,
    active: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .size(px(36.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .when(active, |this| this.bg(rush.selection))
        .when(!active, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection))
        .when(current, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(-2.0))
                    .right(px(-2.0))
                    .child(Icon::new(IconName::Check).size(px(12.0)).text_color(rush.text)),
            )
        })
}

/// One model in the list: readable name, check when it is the saved choice.
fn model_row(
    id: impl Into<gpui::ElementId>,
    label: String,
    checked: bool,
    rush: RushTheme,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .w_full()
        .h(px(32.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .hover(|s| s.bg(rush.fill))
        .active(|s| s.bg(rush.selection))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(checked, |this| {
            this.child(Icon::new(IconName::Check).size(px(14.0)).text_color(rush.text))
        })
}
