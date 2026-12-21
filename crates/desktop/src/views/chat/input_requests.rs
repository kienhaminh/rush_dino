//! What waits on the person in a chat, drawn as one choice card from the bot that asks: a
//! bot's question, an approval, a paused routine, a connector's question, a request for this
//! computer. The card offers choices only; anything the person would type goes through the
//! chat box, which the server takes as the answer.

use std::collections::HashSet;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, h_flex, v_flex};
use serde_json::Value;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{ApprovalMetadata, InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    CHOICE_INSET, ChoicePick, DISCLOSURE_INSET, DotTone, RushTheme, TYPE_EYEBROW, TYPE_MICRO,
    TYPE_SECONDARY, ThemeButton, TypeScale as _, choice_card, choice_footer, choice_question,
    choice_row, disclosure_row, ghost_button, primary_button, secondary_button, status_dot,
};
use crate::views::chat::helpers::{question_field, ticked_answer};
use crate::views::chat::message_row::{MessageAuthor, SlackMessageRow, bot_message_avatar};
use crate::views::chat::view::ChatView;

/// Main action of a pending request: Primary only on the first pending request, so a
/// transcript never shows two Primary buttons; later requests use matching Secondary.
pub fn request_action_button(id: impl Into<gpui::ElementId>, primary: bool) -> ThemeButton {
    if primary {
        primary_button(id)
    } else {
        secondary_button(id)
    }
}

/// What the person has done on a pending card before answering it.
#[derive(Debug, Default)]
pub struct RequestDraft {
    /// The choices ticked on a pick-any question.
    pub ticked: HashSet<String>,
    /// An approval's details (paths, sites, command) are open.
    pub details_open: bool,
}

/// The note under every card that takes a chat reply.
const REPLY_IN_CHAT: &str = "Or reply in chat";

