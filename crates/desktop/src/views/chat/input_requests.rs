use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, TextareaState},
    v_flex,
};

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_LG, RADIUS_MD, RADIUS_SM, RADIUS_XS, RushTheme, TYPE_HEADLINE,
    TYPE_SECONDARY,
};
use crate::views::chat::approval_card::{render_approval_card, render_eyebrow};
use crate::views::chat::form_card::render_form_card;
use crate::views::chat::helpers::{
    InputRequestCategory, classify_input_request, question_answer_value,
};
use crate::views::chat::view::ChatView;

/// Local interactive state for a pending question or form request.
pub struct RequestDraft {
    pub selected_options: HashSet<String>,
    pub other_on: bool,
    pub other_input: Option<Entity<InputState>>,
    pub form_values: HashMap<String, Value>,
    pub form_inputs: HashMap<String, Entity<InputState>>,
    pub form_textareas: HashMap<String, Entity<TextareaState>>,
}

impl RequestDraft {
    pub fn ensure_for_request(
        request: &InputRequest,
        window: &mut Window,
        cx: &mut Context<ChatView>,
    ) -> Self {
        let mut form_values = HashMap::new();
        let mut form_inputs = HashMap::new();
        let mut form_textareas = HashMap::new();

        for field in &request.payload.spec.fields {
            if let Some(default) = &field.default_value {
                form_values.insert(field.name.clone(), default.clone());
            }
            match field.field_type {
                InputFieldType::Text | InputFieldType::Number | InputFieldType::Date => {
                    let placeholder = field.placeholder.clone().unwrap_or_else(|| {
                        if field.field_type == InputFieldType::Date {
                            "YYYY-MM-DD".to_owned()
                        } else {
                            String::new()
                        }
                    });
                    let initial = field
                        .default_value
                        .as_ref()
                        .and_then(|v| match v {
                            Value::String(s) => Some(s.clone()),
                            Value::Number(n) => Some(n.to_string()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let input = cx.new(|cx| {
                        let mut state = InputState::new(window, cx).placeholder(placeholder);
                        if !initial.is_empty() {
                            state.set_value(initial, window, cx);
                        }
                        state
                    });
                    form_inputs.insert(field.name.clone(), input);
                }
                InputFieldType::Textarea => {
                    let placeholder = field.placeholder.clone().unwrap_or_default();
                    let initial = field
                        .default_value
                        .as_ref()
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let ta = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx)
                            .placeholder(placeholder)
                            .auto_grow(2, 5);
                        if !initial.is_empty() {
                            state.set_value(initial, window, cx);
                        }
                        state
                    });
                    form_textareas.insert(field.name.clone(), ta);
                }
                _ => {}
            }
        }

        let other_input = if matches!(
            classify_input_request(request),
            InputRequestCategory::Question(_)
        ) {
            Some(cx.new(|cx| InputState::new(window, cx).placeholder("Other…")))
        } else {
            None
        };

        Self {
            selected_options: HashSet::new(),
            other_on: false,
            other_input,
            form_values,
            form_inputs,
            form_textareas,
        }
    }

