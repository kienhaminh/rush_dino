use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{ApprovalMetadata, InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    ACTION_HEIGHT, DotTone, EmbeddedField, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme,
    SmoothDiv, SmoothHoverExt as _, TYPE_BODY, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    ThemeButton, field_control, ghost_button, primary_action, status_dot,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::form_card::render_form_card;
use crate::views::chat::helpers::{
    InputRequestCategory, classify_input_request, question_answer_value,
};
use crate::views::chat::view::ChatView;

/// Max width of the boxed decision callouts and ask boxes in the transcript.
pub const CALLOUT_MAX_WIDTH: gpui::Pixels = px(560.0);

/// Main action of a pending request: Primary only on the first pending request, so a
/// transcript never shows two Primary buttons; later requests use matching 32px Secondary.
pub fn request_action_button(id: impl Into<gpui::ElementId>, primary: bool) -> ThemeButton {
    if primary {
        primary_action(id)
    } else {
        ThemeButton::secondary(id)
            .small()
            .h(ACTION_HEIGHT)
            .px_4()
            .rounded(RADIUS_MD)
            .type_size(TYPE_SECONDARY)
    }
}

/// Local interactive state for a pending question, approval, or form request.
pub struct RequestDraft {
    pub selected_options: HashSet<String>,
    pub other_on: bool,
    pub other_input: Option<Entity<InputState>>,
    pub command_expanded: bool,
    pub paths_expanded: bool,
    pub form_values: HashMap<String, Value>,
    pub form_inputs: HashMap<String, Entity<InputState>>,
    pub form_textareas: HashMap<String, Entity<TextareaState>>,
    _subscriptions: Vec<Subscription>,
}

struct SeededQuestionState {
    selected_options: HashSet<String>,
    other_on: bool,
    other_text: Option<String>,
}

fn seed_question_defaults(field: &InputFieldSpec) -> SeededQuestionState {
    let mut selected_options = HashSet::new();
    let mut other_on = false;
    let mut other_text = None;

    let multi = field.field_type == InputFieldType::Multiselect;
    let option_values: HashSet<&str> = field.options.iter().map(|opt| opt.value.as_str()).collect();

    match &field.default_value {
        Some(Value::String(s)) => {
            if option_values.contains(s.as_str()) {
                selected_options.insert(s.clone());
            } else if !s.trim().is_empty() {
                other_on = true;
                other_text = Some(s.clone());
            }
        }
        Some(Value::Array(items)) if multi => {
            for item in items {
                let Some(s) = item.as_str() else {
                    continue;
                };
                if option_values.contains(s) {
                    selected_options.insert(s.to_owned());
                } else if !s.trim().is_empty() && other_text.is_none() {
                    other_on = true;
                    other_text = Some(s.to_owned());
                }
            }
        }
        _ => {}
    }

    SeededQuestionState {
        selected_options,
        other_on,
        other_text,
    }
}

fn question_submission_state<'a>(
    multi: bool,
    selected: &HashSet<String>,
    other_on: bool,
    other_trimmed: &'a str,
) -> (bool, Option<&'a str>) {
    let effective_other = (other_on && !other_trimmed.is_empty()).then_some(other_trimmed);
    let can_submit = if multi {
        !selected.is_empty() || effective_other.is_some()
    } else if other_on {
        !other_trimmed.is_empty()
    } else {
        !selected.is_empty()
    };
    (can_submit, effective_other)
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

        let mut selected_options = HashSet::new();
        let mut other_on = false;
        let mut subscriptions = Vec::new();
        let other_input = if request.approval.is_none()
            && let InputRequestCategory::Question(field) = classify_input_request(request)
        {
            let multi = field.field_type == InputFieldType::Multiselect;
            let seeded = seed_question_defaults(field);
            selected_options = seeded.selected_options;
            other_on = seeded.other_on;
            let seeded_other = seeded.other_text;
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("Other…");
                if let Some(initial) = seeded_other
                    && !initial.is_empty()
                {
                    state.set_value(initial, window, cx);
                }
                state
            });
            let req_id_sub = request.request_id.clone();
            subscriptions.push(cx.subscribe(
                &input,
                move |view, input_entity, event: &InputEvent, cx| match event {
                    InputEvent::Focus => {
                        view.on_question_other_focused(&req_id_sub, multi, cx);
                    }
                    InputEvent::Change => {
                        let has_text = !input_entity.read(cx).value().trim().is_empty();
                        view.on_question_other_changed(&req_id_sub, multi, has_text, cx);
                    }
                    _ => {}
                },
            ));
            Some(input)
        } else {
            None
        };

        Self {
            selected_options,
            other_on,
            other_input,
            command_expanded: false,
            paths_expanded: false,
            form_values,
            form_inputs,
            form_textareas,
            _subscriptions: subscriptions,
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

use crate::theme::TypeScale as _;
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
    if let Some(approval) = &req.approval {
        return render_approval_notice(view, req, approval, primary, rush, cx);
    }
    if let Some(paused) = &req.paused {
        return super::paused_run::render_paused_run_card(view, req, paused, primary, rush, cx);
    }
    match classify_input_request(req) {
        InputRequestCategory::Question(field) => {
            render_question_card(view, req, field, primary, rush, cx)
        }
        InputRequestCategory::Form => render_form_card(view, req, primary, rush, cx),
    }
}

