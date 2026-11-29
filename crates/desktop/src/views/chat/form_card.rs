use std::collections::HashSet;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, Textarea},
    v_flex,
};
use serde_json::Value;

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    RADIUS_LG, RADIUS_SM, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
};
use crate::views::chat::approval_card::render_eyebrow;
use crate::views::chat::helpers::{validate_form_values, visible_form_fields};
use crate::views::chat::input_requests::RequestDraft;
use crate::views::chat::view::ChatView;

pub fn render_form_card(
    view: &ChatView,
    req: &InputRequest,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let Some(draft) = view.request_draft(&req.request_id) else {
        return div().into_any_element();
    };
    let raw_values = draft.collect_form_values(req, cx);
    let visible = visible_form_fields(&req.payload.spec, &raw_values);
    let can_submit = validate_form_values(&req.payload.spec, &raw_values);

    let req_id_skip = req.request_id.clone();
    let req_id_submit = req.request_id.clone();
    let visible_names: HashSet<String> = visible.iter().map(|f| f.name.clone()).collect();
    let submit_map: serde_json::Map<String, Value> = raw_values
        .into_iter()
        .filter(|(k, _)| visible_names.contains(k))
        .collect();

    let action_variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);

    v_flex()
        .id(SharedString::from(format!(
            "form-card-{}",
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
                .gap_3()
                .pt_1()
                .children(visible.into_iter().map(|field| {
                    render_form_field(draft, req, field, rush, cx)
                })),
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
                        "form-skip-{}",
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
                                "form-submit-{}",
                                req.request_id
                            )))
                            .custom(action_variant)
                            .small()
                            .disabled(!can_submit)
                            .label(req.payload.spec.submit_label.as_deref().unwrap_or("Submit"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve_input_request(
                                    req_id_submit.clone(),
                                    Some(Value::Object(submit_map.clone())),
                                    None,
                                    cx,
                                );
                            })),
                        ),
                ),
        )
        .into_any_element()
}

fn render_form_field(
    draft: &RequestDraft,
    req: &InputRequest,
    field: &InputFieldSpec,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let label_text = if field.required {
        format!("{} *", field.label)
    } else {
        field.label.clone()
    };

    let control: AnyElement = match field.field_type {
        InputFieldType::Text | InputFieldType::Number | InputFieldType::Date => {
            if let Some(input) = draft.form_inputs.get(&field.name) {
                Input::new(input).small().into_any_element()
            } else {
                div().into_any_element()
            }
        }
        InputFieldType::Textarea => {
            if let Some(ta) = draft.form_textareas.get(&field.name) {
                Textarea::new(ta).into_any_element()
            } else {
                div().into_any_element()
            }
        }
        InputFieldType::Boolean | InputFieldType::Checkbox => {
            let checked = draft
                .form_values
                .get(&field.name)
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let req_id = req.request_id.clone();
            let field_name = field.name.clone();
            Checkbox::new(SharedString::from(format!(
                "form-bool-{}-{}",
                req.request_id, field.name
            )))
            .checked(checked)
            .label(field.label.clone())
            .on_change(cx.listener(move |this, next: &bool, _, cx| {
                this.set_form_value(&req_id, &field_name, Value::Bool(*next), cx);
            }))
            .into_any_element()
        }
        InputFieldType::Select | InputFieldType::Radio => {
            let current = draft
                .form_values
                .get(&field.name)
                .and_then(Value::as_str)
                .unwrap_or("");
            h_flex()
                .flex_wrap()
                .gap_1p5()
                .children(field.options.iter().map(|opt| {
                    let is_sel = current == opt.value;
                    let req_id = req.request_id.clone();
                    let field_name = field.name.clone();
                    let val = opt.value.clone();
                    div()
                        .id(SharedString::from(format!(
                            "form-radio-{}-{}-{}",
                            req.request_id, field.name, opt.value
                        )))
                        .px_2p5()
                        .py_1()
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .bg(if is_sel {
                            rush.accent_surface
                        } else {
                            rush.surface
                        })
                        .border_1()
                        .border_color(if is_sel { rush.accent } else { rush.hair })
                        .text_size(TYPE_SECONDARY)
                        .text_color(if is_sel { rush.accent_text } else { rush.text })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_form_value(&req_id, &field_name, Value::String(val.clone()), cx);
                        }))
                        .child(opt.label.clone())
                }))
                .into_any_element()
        }
        InputFieldType::Multiselect => {
            let current: HashSet<String> = draft
                .form_values
                .get(&field.name)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            v_flex()
                .gap_1()
                .children(field.options.iter().map(|opt| {
                    let is_sel = current.contains(&opt.value);
                    let req_id = req.request_id.clone();
                    let field_name = field.name.clone();
                    let opt_val = opt.value.clone();
                    Checkbox::new(SharedString::from(format!(
                        "form-multi-{}-{}-{}",
                        req.request_id, field.name, opt.value
                    )))
                    .checked(is_sel)
                    .label(opt.label.clone())
                    .on_change(cx.listener(move |this, _, _, cx| {
                        this.toggle_form_multiselect(&req_id, &field_name, &opt_val, cx);
                    }))
                }))
                .into_any_element()
        }
    };

    v_flex()
        .w_full()
        .gap_1()
        .when(
            !matches!(
                field.field_type,
                InputFieldType::Boolean | InputFieldType::Checkbox
            ),
            |this| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text_muted)
                        .child(label_text),
                )
            },
        )
        .child(control)
        .when_some(field.description.as_ref(), |this, desc| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(desc.clone()),
            )
        })
        .into_any_element()
}
