//! A chat message as the answer to the question waiting in its chat: the choice whose label it
//! names, or the user's own words. Questions only show choices; whatever the user would type
//! goes through the chat box and arrives here.

use serde_json::{json, Value};

use rushdino_agent::{InputFieldSpec, InputFieldType, InputRequest, InputRequestResult};
use rushdino_common::Result;

use crate::{input_request_gate::InputRequestGate, state::AppState};

/// The answer `text` gives to `request`, when a chat message can answer it: a question, or a
/// paused run by one of its labels. A request for this computer waits for its own buttons.
pub(crate) fn answer_from_chat(request: &InputRequest, text: &str) -> Option<Value> {
    if request.computer.is_some() {
        return None;
    }
    let [field] = request.payload.spec.fields.as_slice() else {
        return None;
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let picked = named_choice(field, text);
    if request.paused.is_some() {
        // Keep going and Stop here change what a routine does: only their own words answer.
        return picked.map(|value| json!({ field.name.clone(): value }));
    }
    let answer = picked.unwrap_or_else(|| text.to_owned());
    let value = match field.field_type {
        InputFieldType::Multiselect => json!([answer]),
        _ => json!(answer),
    };
    Some(json!({ field.name.clone(): value }))
}

/// The value of the choice `text` names by its label or value, ignoring case and the quotes
/// or full stop around it.
fn named_choice(field: &InputFieldSpec, text: &str) -> Option<String> {
    let said = strip_enclosing_punctuation(text).to_lowercase();
    field
        .options
        .iter()
        .find(|option| {
            option.label.trim().to_lowercase() == said || option.value.to_lowercase() == said
        })
        .map(|option| option.value.clone())
}

/// Answers the oldest request in `conversation_id` that `text` answers, and returns it.
pub(crate) fn try_answer_question(
    gate: &InputRequestGate,
    conversation_id: &str,
    text: &str,
) -> Result<Option<InputRequest>> {
    let pending = gate.list_pending_for_conversation(conversation_id);
    let Some((request, values)) = pending
        .iter()
        .find_map(|request| answer_from_chat(request, text).map(|values| (request, values)))
    else {
        return Ok(None);
    };
    gate.resolve(&request.request_id, InputRequestResult::submitted(values))
        .map(Some)
}

/// Answers the oldest question waiting in `conversation_id` with the operator's chat message.
/// `None` leaves it a normal message. The caller keeps the message in the chat.
pub(crate) async fn answer_waiting_request(
    state: &AppState,
    conversation_id: &str,
    text: &str,
) -> Result<Option<InputRequest>> {
    let answered = try_answer_question(&state.input_gate, conversation_id, text)?;
    if let Some(request) = &answered {
        let _ = state
            .runtime_logs
            .insert(
                "info",
                "input_request",
                "question answered via chat reply",
                Some(json!({
                    "requestId": request.request_id,
                    "runId": request.run_id,
                    "conversationId": request.conversation_id,
                    "via": "chat_reply",
                })),
            )
            .await;
    }
    Ok(answered)
}

/// `text` without the quotes, guillemets or full stop around it.
fn strip_enclosing_punctuation(mut text: &str) -> &str {
    loop {
        let trimmed = text
            .trim()
            .trim_end_matches(['.', '!', ',', ';', ':'])
            .trim();
        let unwrapped = trimmed
            .strip_prefix("<<")
            .and_then(|s| s.strip_suffix(">>"))
            .or_else(|| trimmed.strip_prefix('«').and_then(|s| s.strip_suffix('»')))
            .or_else(|| trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
            .or_else(|| {
                trimmed
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .or_else(|| trimmed.strip_prefix('“').and_then(|s| s.strip_suffix('”')))
            .or_else(|| trimmed.strip_prefix('‘').and_then(|s| s.strip_suffix('’')));
        match unwrapped {
            Some(inner) => text = inner,
            None => return trimmed,
        }
    }
}

#[cfg(test)]
#[path = "question_reply_tests.rs"]
mod tests;