const APPROVAL_COLLAPSED_PATHS: usize = 4;

fn shorten_home_prefix(path: &str) -> String {
    let trimmed = path.trim();
    for prefix in ["/Users/", "/home/"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if let Some(slash) = rest.find('/') {
                return format!("~{}", &rest[slash..]);
            }
            return "~".to_owned();
        }
    }
    trimmed.to_owned()
}

fn format_approval_paths(raw_paths: &[String]) -> (Option<String>, Vec<String>) {
    let shortened: Vec<String> = raw_paths.iter().map(|p| shorten_home_prefix(p)).collect();
    if shortened.len() < 2 {
        return (None, shortened);
    }
    let split: Vec<Vec<&str>> = shortened.iter().map(|p| p.split('/').collect()).collect();
    let min_dirs = split
        .iter()
        .map(|parts| parts.len().saturating_sub(1))
        .min()
        .unwrap_or(0);
    let mut shared_len = 0usize;
    for idx in 0..min_dirs {
        let cand = split[0][idx];
        if split.iter().all(|parts| parts[idx] == cand) {
            shared_len = idx + 1;
        } else {
            break;
        }
    }
    let non_empty_shared = split[0][..shared_len]
        .iter()
        .filter(|s| !s.is_empty())
        .count();
    if non_empty_shared < 2 {
        return (None, shortened);
    }
    let prefix = split[0][..shared_len].join("/");
    let rels: Vec<String> = split
        .iter()
        .map(|parts| parts[shared_len..].join("/"))
        .collect();
    if prefix.is_empty() || rels.iter().any(|r| r.is_empty()) {
        return (None, shortened);
    }
    (Some(prefix), rels)
}