/// A pending request as a message from the bot that asks: its name and the word for what it
/// waits on in the header, the card as the body.
pub fn render_pending_input_request(
    view: &ChatView,
    req: &InputRequest,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let (card, state) = if let Some(task) = &req.computer {
        (
            super::client_request::render_client_request(view, req, task, rush, cx),
            "Needs this computer",
        )
    } else if let Some(approval) = &req.approval {
        (
            render_approval_card(view, req, approval, rush, cx),
            "Permission needed",
        )
    } else if let Some(paused) = &req.paused {
        (
            super::paused_run::render_paused_run_card(req, paused, rush, cx),
            "Paused",
        )
    } else {
        (
            render_question_card(view, req, primary, rush, cx),
            "Waiting on you",
        )
    };
    let bot_id = req
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or("main");
    let agent = req
        .agent_id
        .as_deref()
        .and_then(|id| view.transcript_agents.iter().find(|a| a.matches_id(id)))
        .or_else(|| view.transcript_agents.iter().find(|a| a.is_main()));
    let name = req
        .approval
        .as_ref()
        .map(|approval| approval.bot_name.clone())
        .or_else(|| req.paused.as_ref().map(|paused| paused.bot_name.clone()))
        .or_else(|| agent.map(|agent| agent.name.trim().to_owned()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Main".to_owned());
    SlackMessageRow::new(
        SharedString::from(format!("request-row-{}", req.request_id)),
        MessageAuthor {
            avatar: bot_message_avatar(agent, bot_id, cx),
            name: name.into(),
            name_muted: false,
            badge: None,
        },
        card,
        rush,
    )
    .timestamp(
        crate::views::chat::message_row::message_clock_time(req.created_at.as_deref())
            .map(SharedString::from),
    )
    .header_aside(Some(waiting_word(state, rush)))
    .into_any_element()
}

/// The header's word for what the card waits on, after an attention dot.
fn waiting_word(word: &'static str, rush: RushTheme) -> AnyElement {
    h_flex()
        .items_center()
        .gap_1p5()
        .child(status_dot(DotTone::Attention, &rush))
        .child(
            div()
                .type_size(TYPE_EYEBROW)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text_subtle)
                .child(word),
        )
        .into_any_element()
}

fn render_question_card(
    view: &ChatView,
    req: &InputRequest,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let spec = &req.payload.spec;
    let field = question_field(spec);
    let options = field.map(|f| f.options.as_slice()).unwrap_or_default();
    let multi = field.is_some_and(|f| f.field_type == InputFieldType::Multiselect);
    let ticked = view
        .request_draft(&req.request_id)
        .map(|draft| draft.ticked.clone())
        .unwrap_or_default();
    let rows = field
        .into_iter()
        .flat_map(|field| field.options.iter().map(move |option| (field, option)))
        .map(|(field, option)| {
            let pick = if multi {
                ChoicePick::Tick(ticked.contains(&option.value))
            } else {
                ChoicePick::Answer
            };
            let request_id = req.request_id.clone();
            let field = field.clone();
            let value = option.value.clone();
            choice_row(
                SharedString::from(format!("question-opt-{}-{}", req.request_id, option.value)),
                option.label.clone(),
                option.description.clone().map(SharedString::from),
                option.recommended,
                pick,
                &rush,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if multi {
                    this.toggle_question_tick(&request_id, &value, cx);
                } else {
                    this.resolve_input_request(
                        request_id.clone(),
                        Some(answer(&field, Value::String(value.clone()))),
                        cx,
                    );
                }
            }))
            .into_any_element()
        })
        .collect::<Vec<_>>();

    let skip_id = req.request_id.clone();
    let mut actions = vec![
        ghost_button(SharedString::from(format!(
            "question-skip-{}",
            req.request_id
        )))
        .label(
            spec.cancel_label
                .clone()
                .unwrap_or_else(|| "Skip".to_owned()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.resolve_input_request(skip_id.clone(), None, cx);
        }))
        .into_any_element(),
    ];
    if let Some(field) = field.filter(|_| multi) {
        let request_id = req.request_id.clone();
        let picked = ticked_answer(field, &ticked);
        let field = field.clone();
        actions.push(
            request_action_button(
                SharedString::from(format!("question-submit-{}", req.request_id)),
                primary,
            )
            .label("Send")
            .disabled(ticked.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.resolve_input_request(
                    request_id.clone(),
                    Some(answer(&field, picked.clone())),
                    cx,
                );
            }))
            .into_any_element(),
        );
    }
    // A question with nothing to pick (a connector asking for a name) is answered in the chat.
    let note = if options.is_empty() {
        "Reply in chat to answer"
    } else {
        REPLY_IN_CHAT
    };

    choice_card(
        SharedString::from(format!("question-card-{}", req.request_id)),
        &rush,
    )
    .child(choice_question(
        spec.title.clone(),
        spec.description.clone().map(SharedString::from),
        &rush,
    ))
    .children(rows)
    .child(choice_footer(note, actions, &rush))
    .into_any_element()
}

/// The values that answer `field` with `value`.
fn answer(field: &InputFieldSpec, value: Value) -> Value {
    let mut values = serde_json::Map::new();
    values.insert(field.name.clone(), value);
    Value::Object(values)
}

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

/// What the closed Details row of an approval sums up: its paths, sites and command.
fn approval_details_summary(approval: &ApprovalMetadata) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let mut parts = Vec::new();
    if !approval.paths.is_empty() {
        parts.push(count(approval.paths.len(), "path", "paths"));
    }
    if !approval.hosts.is_empty() {
        parts.push(count(approval.hosts.len(), "site", "sites"));
    }
    if approval
        .command
        .as_deref()
        .is_some_and(|command| !command.trim().is_empty())
    {
        parts.push("command".to_owned());
    }
    parts.join(", ")
}

