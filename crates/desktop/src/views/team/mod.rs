pub mod helpers;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as LucideIcon;

use crate::fonts::{MONO_FONT_FAMILY, mono_font};
use crate::models::AgentSummary;
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_EYEBROW,
    TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
};
use helpers::{
    BotFormValues, BotStatusKind, EFFORT_OPTIONS, agent_status_kind, bot_initials,
    build_persist_request, build_space_options, can_delete_agent, display_bot_name,
    format_bot_model_meta, slugify_bot_id, sort_agents, space_badge_for_agent, validate_bot_form,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct PickerOption {
    value: String,
    title: SharedString,
}

impl PickerOption {
    fn new(value: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
        }
    }
}

impl SelectItem for PickerOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

pub struct TeamView {
    app_state: Entity<AppState>,
    selected_agent_id: Option<String>,
    editor_open: bool,
    editing_agent_id: Option<String>,
    confirming_delete_id: Option<String>,
    saving: bool,
    deleting: bool,
    feedback_error: Option<String>,
    feedback_notice: Option<String>,

    name_input: Entity<InputState>,
    display_name_input: Entity<InputState>,
    description_input: Entity<InputState>,
    model_input: Entity<InputState>,
    effort_select: Entity<SelectState<Vec<PickerOption>>>,
    space_select: Entity<SelectState<Vec<PickerOption>>>,
    is_space_lead: bool,
    prompt_input: Entity<TextareaState>,

    _subscriptions: Vec<Subscription>,
}

