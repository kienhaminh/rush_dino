use std::collections::HashSet;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, Textarea},
    v_flex,
};
use serde_json::Value;

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    RADIUS_CONTROL_SM, RADIUS_LG, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, field_area,
    field_control, ghost_button,
};
use crate::views::chat::approval_card::{CALLOUT_MAX_WIDTH, request_action_button};
use crate::views::chat::helpers::{validate_form_values, visible_form_fields};
use crate::views::chat::input_requests::RequestDraft;
use crate::views::chat::view::ChatView;

pub fn render_form_card(
    view: &ChatView,
    req: &InputRequest,
    primary: bool,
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

    // Ask box (DESIGN.md §4): `item` fill, borderless; no eyebrow (gates and alerts only).
    v_flex()
        .id(SharedString::from(format!("form-card-{}", req.request_id)))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .text_size(TYPE_HEADLINE)
                        .line_height(px(22.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(req.payload.spec.title.clone()),
                )
                .when_some(req.payload.spec.description.as_ref(), |this, desc| {
                    this.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.text_muted)
                            .child(desc.clone()),
                    )
                }),
        )
        .child(
            v_flex().w_full().gap_3().children(
                visible
                    .into_iter()
                    .map(|field| render_form_field(draft, req, field, rush, cx)),
            ),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    ghost_button(SharedString::from(format!("form-skip-{}", req.request_id)))
                        .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Skip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_input_request(req_id_skip.clone(), None, None, cx);
                        })),
                )
                .child(
                    request_action_button(
                        SharedString::from(format!("form-submit-{}", req.request_id)),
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
                        this.resolve_input_request(
                            req_id_submit.clone(),
                            Some(Value::Object(submit_map.clone())),
                            None,
                            cx,
                        );
                    })),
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
                field_control(Input::new(input)).into_any_element()
            } else {
                div().into_any_element()
            }
        }
        InputFieldType::Textarea => {
            if let Some(ta) = draft.form_textareas.get(&field.name) {
                field_area(Textarea::new(ta)).into_any_element()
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
                .gap_2()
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
                        .h(px(24.0))
                        .px_2p5()
                        .flex()
                        .items_center()
                        .rounded(RADIUS_CONTROL_SM)
                        .cursor_pointer()
                        .border_1()
                        .border_color(rush.hair2)
                        .bg(if is_sel { rush.selection } else { rush.surface })
                        .when(!is_sel, |this| this.hover(|s| s.bg(rush.fill)))
                        .active(|s| s.bg(rush.selection))
                        .text_size(TYPE_MICRO)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_form_value(
                                &req_id,
                                &field_name,
                                Value::String(val.clone()),
                                cx,
                            );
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
                .gap_2()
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
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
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
                    .line_height(px(16.0))
                    .text_color(rush.text_subtle)
                    .child(desc.clone()),
            )
        })
        .into_any_element()
}
