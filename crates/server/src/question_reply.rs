//! A chat message as the answer to the question waiting in its chat: the choice whose label it
//! names, or the user's own words. Questions only show choices; whatever the user would type
//! goes through the chat box and arrives here.

use serde_json::{json, Value};

use rushdino_agent::{InputFieldSpec, InputFieldType, InputRequest, InputRequestResult};
use rushdino_common::Result;

use crate::{
    approval_reply::{strip_enclosing_punctuation, try_resolve_conversation_approval},
    input_request_gate::InputRequestGate,
    state::AppState,
};

/// The answer `text` gives to `request`, when a chat message can answer it: a question, or a
/// paused run by one of its labels. Approvals have their own reading
/// (`crate::approval_reply`); a request for this computer waits for its own buttons.
pub(crate) fn answer_from_chat(request: &InputRequest, text: &str) -> Option<Value> {
    if request.approval.is_some() || request.computer.is_some() {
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

/// Answers what waits in `conversation_id` with the operator's chat message: an approval the
/// message reads as a yes or a no, else the oldest question waiting there. `None` leaves it a
/// normal message. The caller keeps the message in the chat.
pub(crate) async fn answer_waiting_request(
    state: &AppState,
    conversation_id: &str,
    text: &str,
) -> Result<Option<InputRequest>> {
    if let Some((request, _)) =
        try_resolve_conversation_approval(state, conversation_id, text).await?
    {
        return Ok(Some(request));
    }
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

#[cfg(test)]
#[path = "question_reply_tests.rs"]
mod tests;
