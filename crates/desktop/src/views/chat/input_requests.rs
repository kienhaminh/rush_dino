//! What waits on the person in a chat, drawn as one choice card in a message from the bot that
//! asks: a bot's question, a paused routine, a connector's question, a request for this
//! computer. The card offers choices only; anything the person would type goes through the chat
//! box, which the server takes as the answer.

use std::collections::HashSet;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_component::{Disableable as _, h_flex};
use serde_json::Value;

use crate::models::{InputFieldSpec, InputFieldType, InputRequest};
use crate::theme::{
    ChoicePick, DotTone, RushTheme, TYPE_EYEBROW, ThemeButton, TypeScale as _, choice_card,
    choice_footer, choice_question, choice_row, ghost_button, primary_button, secondary_button,
    status_dot,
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
        .paused
        .as_ref()
        .map(|paused| paused.bot_name.clone())
        .or_else(|| agent.map(|agent| agent.name.trim().to_owned()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Dino".to_owned());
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