fn render_approval_notice(
    view: &ChatView,
    req: &InputRequest,
    approval: &ApprovalMetadata,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let draft = view.request_draft(&req.request_id);
    let command_expanded = draft.is_some_and(|d| d.command_expanded);
    let paths_expanded = draft.is_some_and(|d| d.paths_expanded);

    let agent = req
        .agent_id
        .as_deref()
        .and_then(|id| view.transcript_agents.iter().find(|a| a.matches_id(id)))
        .or_else(|| view.transcript_agents.iter().find(|a| a.is_main()));
    let avatar_id = req
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or("main");

    let (shared_root, formatted_paths) = format_approval_paths(&approval.paths);
    let total_paths = formatted_paths.len();
    let visible_paths_count = if paths_expanded {
        total_paths
    } else {
        total_paths.min(APPROVAL_COLLAPSED_PATHS)
    };
    let hidden_paths_count = total_paths.saturating_sub(visible_paths_count);

    let command_text = approval
        .command
        .as_deref()
        .map(str::trim)
        .filter(|cmd| !cmd.is_empty())
        .map(str::to_owned);

    let submit_answer = |value: &str| {
        let mut obj = serde_json::Map::new();
        obj.insert(approval.field_name.clone(), Value::String(value.to_owned()));
        Value::Object(obj)
    };

    let req_id_paths = req.request_id.clone();
    let req_id_cmd = req.request_id.clone();
    let req_id_deny = req.request_id.clone();
    let req_id_allow = req.request_id.clone();
    let deny_payload = submit_answer(&approval.deny_value);
    let allow_payload = submit_answer(&approval.allow_value);
    let allow_once = approval
        .allow_once_value
        .as_deref()
        .zip(approval.allow_once_label.as_deref())
        .map(|(val, label)| (req.request_id.clone(), submit_answer(val), label.to_owned()));
    let wider: Vec<(usize, String, Value, String)> = approval
        .wider
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, choice)| {
            (
                idx,
                req.request_id.clone(),
                submit_answer(&choice.value),
                choice.label.clone(),
            )
        })
        .collect();
    let has_wider = !wider.is_empty();

    v_flex()
        .id(SharedString::from(format!(
            "approval-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_2p5()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .border_1()
        .border_color(rush.border)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(render_bot_avatar(agent, avatar_id, 24.0, cx))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(approval.bot_name.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .child(status_dot(DotTone::Attention, &rush))
                        .child(
                            div()
                                .type_size(TYPE_EYEBROW)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text_subtle)
                                .child("Permission needed"),
                        ),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .prose_size(TYPE_BODY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(approval.summary.clone()),
                )
                .when_some(
                    approval
                        .reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    |this, reason| {
                        this.child(
                            div()
                                .prose_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child(reason.to_owned()),
                        )
                    },
                ),
        )
        .when(
            !formatted_paths.is_empty() || !approval.hosts.is_empty(),
            |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .px_2p5()
                        .py_2()
                        .rounded(RADIUS_MD)
                        .bg(rush.surface)
                        .when_some(shared_root.clone(), |col, root| {
                            col.child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(format!("in {root}/")),
                            )
                        })
                        .children(
                            formatted_paths
                                .iter()
                                .take(visible_paths_count)
                                .map(|path| {
                                    div()
                                        .w_full()
                                        .font_family(MONO_FONT_FAMILY)
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text)
                                        .child(path.clone())
                                }),
                        )
                        .when(hidden_paths_count > 0 || paths_expanded, |col| {
                            col.child(
                                h_flex().pt_0p5().child(
                                    ghost_button(SharedString::from(format!(
                                        "approval-paths-toggle-{}",
                                        req.request_id
                                    )))
                                    .label(if paths_expanded {
                                        "Show fewer".to_owned()
                                    } else {
                                        format!("+{hidden_paths_count} more")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_approval_paths(&req_id_paths, cx);
                                    })),
                                ),
                            )
                        })
                        .children(approval.hosts.iter().map(|host| {
                            div()
                                .w_full()
                                .font_family(MONO_FONT_FAMILY)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(host.clone())
                        })),
                )
            },
        )
        .when_some(approval.warning.as_ref(), |this, warning| {
            this.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded(RADIUS_SM)
                    .bg(rush.attention_surface)
                    .child(
                        div()
                            .pt(px(5.0))
                            .child(status_dot(DotTone::Attention, &rush)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.attention)
                            .child(warning.clone()),
                    ),
            )
        })
        .when_some(command_text, |this, cmd| {
            this.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex().child(
                            ghost_button(SharedString::from(format!(
                                "approval-cmd-toggle-{}",
                                req.request_id
                            )))
                            .icon(if command_expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .label(if command_expanded {
                                "Hide command"
                            } else {
                                "Show command"
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.toggle_approval_command(&req_id_cmd, cx);
                                },
                            )),
                        ),
                    )
                    .when(command_expanded, |col| {
                        col.child(
                            div()
                                .id(SharedString::from(format!(
                                    "approval-cmd-box-{}",
                                    req.request_id
                                )))
                                .w_full()
                                .max_h(px(150.0))
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded(RADIUS_MD)
                                .bg(rush.surface)
                                .font_family(MONO_FONT_FAMILY)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(cmd),
                        )
                    }),
            )
        })
        .when_some(approval.scope_note.as_ref(), |this, note| {
            this.child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(note.clone()),
            )
        })
        .child(
            // With more than one kind of yes the buttons take their own line, wrapping when the
            // card is narrow, and the reply hint goes under them.
            div()
                .w_full()
                .flex()
                .when(has_wider, |row| row.flex_col_reverse().gap_2())
                .when(!has_wider, |row| {
                    row.items_center().justify_between().gap_3()
                })
                .pt_1()
                .child(
                    div()
                        .when(!has_wider, |hint| hint.flex_1())
                        .min_w_0()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(if has_wider {
                            "Or reply in chat to allow once or deny"
                        } else {
                            "Or reply in chat to allow or deny"
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .when(has_wider, |buttons| {
                            buttons.w_full().justify_end().flex_wrap()
                        })
                        .items_center()
                        .gap_2()
                        .child(
                            ghost_button(SharedString::from(format!(
                                "approval-deny-{}",
                                req.request_id
                            )))
                            .label(approval.deny_label.clone())
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.resolve_input_request(
                                        req_id_deny.clone(),
                                        Some(deny_payload.clone()),
                                        cx,
                                    );
                                },
                            )),
                        )
                        .children(wider.into_iter().map(
                            |(idx, req_id_wider, wider_payload, wider_label)| {
                                request_action_button(
                                    SharedString::from(format!(
                                        "approval-wider-{idx}-{}",
                                        req.request_id
                                    )),
                                    false,
                                )
                                .label(wider_label)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.resolve_input_request(
                                            req_id_wider.clone(),
                                            Some(wider_payload.clone()),
                                            cx,
                                        );
                                    },
                                ))
                            },
                        ))
                        .when_some(
                            allow_once,
                            |row, (req_id_once, once_payload, once_label)| {
                                row.child(
                                    ThemeButton::secondary(SharedString::from(format!(
                                        "approval-once-{}",
                                        req.request_id
                                    )))
                                    .small()
                                    .h(ACTION_HEIGHT)
                                    .px_3()
                                    .rounded(RADIUS_MD)
                                    .type_size(TYPE_SECONDARY)
                                    .label(once_label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.resolve_input_request(
                                            req_id_once.clone(),
                                            Some(once_payload.clone()),
                                            cx,
                                        );
                                    })),
                                )
                            },
                        )
                        .child(
                            request_action_button(
                                SharedString::from(format!("approval-allow-{}", req.request_id)),
                                primary,
                            )
                            .label(approval.allow_label.clone())
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.resolve_input_request(
                                        req_id_allow.clone(),
                                        Some(allow_payload.clone()),
                                        cx,
                                    );
                                },
                            )),
                        ),
                ),
        )
        .into_any_element()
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
    let (can_submit, effective_other) =
        question_submission_state(multi, &selected, other_on, &other_trimmed);

    let req_id_skip = req.request_id.clone();
    let req_id_submit = req.request_id.clone();
    let req_id_other = req.request_id.clone();
    let field_clone = field.clone();
    let submit_val = question_answer_value(field, &selected, effective_other);

    let mode_label = if multi { "Choose any" } else { "Choose one" };

    v_flex()
        .id(SharedString::from(format!(
            "question-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_3()
        .gap_1()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .border_1()
        .border_color(rush.border)
        .child(
            v_flex()
                .w_full()
                .px_2()
                .pb_1p5()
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
                                .prose_size(TYPE_BODY)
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
                                .child(mode_label),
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
                    .type_size(TYPE_BODY)
                    .text_color(rush.text)
                    .child(opt.label.clone()),
            )
        }))
        .when_some(draft.other_input.as_ref(), |this, input| {
            this.child(
                option_row(
                    SharedString::from(format!("question-other-{}", req.request_id)),
                    other_on,
                    rush,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_question_other(&req_id_other, multi, window, cx);
                }))
                .child(render_choice_indicator(other_on, multi, rush))
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "question-other-field-{}",
                            req.request_id
                        )))
                        .flex_1()
                        .min_w_0()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(EmbeddedField::new(
                            field_control(Input::new(input))
                                .appearance(false)
                                .rounded(RADIUS_SM),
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

/// Share the choice styling with the free-text option.
fn option_row(id: SharedString, selected: bool, rush: RushTheme) -> SmoothDiv {
    h_flex()
        .id(id)
        .w_full()
        .min_h(px(36.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .bg(if selected {
            rush.selection
        } else {
            gpui::transparent_black()
        })
        .smooth()
        .transition_bg()
        .when(!selected, |this| this.hover_bg(rush.fill))
        .active_bg(rush.selection)
}

fn render_choice_indicator(selected: bool, multi: bool, rush: RushTheme) -> AnyElement {
    let radius = if multi { RADIUS_SM } else { RADIUS_PILL };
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
                    .size(crate::theme::ICON_SM)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InputFieldOption;
    use serde_json::json;

    fn sample_question_field(
        field_type: InputFieldType,
        default_value: Option<Value>,
    ) -> InputFieldSpec {
        InputFieldSpec {
            name: "choice".to_owned(),
            label: "Choice".to_owned(),
            description: None,
            field_type,
            required: true,
            placeholder: None,
            default_value,
            options: vec![
                InputFieldOption {
                    label: "Alpha".to_owned(),
                    value: "alpha".to_owned(),
                },
                InputFieldOption {
                    label: "Beta".to_owned(),
                    value: "beta".to_owned(),
                },
            ],
            section: None,
            visible_when: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
        }
    }

    #[test]
    fn seed_question_defaults_handles_preset_custom_and_multiselect_arrays() {
        let single_preset = sample_question_field(InputFieldType::Radio, Some(json!("beta")));
        let seeded = seed_question_defaults(&single_preset);
        assert_eq!(seeded.selected_options, HashSet::from(["beta".to_owned()]));
        assert!(!seeded.other_on);
        assert_eq!(seeded.other_text, None);

        let single_custom =
            sample_question_field(InputFieldType::Select, Some(json!("custom val")));
        let seeded = seed_question_defaults(&single_custom);
        assert!(seeded.selected_options.is_empty());
        assert!(seeded.other_on);
        assert_eq!(seeded.other_text.as_deref(), Some("custom val"));

        let multi = sample_question_field(
            InputFieldType::Multiselect,
            Some(json!(["alpha", "custom multi"])),
        );
        let seeded = seed_question_defaults(&multi);
        assert_eq!(seeded.selected_options, HashSet::from(["alpha".to_owned()]));
        assert!(seeded.other_on);
        assert_eq!(seeded.other_text.as_deref(), Some("custom multi"));
    }

    #[test]
    fn question_submission_state_allows_preset_with_empty_other_in_multiselect_and_isolates_single()
    {
        let selected = HashSet::from(["alpha".to_owned()]);

        // Multiselect: preset selected + Other checked but empty -> still submittable, omits Other.
        let (can_submit, other) = question_submission_state(true, &selected, true, "");
        assert!(can_submit);
        assert_eq!(other, None);

        // Multiselect: preset selected + Other unchecked even with leftover text -> omits Other.
        let (can_submit, other) = question_submission_state(true, &selected, false, "stale");
        assert!(can_submit);
        assert_eq!(other, None);

        // Multiselect: no preset + Other checked with text -> submittable with Other.
        let (can_submit, other) = question_submission_state(true, &HashSet::new(), true, "custom");
        assert!(can_submit);
        assert_eq!(other, Some("custom"));

        // Single-select: preset selected (other_on = false) ignores stale text in Other input.
        let (can_submit, other) = question_submission_state(false, &selected, false, "stale");
        assert!(can_submit);
        assert_eq!(other, None);

        // Single-select: Other active (other_on = true) requires non-empty text.
        let (can_submit, other) = question_submission_state(false, &HashSet::new(), true, "");
        assert!(!can_submit);
        assert_eq!(other, None);
    }

    #[test]
    fn approval_paths_shorten_home_and_extract_shared_root() {
        let paths = vec![
            "/Users/kien.ha/Code/RushDino/crates/local-client/src/task_manager.rs".to_owned(),
            "/Users/kien.ha/Code/RushDino/crates/local-client/src/executor.rs".to_owned(),
            "/Users/kien.ha/Code/RushDino/crates/desktop/src/state.rs".to_owned(),
        ];
        let (root, rels) = format_approval_paths(&paths);
        assert_eq!(root.as_deref(), Some("~/Code/RushDino/crates"));
        assert_eq!(
            rels,
            vec![
                "local-client/src/task_manager.rs",
                "local-client/src/executor.rs",
                "desktop/src/state.rs",
            ]
        );

        let single = vec!["/Users/kien.ha/Documents/notes.txt".to_owned()];
        let (root, rels) = format_approval_paths(&single);
        assert_eq!(root, None);
        assert_eq!(rels, vec!["~/Documents/notes.txt"]);
    }
}