impl TeamView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("researcher"));
        let display_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Research Analyst"));
        let description_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Short summary of what this bot helps with")
        });
        let model_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Connected provider's default model"));

        let effort_items: Vec<PickerOption> = EFFORT_OPTIONS
            .iter()
            .map(|(val, label)| PickerOption::new(*val, *label))
            .collect();
        let effort_select =
            cx.new(|cx| SelectState::new(effort_items, Some(IndexPath::new(0)), window, cx));

        let space_items = vec![PickerOption::new("", "None")];
        let space_select =
            cx.new(|cx| SelectState::new(space_items, Some(IndexPath::new(0)), window, cx));

        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(6)
                .placeholder("System instructions for this bot (optional)")
        });

        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let agents = &state.read(cx).agents;
            this.reconcile_selection(agents);
            cx.notify();
        });

        let space_sub = cx.subscribe(&space_select, |this, _, event, cx| {
            let SelectEvent::Confirm(selected) = event;
            let is_empty = selected.as_deref().unwrap_or("").trim().is_empty();
            if is_empty {
                this.is_space_lead = false;
            }
            cx.notify();
        });

        let mut view = Self {
            app_state: app_state.clone(),
            selected_agent_id: None,
            editor_open: false,
            editing_agent_id: None,
            confirming_delete_id: None,
            saving: false,
            deleting: false,
            feedback_error: None,
            feedback_notice: None,
            name_input,
            display_name_input,
            description_input,
            model_input,
            effort_select,
            space_select,
            is_space_lead: false,
            prompt_input,
            _subscriptions: vec![state_sub, space_sub],
        };

        let agents = app_state.read(cx).agents.clone();
        view.reconcile_selection(&agents);
        view
    }

    fn reconcile_selection(&mut self, agents: &[AgentSummary]) {
        let sorted = sort_agents(agents);
        let still_exists = self
            .selected_agent_id
            .as_deref()
            .is_some_and(|id| sorted.iter().any(|a| a.id == id));
        if !still_exists {
            self.selected_agent_id = sorted.first().map(|a| a.id.clone());
            self.confirming_delete_id = None;
        }
    }

    fn selected_agent<'a>(&self, agents: &'a [AgentSummary]) -> Option<&'a AgentSummary> {
        let id = self.selected_agent_id.as_deref()?;
        agents.iter().find(|a| a.id == id)
    }

    fn open_create_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_open = true;
        self.editing_agent_id = None;
        self.confirming_delete_id = None;
        self.feedback_error = None;
        self.feedback_notice = None;
        self.is_space_lead = false;

        self.name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.display_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.description_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.model_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.prompt_input
            .update(cx, |s, cx| s.set_value("", window, cx));

        self.effort_select.update(cx, |s, cx| {
            s.set_selected_value(&String::new(), window, cx);
        });
        self.sync_space_options(None, window, cx);
        cx.notify();
    }

    fn open_edit_form(&mut self, agent: &AgentSummary, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_open = true;
        self.editing_agent_id = Some(agent.id.clone());
        self.confirming_delete_id = None;
        self.feedback_error = None;
        self.feedback_notice = None;
        self.is_space_lead = agent.space_lead && agent.space_id.is_some();

        self.name_input
            .update(cx, |s, cx| s.set_value(agent.id.clone(), window, cx));
        self.display_name_input
            .update(cx, |s, cx| s.set_value(agent.name.clone(), window, cx));
        self.description_input
            .update(cx, |s, cx| s.set_value(agent.description.clone(), window, cx));
        self.model_input.update(cx, |s, cx| {
            s.set_value(agent.model.clone().unwrap_or_default(), window, cx);
        });
        self.prompt_input.update(cx, |s, cx| {
            s.set_value(agent.system_prompt.clone(), window, cx);
        });

        let effort_val = agent
            .effort
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        self.effort_select.update(cx, |s, cx| {
            s.set_selected_value(&effort_val, window, cx);
        });
        self.sync_space_options(agent.space_id.as_deref(), window, cx);
        cx.notify();
    }

    fn sync_space_options(
        &mut self,
        current_space_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spaces = self.app_state.read(cx).spaces.clone();
        let items: Vec<PickerOption> = build_space_options(&spaces, current_space_id)
            .into_iter()
            .map(|(val, label)| PickerOption::new(val, label))
            .collect();
        let selected = current_space_id.unwrap_or("").to_owned();
        self.space_select.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            s.set_selected_value(&selected, window, cx);
        });
    }

    fn collect_form_values(&self, cx: &App) -> BotFormValues {
        let name = self.name_input.read(cx).value().to_string();
        let display_name = self.display_name_input.read(cx).value().to_string();
        let description = self.description_input.read(cx).value().to_string();
        let model = self.model_input.read(cx).value().to_string();
        let effort = self
            .effort_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let space_id = self
            .space_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let system_prompt = self.prompt_input.read(cx).value().to_string();

        BotFormValues {
            editing_id: self.editing_agent_id.clone(),
            name,
            display_name,
            description,
            model,
            effort,
            system_prompt,
            space_id,
            is_space_lead: self.is_space_lead,
        }
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.deleting {
            return;
        }
        let values = self.collect_form_values(cx);
        let state = self.app_state.read(cx);
        if let Err(err) = validate_bot_form(&values, &state.agents) {
            self.feedback_error = Some(err);
            cx.notify();
            return;
        }
        let Some(api) = state.api.clone() else {
            self.feedback_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let existing = values
            .editing_id
            .as_deref()
            .and_then(|id| state.agents.iter().find(|a| a.id == id))
            .cloned();
        let request = build_persist_request(&values, existing.as_ref());
        let runtime = state.runtime().clone();
        let is_editing = values.editing_id.is_some();

        self.saving = true;
        self.feedback_error = None;
        self.feedback_notice = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.persist_agent(&request).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.saving = false;
                    match result {
                        Ok(saved) => {
                            let id = saved.id.clone();
                            let name = saved.name.clone();
                            view.selected_agent_id = Some(id);
                            view.editor_open = false;
                            view.editing_agent_id = None;
                            view.feedback_error = None;
                            view.feedback_notice = Some(if is_editing {
                                format!("Saved changes to {name}.")
                            } else {
                                format!("Created bot {name}.")
                            });
                            view.app_state.update(cx, |s, cx| s.refresh_agents(cx));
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

    fn delete_selected_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.saving || self.deleting || agent_id == "main" {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            self.feedback_error = Some("Server is not connected yet.".to_owned());
            cx.notify();
            return;
        };
        let runtime = state.runtime().clone();

        self.deleting = true;
        self.feedback_error = None;
        self.feedback_notice = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.delete_agent(&agent_id).await);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.deleting = false;
                    view.confirming_delete_id = None;
                    match result {
                        Ok(resp) => {
                            view.feedback_error = None;
                            view.feedback_notice = Some(format!("Deleted bot `{}`.", resp.id));
                            if view.selected_agent_id.as_deref() == Some(resp.id.as_str()) {
                                view.selected_agent_id = None;
                            }
                            view.app_state.update(cx, |s, cx| {
                                if s.active_bot_id.as_deref() == Some(resp.id.as_str()) {
                                    s.select_bot(Some("main".to_owned()), cx);
                                }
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

    fn chat_with_bot(&mut self, agent_id: String, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| {
            s.select_bot(Some(agent_id), cx);
            s.navigate(NavSection::Chat, cx);
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.feedback_error = None;
        self.app_state.update(cx, |s, cx| {
            s.refresh_agents(cx);
            s.refresh_spaces(cx);
        });
    }

    fn render_sidebar(&self, agents: &[AgentSummary], cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let sorted = sort_agents(agents);
        let count_label = if sorted.len() == 1 {
            "1 bot".to_owned()
        } else {
            format!("{} bots", sorted.len())
        };
        let new_button_is_primary = !self.editor_open && self.selected_agent(agents).is_none();

        let new_btn = Button::new("team-new-bot")
            .small()
            .icon(Icon::new(LucideIcon::Plus).size_3p5())
            .label("New Bot")
            .disabled(self.saving || self.deleting)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_create_form(window, cx);
            }));
        let new_btn = if new_button_is_primary {
            new_btn.primary()
        } else {
            new_btn.secondary()
        };

        v_flex()
            .w(px(300.0))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(TYPE_TITLE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child("Team"),
                            )
                            .child(
                                div()
                                    .font(mono_font(FontWeight::NORMAL))
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(count_label),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("team-sidebar-refresh")
                                    .ghost()
                                    .small()
                                    .icon(Icon::new(LucideIcon::RefreshCw).size_3p5())
                                    .tooltip("Refresh bots")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh(cx);
                                    })),
                            )
                            .child(new_btn),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .p_2()
                            .gap_1()
                            .when(sorted.is_empty(), |this| {
                                this.child(
                                    div()
                                        .px_3()
                                        .py_6()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child("No bots loaded yet."),
                                )
                            })
                            .children(sorted.into_iter().map(|agent| {
                                self.render_agent_row(agent, &rush, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_agent_row(
        &self,
        agent: &AgentSummary,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_selected =
            !self.editor_open && self.selected_agent_id.as_deref() == Some(agent.id.as_str());
        let is_main = agent.id == "main";
        let status_kind = agent_status_kind(agent);
        let dot_color = status_dot_color(status_kind, rush);
        let model_meta = format_bot_model_meta(agent);
        let space_badge = space_badge_for_agent(agent);
        let is_paused = agent.health.is_paused();
        let agent_id = agent.id.clone();

        h_flex()
            .id(SharedString::from(format!("team-row-{}", agent.id)))
            .w_full()
            .items_start()
            .gap_2p5()
            .px_3()
            .py_2p5()
            .rounded(RADIUS_MD)
            .cursor_pointer()
            .bg(if is_selected {
                rush.selection
            } else {
                gpui::transparent_black()
            })
            .hover(|s| {
                s.bg(if is_selected {
                    rush.selection
                } else {
                    rush.fill
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_agent_id = Some(agent_id.clone());
                this.editor_open = false;
                this.editing_agent_id = None;
                this.confirming_delete_id = None;
                this.feedback_error = None;
                cx.notify();
            }))
            .child(
                div()
                    .mt(px(6.0))
                    .size(px(8.0))
                    .flex_shrink_0()
                    .rounded(RADIUS_PILL)
                    .bg(dot_color),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TYPE_BODY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(display_bot_name(agent).to_owned()),
                            )
                            .when(is_main, |this| {
                                this.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(RADIUS_PILL)
                                        .bg(rush.fill)
                                        .text_size(TYPE_EYEBROW)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rush.text_muted)
                                        .child("MAIN"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .font(mono_font(FontWeight::NORMAL))
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(model_meta),
                    )
                    .when(space_badge.is_some() || is_paused, |this| {
                        this.child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .when_some(space_badge, |row, badge| {
                                    row.child(render_space_pill(&badge.label, badge.is_lead, rush))
                                })
                                .when(is_paused, |row| {
                                    row.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(RADIUS_PILL)
                                            .bg(rush.attention_surface)
                                            .text_size(TYPE_EYEBROW)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rush.attention)
                                            .child("Paused"),
                                    )
                                }),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_detail_pane(&self, agents: &[AgentSummary], cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();

        if self.editor_open {
            return self.render_editor(&rush, cx);
        }

        let Some(agent) = self.selected_agent(agents) else {
            return v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .p_6()
                .gap_2()
                .child(
                    Icon::new(LucideIcon::Bot)
                        .size_6()
                        .text_color(rush.icon),
                )
                .child(
                    div()
                        .text_size(TYPE_HEADLINE)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child("Select a teammate"),
                )
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child("Choose a bot on the left or create a new peer bot."),
                )
                .into_any_element();
        };

        let is_main = agent.id == "main";
        let deletable = can_delete_agent(agent);
        let confirming_delete = self.confirming_delete_id.as_deref() == Some(agent.id.as_str());
        let status_kind = agent_status_kind(agent);
        let dot_color = status_dot_color(status_kind, &rush);
        let space_badge = space_badge_for_agent(agent);
        let model_display = agent
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                agent
                    .resolved_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|m| match agent.model_source.as_deref() {
                        Some(src) => format!("{m} ({src})"),
                        None => m.to_owned(),
                    })
            })
            .unwrap_or_else(|| "Default".to_owned());
        let effort_display = agent
            .effort
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Default")
            .to_owned();

        let id_for_chat = agent.id.clone();
        let agent_for_edit = agent.clone();
        let id_for_delete = agent.id.clone();
        let id_for_confirm = agent.id.clone();

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(820.0))
                    .p_6()
                    .gap_5()
                    .when_some(self.feedback_error.as_ref(), |this, err| {
                        this.child(render_inline_banner(err, true, &rush))
                    })
                    .when_some(self.feedback_notice.as_ref(), |this, msg| {
                        this.child(render_inline_banner(msg, false, &rush))
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .justify_between()
                            .gap_4()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .gap_3p5()
                                    .child(
                                        div()
                                            .size(px(44.0))
                                            .flex_shrink_0()
                                            .rounded(RADIUS_LG)
                                            .bg(if is_main {
                                                rush.accent_surface
                                            } else {
                                                rush.item
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(TYPE_HEADLINE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_main {
                                                rush.accent_text
                                            } else {
                                                rush.text
                                            })
                                            .child(bot_initials(agent)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_size(TYPE_TITLE)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rush.text)
                                                            .child(display_bot_name(agent).to_owned()),
                                                    )
                                                    .when_some(space_badge, |row, badge| {
                                                        row.child(render_space_pill(
                                                            &badge.label,
                                                            badge.is_lead,
                                                            &rush,
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_2p5()
                                                    .child(
                                                        div()
                                                            .font(mono_font(FontWeight::NORMAL))
                                                            .text_size(TYPE_MICRO)
                                                            .text_color(rush.text_subtle)
                                                            .child(format!("@{}", agent.id)),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .child(
                                                                div()
                                                                    .size(px(7.0))
                                                                    .rounded(RADIUS_PILL)
                                                                    .bg(dot_color),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(TYPE_MICRO)
                                                                    .text_color(rush.text_muted)
                                                                    .child(status_kind.label()),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("team-chat-with-bot")
                                            .primary()
                                            .small()
                                            .icon(Icon::new(LucideIcon::MessageSquare).size_3p5())
                                            .label("Chat with Bot")
                                            .disabled(self.deleting)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.chat_with_bot(id_for_chat.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("team-edit-bot")
                                            .secondary()
                                            .small()
                                            .icon(Icon::new(LucideIcon::Pencil).size_3p5())
                                            .label("Edit")
                                            .disabled(self.deleting)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_edit_form(&agent_for_edit, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("team-detail-refresh")
                                            .ghost()
                                            .small()
                                            .icon(Icon::new(LucideIcon::RefreshCw).size_3p5())
                                            .tooltip("Refresh")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh(cx);
                                            })),
                                    )
                                    .when(deletable && !confirming_delete, |this| {
                                        this.child(
                                            Button::new("team-delete-bot")
                                                .danger()
                                                .small()
                                                .icon(Icon::new(LucideIcon::Trash).size_3p5())
                                                .label("Delete")
                                                .disabled(self.deleting)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.confirming_delete_id =
                                                        Some(id_for_delete.clone());
                                                    this.feedback_error = None;
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .when(deletable && confirming_delete, |this| {
                        this.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_4()
                                .py_3()
                                .rounded(RADIUS_LG)
                                .bg(rush.danger_surface)
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.danger)
                                        .child(format!(
                                            "Delete `{}`? Its bot definition and workspace folder will be removed permanently.",
                                            agent.name
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Button::new("team-cancel-delete")
                                                .ghost()
                                                .small()
                                                .label("Cancel")
                                                .disabled(self.deleting)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.confirming_delete_id = None;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("team-confirm-delete")
                                                .danger()
                                                .small()
                                                .label(if self.deleting {
                                                    "Deleting…"
                                                } else {
                                                    "Confirm Delete"
                                                })
                                                .disabled(self.deleting)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_selected_agent(
                                                        id_for_confirm.clone(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .p_4()
                            .gap_3()
                            .rounded(RADIUS_LG)
                            .bg(rush.item)
                            .child(
                                div()
                                    .text_size(TYPE_BODY)
                                    .text_color(if agent.description.trim().is_empty() {
                                        rush.text_muted
                                    } else {
                                        rush.text
                                    })
                                    .child(if agent.description.trim().is_empty() {
                                        "No description configured.".to_owned()
                                    } else {
                                        agent.description.clone()
                                    }),
                            )
                            .child(div().w_full().h(px(1.0)).bg(rush.hair))
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(render_kv_row("Bot ID", agent.id.clone(), true, &rush))
                                    .child(render_kv_row("Model", model_display, true, &rush))
                                    .child(render_kv_row("Effort", effort_display, true, &rush))
                                    .child(render_space_kv_row(agent, &rush))
                                    .when_some(agent.space_owner.as_ref(), |this, owner| {
                                        this.child(render_kv_row(
                                            "Space Owner",
                                            format!("{owner} (managed by Space)"),
                                            true,
                                            &rush,
                                        ))
                                    })
                                    .when(agent.health.is_paused(), |this| {
                                        this.child(render_kv_row(
                                            "Paused",
                                            agent
                                                .health
                                                .paused_reason
                                                .clone()
                                                .unwrap_or_else(|| "Auto-paused".to_owned()),
                                            false,
                                            &rush,
                                        ))
                                    })
                                    .when(!agent.workspace.trim().is_empty(), |this| {
                                        this.child(render_kv_row(
                                            "Workspace",
                                            agent.workspace.clone(),
                                            true,
                                            &rush,
                                        ))
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .p_4()
                            .gap_2p5()
                            .rounded(RADIUS_LG)
                            .bg(rush.item)
                            .child(
                                div()
                                    .text_size(TYPE_BODY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child("System Prompt"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .p_3()
                                    .rounded(RADIUS_MD)
                                    .bg(rush.sunken)
                                    .font(mono_font(FontWeight::NORMAL))
                                    .text_size(TYPE_MICRO)
                                    .text_color(if agent.system_prompt.trim().is_empty() {
                                        rush.text_subtle
                                    } else {
                                        rush.text
                                    })
                                    .child(if agent.system_prompt.trim().is_empty() {
                                        "No custom system prompt configured.".to_owned()
                                    } else {
                                        agent.system_prompt.clone()
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_editor(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let is_editing = self.editing_agent_id.is_some();
        let is_main = self.editing_agent_id.as_deref() == Some("main");
        let name_preview = if !is_editing {
            let raw = self.name_input.read(cx).value();
            let slug = slugify_bot_id(raw.as_ref());
            if slug.is_empty() {
                "Stable ID is generated automatically from name.".to_owned()
            } else {
                format!("ID: {slug}")
            }
        } else {
            format!(
                "Editing bot `{}`",
                self.editing_agent_id.as_deref().unwrap_or("")
            )
        };
        let has_space = !self
            .space_select
            .read(cx)
            .selected_value()
            .map(String::as_str)
            .unwrap_or("")
            .trim()
            .is_empty();

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(760.0))
                    .p_6()
                    .gap_4()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(TYPE_TITLE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(if is_editing {
                                                "Edit Bot"
                                            } else {
                                                "New Bot"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .font(mono_font(FontWeight::NORMAL))
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child(name_preview),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("team-editor-cancel")
                                            .ghost()
                                            .small()
                                            .label("Cancel")
                                            .disabled(self.saving)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.editor_open = false;
                                                this.editing_agent_id = None;
                                                this.feedback_error = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("team-editor-save")
                                            .primary()
                                            .small()
                                            .label(if self.saving {
                                                "Saving…"
                                            } else if is_editing {
                                                "Save Changes"
                                            } else {
                                                "Create Bot"
                                            })
                                            .disabled(self.saving)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit_form(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.feedback_error.as_ref(), |this, err| {
                        this.child(render_inline_banner(err, true, rush))
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .p_4()
                            .gap_3p5()
                            .rounded(RADIUS_LG)
                            .bg(rush.item)
                            .child(render_field(
                                "Name (ID)",
                                Input::new(&self.name_input)
                                    .small()
                                    .disabled(is_editing || self.saving),
                                rush,
                            ))
                            .child(render_field(
                                "Display Name",
                                Input::new(&self.display_name_input)
                                    .small()
                                    .disabled(self.saving),
                                rush,
                            ))
                            .child(render_field(
                                "Description",
                                Input::new(&self.description_input)
                                    .small()
                                    .disabled(self.saving),
                                rush,
                            ))
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_3()
                                    .child(div().flex_1().child(render_field(
                                        "Model (optional)",
                                        Input::new(&self.model_input)
                                            .small()
                                            .disabled(is_main || self.saving),
                                        rush,
                                    )))
                                    .child(div().w(px(200.0)).child(render_field(
                                        "Reasoning Effort",
                                        Select::new(&self.effort_select)
                                            .small()
                                            .disabled(self.saving),
                                        rush,
                                    ))),
                            )
                            .when(!is_main, |this| {
                                this.child(
                                    h_flex()
                                        .w_full()
                                        .items_end()
                                        .gap_4()
                                        .child(div().flex_1().child(render_field(
                                            "Space (optional)",
                                            Select::new(&self.space_select)
                                                .small()
                                                .disabled(self.saving),
                                            rush,
                                        )))
                                        .child(
                                            h_flex()
                                                .h(px(28.0))
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    Switch::new("team-editor-space-lead")
                                                        .small()
                                                        .checked(has_space && self.is_space_lead)
                                                        .color(rush.accent)
                                                        .disabled(!has_space || self.saving)
                                                        .on_change(cx.listener(
                                                            |this, checked, _, cx| {
                                                                this.is_space_lead = *checked;
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(TYPE_SECONDARY)
                                                        .text_color(if has_space {
                                                            rush.text
                                                        } else {
                                                            rush.text_subtle
                                                        })
                                                        .child("Space Lead"),
                                                ),
                                        ),
                                )
                            })
                            .child(render_field(
                                "System Prompt",
                                div()
                                    .w_full()
                                    .font_family(MONO_FONT_FAMILY)
                                    .child(
                                        Textarea::new(&self.prompt_input)
                                            .h(px(170.0))
                                            .disabled(self.saving),
                                    ),
                                rush,
                            )),
                    ),
            )
            .into_any_element()
    }
}

impl Render for TeamView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let agents = self.app_state.read(cx).agents.clone();

        h_flex()
            .size_full()
            .bg(rush.canvas)
            .child(self.render_sidebar(&agents, cx))
            .child(self.render_detail_pane(&agents, cx))
    }
}

fn status_dot_color(kind: BotStatusKind, rush: &RushTheme) -> gpui::Hsla {
    match kind {
        BotStatusKind::Running => rush.accent,
        BotStatusKind::Waiting | BotStatusKind::Paused => rush.attention_fill,
        BotStatusKind::Done => rush.success_fill,
        BotStatusKind::Failed => rush.danger,
        BotStatusKind::Idle => rush.icon,
    }
}

fn render_space_pill(label: &str, is_lead: bool, rush: &RushTheme) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded(RADIUS_PILL)
        .bg(if is_lead {
            rush.accent_surface
        } else {
            rush.fill
        })
        .text_size(TYPE_EYEBROW)
        .font_weight(FontWeight::MEDIUM)
        .text_color(if is_lead {
            rush.accent_text
        } else {
            rush.text_muted
        })
        .child(label.to_owned())
        .into_any_element()
}

fn render_kv_row(label: &str, value: String, mono: bool, rush: &RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .items_baseline()
        .gap_3()
        .child(
            div()
                .w(px(110.0))
                .flex_shrink_0()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(mono, |this| this.font(mono_font(FontWeight::NORMAL)))
                .text_size(if mono { TYPE_MICRO } else { TYPE_SECONDARY })
                .text_color(rush.text)
                .child(value),
        )
        .into_any_element()
}

fn render_space_kv_row(agent: &AgentSummary, rush: &RushTheme) -> AnyElement {
    let badge = space_badge_for_agent(agent);
    h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(110.0))
                .flex_shrink_0()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child("Space"),
        )
        .child(match badge {
            Some(b) => render_space_pill(&b.label, b.is_lead, rush),
            None => div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("None")
                .into_any_element(),
        })
        .into_any_element()
}

fn render_field(label: &str, control: impl IntoElement, rush: &RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text_muted)
                .child(label.to_owned()),
        )
        .child(control)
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