fn render_approval_card(
    view: &ChatView,
    req: &InputRequest,
    approval: &ApprovalMetadata,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let details_open = view
        .request_draft(&req.request_id)
        .is_some_and(|draft| draft.details_open);
    let mono = |text: String, color| {
        div()
            .w_full()
            .font_family(MONO_FONT_FAMILY)
            .type_size(TYPE_MICRO)
            .text_color(color)
            .child(text)
    };
    let (shared_root, paths) = format_approval_paths(&approval.paths);
    let command = approval
        .command
        .as_deref()
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_owned);
    let summary = approval_details_summary(approval);

    let details = (!summary.is_empty()).then(|| {
        let request_id = req.request_id.clone();
        v_flex()
            .w_full()
            .px(CHOICE_INSET)
            .child(
                disclosure_row(
                    SharedString::from(format!("approval-details-{}", req.request_id)),
                    "Details",
                    div().child(summary.clone()),
                    details_open,
                    &rush,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_request_details(&request_id, cx);
                })),
            )
            .when(details_open, |col| {
                col.child(
                    v_flex()
                        .id(SharedString::from(format!(
                            "approval-details-body-{}",
                            req.request_id
                        )))
                        .w_full()
                        .max_h(px(220.0))
                        .overflow_y_scroll()
                        .pl(DISCLOSURE_INSET)
                        .pb_1()
                        .gap_0p5()
                        .when_some(shared_root.clone(), |col, root| {
                            col.child(mono(format!("in {root}/"), rush.text_subtle))
                        })
                        .children(paths.iter().map(|path| mono(path.clone(), rush.text)))
                        .children(
                            approval
                                .hosts
                                .iter()
                                .map(|host| mono(host.clone(), rush.text)),
                        )
                        .when_some(command.clone(), |col, command| {
                            col.child(div().pt_1().child(mono(command, rush.text)))
                        }),
                )
            })
    });
    let choice = |suffix: &str,
                  label: &str,
                  value: &str,
                  description: Option<String>,
                  cx: &mut Context<ChatView>| {
        let request_id = req.request_id.clone();
        let mut values = serde_json::Map::new();
        values.insert(approval.field_name.clone(), Value::String(value.to_owned()));
        let values = Value::Object(values);
        choice_row(
            SharedString::from(format!("approval-{suffix}-{}", req.request_id)),
            label.to_owned(),
            description.map(SharedString::from),
            false,
            ChoicePick::Answer,
            &rush,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.resolve_input_request(request_id.clone(), Some(values.clone()), cx);
        }))
        .into_any_element()
    };
    let mut rows = vec![choice(
        "allow",
        &approval.allow_label,
        &approval.allow_value,
        approval.scope_note.clone(),
        cx,
    )];
    if let Some((value, label)) = approval
        .allow_once_value
        .as_deref()
        .zip(approval.allow_once_label.as_deref())
    {
        rows.push(choice("once", label, value, None, cx));
    }
    rows.push(choice(
        "deny",
        &approval.deny_label,
        &approval.deny_value,
        None,
        cx,
    ));

    choice_card(
        SharedString::from(format!("approval-card-{}", req.request_id)),
        &rush,
    )
    .child(choice_question(
        approval.summary.clone(),
        approval
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(|reason| SharedString::from(reason.to_owned())),
        &rush,
    ))
    .when_some(approval.warning.clone(), |card, warning| {
        card.child(
            h_flex()
                .w_full()
                .px(CHOICE_INSET)
                .pb_1p5()
                .gap_2()
                .items_start()
                .child(
                    div()
                        .pt(px(5.0))
                        .child(status_dot(DotTone::Attention, &rush)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.attention)
                        .child(warning),
                ),
        )
    })
    .when_some(details, |card, details| card.child(details))
    .children(rows)
    .child(choice_footer(
        "Or reply in chat to allow or deny",
        Vec::new(),
        &rush,
    ))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn closed_details_sum_up_paths_sites_and_command() {
        let approval = ApprovalMetadata {
            kind: crate::models::ApprovalKind::SandboxWiden,
            bot_name: "Ethan".into(),
            summary: "Write".into(),
            reason: None,
            paths: vec!["/a".into(), "/b".into()],
            hosts: vec!["example.com".into()],
            command: Some("python3 x.py".into()),
            warning: None,
            scope_note: None,
            field_name: "answer".into(),
            allow_value: "allow".into(),
            allow_label: "Allow".into(),
            allow_once_value: None,
            allow_once_label: None,
            deny_value: "deny".into(),
            deny_label: "Deny".into(),
        };
        assert_eq!(
            approval_details_summary(&approval),
            "2 paths, 1 site, command"
        );
        let bare = ApprovalMetadata {
            paths: Vec::new(),
            hosts: Vec::new(),
            command: Some("  ".into()),
            ..approval
        };
        assert_eq!(approval_details_summary(&bare), "");
    }
}
