use std::collections::HashSet;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    Disableable as _,
    checkbox::Checkbox,
    h_flex,
    input::Input,
    radio::{Radio, RadioGroup},
    v_flex,
};
use serde_json::Value;

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::TypeScale as _;
use crate::theme::{
    ControlSize, RADIUS_LG, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, field_area,
    field_control, ghost_action, segmented,
};
use crate::views::chat::helpers::{validate_form_values, visible_form_fields};
use crate::views::chat::input_requests::{CALLOUT_MAX_WIDTH, RequestDraft, request_action_button};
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

    v_flex()
        .id(SharedString::from(format!("form-card-{}", req.request_id)))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .border_1()
        .border_color(rush.border)
        .child(
            v_flex()
                .w_full()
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
                                .type_size(TYPE_HEADLINE)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(req.payload.spec.title.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_size(TYPE_MICRO)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text_subtle)
                                .child("Form"),
                        ),
                )
                .when_some(req.payload.spec.description.as_ref(), |this, desc| {
                    this.child(
                        div()
                            .type_size(TYPE_SECONDARY)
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
                    ghost_action(SharedString::from(format!("form-skip-{}", req.request_id)))
                        .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Skip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_input_request(req_id_skip.clone(), None, cx);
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
                            cx,
                        );
                    })),
                ),
        )
        .into_any_element()
}

/// Most segments a single-choice field shows as a segmented control; more become radio rows.
const SEGMENTED_MAX_OPTIONS: usize = 4;
/// Most label characters, all segments together, that fit one segmented track in the ask box.
const SEGMENTED_MAX_LABEL_CHARS: usize = 48;

/// A short single choice reads as one segmented control (the same one Settings uses); longer or
/// wordier choices fall back to a radio list, like multiselect's checkbox list.
fn fits_segmented(field: &InputFieldSpec) -> bool {
    let count = field.options.len();
    let chars: usize = field
        .options
        .iter()
        .map(|opt| opt.label.chars().count())
        .sum();
    (2..=SEGMENTED_MAX_OPTIONS).contains(&count) && chars <= SEGMENTED_MAX_LABEL_CHARS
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
                field_area(ta).into_any_element()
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
            let selected = field.options.iter().position(|opt| opt.value == current);
            let values: Vec<String> = field.options.iter().map(|opt| opt.value.clone()).collect();
            let view = cx.weak_entity();
            let req_id = req.request_id.clone();
            let field_name = field.name.clone();
            let choose = move |index: usize, cx: &mut gpui::App| {
                let Some(value) = values.get(index).cloned() else {
                    return;
                };
                view.update(cx, |this, cx| {
                    this.set_form_value(&req_id, &field_name, Value::String(value), cx);
                })
                .ok();
            };
            let id = format!("form-choice-{}-{}", req.request_id, field.name);
            if fits_segmented(field) {
                let options: Vec<(usize, SharedString)> = field
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, opt)| (index, SharedString::from(opt.label.clone())))
                    .collect();
                // Wrapped so the column does not stretch the track to the card's width.
                h_flex()
                    .child(
                        segmented(
                            id,
                            &options,
                            selected.unwrap_or(usize::MAX),
                            &rush,
                            move |index, _, cx| choose(index, cx),
                        )
                        .size(ControlSize::Md),
                    )
                    .into_any_element()
            } else {
                RadioGroup::vertical(SharedString::from(id))
                    .gap_0()
                    .selected_index(selected)
                    .children(field.options.iter().enumerate().map(|(index, opt)| {
                        Radio::new(index).w_full().py_1().label(opt.label.clone())
                    }))
                    .on_change(move |index, _, cx| choose(*index, cx))
                    .into_any_element()
            }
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
                .children(field.options.iter().map(|opt| {
                    let is_sel = current.contains(&opt.value);
                    let req_id = req.request_id.clone();
                    let field_name = field.name.clone();
                    let opt_val = opt.value.clone();
                    Checkbox::new(SharedString::from(format!(
                        "form-multi-{}-{}-{}",
                        req.request_id, field.name, opt.value
                    )))
                    .w_full()
                    .py_1()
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
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(label_text),
                )
            },
        )
        .child(control)
        .when_some(field.description.as_ref(), |this, desc| {
            this.child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(desc.clone()),
            )
        })
        .into_any_element()
}