    pub fn collect_form_values(&self, request: &InputRequest, cx: &gpui::App) -> HashMap<String, Value> {
        let mut out = self.form_values.clone();
        for field in &request.payload.spec.fields {
            match field.field_type {
                InputFieldType::Text | InputFieldType::Date => {
                    if let Some(input) = self.form_inputs.get(&field.name) {
                        let val = input.read(cx).value().to_string();
                        if !val.trim().is_empty() {
                            out.insert(field.name.clone(), Value::String(val));
                        } else {
                            out.remove(&field.name);
                        }
                    }
                }
                InputFieldType::Number => {
                    if let Some(input) = self.form_inputs.get(&field.name) {
                        let raw = input.read(cx).value().trim().to_owned();
                        if raw.is_empty() {
                            out.remove(&field.name);
                        } else if let Ok(num) = raw.parse::<f64>()
                            && let Some(json_num) = serde_json::Number::from_f64(num)
                        {
                            out.insert(field.name.clone(), Value::Number(json_num));
                        } else {
                            out.insert(field.name.clone(), Value::String(raw));
                        }
                    }
                }
                InputFieldType::Textarea => {
                    if let Some(ta) = self.form_textareas.get(&field.name) {
                        let val = ta.read(cx).value().to_string();
                        if !val.trim().is_empty() {
                            out.insert(field.name.clone(), Value::String(val));
                        } else {
                            out.remove(&field.name);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

use serde_json::Value;

pub fn render_pending_input_requests(
    view: &mut ChatView,
    requests: &[InputRequest],
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Vec<AnyElement> {
    for req in requests {
        view.ensure_request_draft(req, window, cx);
    }

    let rush = *cx.rush_theme();
    requests
        .iter()
        .map(|req| match classify_input_request(req) {
            InputRequestCategory::Approval(_) => render_approval_card(req, rush, cx),
            InputRequestCategory::Question(field) => {
                render_question_card(view, req, field, rush, cx)
            }
            InputRequestCategory::Form => render_form_card(view, req, rush, cx),
        })
        .collect()
}

fn render_question_card(
    view: &ChatView,
    req: &InputRequest,
    field: &InputFieldSpec,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let Some(draft) = view.request_draft(&req.request_id) else {
        return div().into_any_element();
    };
    let multi = field.field_type == InputFieldType::Multiselect;
    let selected = draft.selected_options.clone();
    let other_on = draft.other_on;
    let other_text = draft
        .other_input
        .as_ref()
        .map(|input| input.read(cx).value().to_string())
        .unwrap_or_default();
    let other_trimmed = other_text.trim().to_owned();
    let other_active = other_on || !other_trimmed.is_empty();
    let can_submit = (!selected.is_empty() || other_active)
        && (!other_active || !other_trimmed.is_empty());

    let req_id_skip = req.request_id.clone();
    let req_id_submit = req.request_id.clone();
    let req_id_other = req.request_id.clone();
    let field_clone = field.clone();
    let submit_val = question_answer_value(
        field,
        &selected,
        other_active.then_some(other_trimmed.as_str()),
    );

    let action_variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);

    v_flex()
        .id(SharedString::from(format!(
            "question-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(px(580.0))
        .p_4()
        .gap_2p5()
        .rounded(RADIUS_LG)
        .bg(rush.attention_surface)
        .border_1()
        .border_color(rush.attention.alpha(0.28))
        .child(render_eyebrow("QUESTION", rush))
        .child(
            div()
                .text_size(TYPE_HEADLINE)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(req.payload.spec.title.clone()),
        )
        .when_some(req.payload.spec.description.as_ref(), |this, desc| {
            this.child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(desc.clone()),
            )
        })
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .pt_1()
                .children(field.options.iter().map(|opt| {
                    let is_selected = selected.contains(&opt.value);
                    let req_id_opt = req.request_id.clone();
                    let opt_val = opt.value.clone();
                    div()
                        .id(SharedString::from(format!(
                            "question-opt-{}-{}",
                            req.request_id, opt.value
                        )))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(RADIUS_MD)
                        .cursor_pointer()
                        .bg(if is_selected {
                            rush.accent_surface
                        } else {
                            rush.surface
                        })
                        .border_1()
                        .border_color(if is_selected {
                            rush.accent
                        } else {
                            rush.hair
                        })
                        .hover(|s| s.bg(rush.fill))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_question_option(&req_id_opt, &opt_val, multi, cx);
                        }))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2p5()
                                .child(render_choice_indicator(is_selected, multi, rush))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(TYPE_SECONDARY)
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rush.text)
                                        .child(opt.label.clone()),
                                ),
                        )
                }))
                .when_some(draft.other_input.as_ref(), |this, input| {
                    this.child(
                        div()
                            .id(SharedString::from(format!(
                                "question-other-{}",
                                req.request_id
                            )))
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .rounded(RADIUS_MD)
                            .bg(if other_active {
                                rush.accent_surface
                            } else {
                                rush.surface
                            })
                            .border_1()
                            .border_color(if other_active {
                                rush.accent
                            } else {
                                rush.hair
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_question_other(&req_id_other, multi, cx);
                            }))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2p5()
                                    .child(render_choice_indicator(other_active, multi, rush))
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(input).small().appearance(false)),
                                    ),
                            ),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .pt_1()
                .child(
                    Button::new(SharedString::from(format!(
                        "question-skip-{}",
                        req.request_id
                    )))
                        .ghost()
                        .small()
                        .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Skip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_input_request(req_id_skip.clone(), None, None, cx);
                        })),
                )
                .child(
                    div()
                        .rounded(RADIUS_SM)
                        .border_1()
                        .border_color(rush.border_strong)
                        .child(
                            Button::new(SharedString::from(format!(
                                "question-submit-{}",
                                req.request_id
                            )))
                                .custom(action_variant)
                                .small()
                                .disabled(!can_submit)
                                .label(req.payload.spec.submit_label.as_deref().unwrap_or("Submit"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut obj = serde_json::Map::new();
                                    obj.insert(field_clone.name.clone(), submit_val.clone());
                                    this.resolve_input_request(
                                        req_id_submit.clone(),
                                        Some(Value::Object(obj)),
                                        None,
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn render_choice_indicator(selected: bool, multi: bool, rush: RushTheme) -> AnyElement {
    let radius = if multi { RADIUS_XS } else { px(999.0) };
    div()
        .size(px(16.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius)
        .bg(if selected {
            rush.accent
        } else {
            gpui::transparent_black()
        })
        .border_1()
        .border_color(if selected {
            rush.accent
        } else {
            rush.border_strong
        })
        .when(selected, |this| {
            this.child(if multi {
                Icon::new(IconName::Check)
                    .xsmall()
                    .text_color(rush.on_accent)
                    .into_any_element()
            } else {
                div()
                    .size(px(6.0))
                    .rounded(px(999.0))
                    .bg(rush.on_accent)
                    .into_any_element()
            })
        })
        .into_any_element()
}
