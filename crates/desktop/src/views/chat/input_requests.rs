use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::Button,
    h_flex,
    input::{Input, InputState, TextareaState},
    v_flex,
};

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    EmbeddedField, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_XS, RushTheme, TYPE_BODY,
    TYPE_SECONDARY, field_control, ghost_button, primary_button, secondary_button,
};
use crate::views::chat::form_card::render_form_card;
use crate::views::chat::helpers::{
    InputRequestCategory, classify_input_request, question_answer_value,
};
use crate::views::chat::view::ChatView;

/// Max width of the boxed decision callouts and ask boxes in the transcript.
pub const CALLOUT_MAX_WIDTH: gpui::Pixels = px(560.0);

/// Main action of a pending request: Primary only on the first pending request, so a
/// transcript never shows two Primary buttons; later requests use Secondary.
pub fn request_action_button(id: impl Into<gpui::ElementId>, primary: bool) -> Button {
    if primary {
        primary_button(id)
    } else {
        secondary_button(id)
    }
}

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

    pub fn collect_form_values(
        &self,
        request: &InputRequest,
        cx: &gpui::App,
    ) -> HashMap<String, Value> {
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

pub fn render_pending_input_request(
    view: &ChatView,
    req: &InputRequest,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    if let Some(task) = &req.computer {
        return super::client_request::render_client_request(view, req, task, primary, rush, cx);
    }
    match classify_input_request(req) {
        InputRequestCategory::Question(field) => {
            render_question_card(view, req, field, primary, rush, cx)
        }
        InputRequestCategory::Form => render_form_card(view, req, primary, rush, cx),
    }
}

fn render_question_card(
    view: &ChatView,
    req: &InputRequest,
    field: &InputFieldSpec,
    primary: bool,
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
    let can_submit =
        (!selected.is_empty() || other_active) && (!other_active || !other_trimmed.is_empty());

    let req_id_skip = req.request_id.clone();
    let req_id_submit = req.request_id.clone();
    let req_id_other = req.request_id.clone();
    let field_clone = field.clone();
    let submit_val = question_answer_value(
        field,
        &selected,
        other_active.then_some(other_trimmed.as_str()),
    );

    // Ask box (DESIGN.md §4): `item` fill, borderless; options are 36px rows that shift fill.
    v_flex()
        .id(SharedString::from(format!(
            "question-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .px_2()
        .pt_3()
        .pb_2()
        .gap_0p5()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(
            v_flex()
                .w_full()
                .px_2()
                .pb_1p5()
                .gap_1()
                .child(
                    div()
                        .text_size(TYPE_BODY)
                        .line_height(px(21.0))
                        .text_color(rush.text_muted)
                        .child(req.payload.spec.title.clone()),
                )
                .when_some(req.payload.spec.description.as_ref(), |this, desc| {
                    this.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.text_subtle)
                            .child(desc.clone()),
                    )
                }),
        )
        .children(field.options.iter().map(|opt| {
            let is_selected = selected.contains(&opt.value);
            let req_id_opt = req.request_id.clone();
            let opt_val = opt.value.clone();
            option_row(
                SharedString::from(format!("question-opt-{}-{}", req.request_id, opt.value)),
                is_selected,
                rush,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_question_option(&req_id_opt, &opt_val, multi, cx);
            }))
            .child(render_choice_indicator(is_selected, multi, rush))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TYPE_BODY)
                    .text_color(rush.text)
                    .child(opt.label.clone()),
            )
        }))
        .when_some(draft.other_input.as_ref(), |this, input| {
            this.child(
                option_row(
                    SharedString::from(format!("question-other-{}", req.request_id)),
                    other_active,
                    rush,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_question_other(&req_id_other, multi, cx);
                }))
                .child(render_choice_indicator(other_active, multi, rush))
                .child(
                    div().flex_1().min_w_0().child(EmbeddedField::new(
                        field_control(Input::new(input))
                            .appearance(false)
                            .rounded(RADIUS_XS),
                        input.clone(),
                    )),
                ),
            )
        })
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .px_2()
                .pt_2()
                .child(
                    ghost_button(SharedString::from(format!(
                        "question-skip-{}",
                        req.request_id
                    )))
                    .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Skip"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resolve_input_request(req_id_skip.clone(), None, cx);
                    })),
                )
                .child(
                    request_action_button(
                        SharedString::from(format!("question-submit-{}", req.request_id)),
                        primary,
                    )
                    .disabled(!can_submit)
                    .label(
                        req.payload
                            .spec
                            .submit_label
                            .as_deref()
                            .unwrap_or("Send answer"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut obj = serde_json::Map::new();
                        obj.insert(field_clone.name.clone(), submit_val.clone());
                        this.resolve_input_request(
                            req_id_submit.clone(),
                            Some(Value::Object(obj)),
                            cx,
                        );
                    })),
                ),
        )
        .into_any_element()
}

/// A 36px ask-box option row: `md` corners, no border; `fill` hover, `selection` when chosen.
fn option_row(id: SharedString, selected: bool, rush: RushTheme) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .min_h(px(36.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection))
}

fn render_choice_indicator(selected: bool, multi: bool, rush: RushTheme) -> AnyElement {
    let radius = if multi { RADIUS_XS } else { RADIUS_PILL };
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
                    .rounded(RADIUS_PILL)
                    .bg(rush.on_accent)
                    .into_any_element()
            })
        })
        .into_any_element()
}
