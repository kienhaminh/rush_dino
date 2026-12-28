//! A chat message as the answer to the question waiting in its chat: the choice whose label it
//! names, or the user's own words. Questions only show choices; whatever the user would type
//! goes through the chat box and arrives here.

use serde_json::{json, Value};

use rushdino_agent::{InputFieldSpec, InputFieldType, InputRequest, InputRequestResult};
use rushdino_common::{AppError, Result};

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

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Reply {
    Main { run_id: String, session_id: String },
    Peer(rushdino_agent::DirectMessageReceipt),
}

struct Answer {
    request: InputRequest,
    generation: uuid::Uuid,
    values: Value,
}

fn select_answer(
    gate: &InputRequestGate,
    conversation_id: &str,
    run_id: Option<&str>,
    question_id: Option<&str>,
    text: &str,
) -> Result<Option<Answer>> {
    let mut candidates = gate
        .chat_candidates(conversation_id)
        .into_iter()
        .filter(|(q, _)| run_id.is_none_or(|id| q.run_id.as_deref() == Some(id)))
        .filter(|(q, _)| question_id.is_none_or(|id| q.request_id == id))
        .filter_map(|(request, generation)| {
            let values = answer_from_chat(&request, text)?;
            Some(Answer {
                request,
                generation,
                values,
            })
        });
    let first = candidates.next();
    if candidates.next().is_some() {
        return Err(ambiguous());
    }
    if question_id.is_some() && first.is_none() {
        return Err(AppError::Conflict(
            "That question is no longer available in this chat.".into(),
        ));
    }
    if let Some(answer) = &first {
        rushdino_agent::input_validation::validate_input_values(
            &answer.request.payload.spec,
            &answer.values,
        )?;
    }
    Ok(first)
}

#[derive(serde::Serialize)]
pub(crate) enum Target<'a> {
    Peer(&'a str),
    Start(&'a crate::run_operations::StartRunInput),
    Steer(&'a str),
}

/// Freeze the first routing decision under the same writer lock as run admission.
/// Ordinary retries go back to their existing idempotent endpoint, even if a new
/// question has appeared. An interrupted handoff is never retried as new input.
pub(crate) async fn route(
    state: &AppState,
    target: Target<'_>,
    conversation_id: &str,
    request_id: &str,
    question_id: Option<&str>,
    text: &str,
) -> Result<Option<Reply>> {
    use sqlx::Row;
    if request_id.trim().is_empty() || request_id.len() > 256 || text.trim().is_empty() {
        return Err(AppError::Validation(
            "A message and a requestId of at most 256 bytes are required".into(),
        ));
    }
    crate::input_guard::validate_inbound_text(text)?;
    let owner = crate::run_operations::logical_owner(&state.operator.principal().id);
    let digest = rushdino_common::digest::sha256_hex(
        json!([&target, conversation_id, question_id, text]).to_string(),
    );
    let mut tx = state.pool().begin_with("BEGIN IMMEDIATE").await?;
    let steering = match target {
        Target::Steer(id) => {
            Some(rushdino_agent::AgentEngine::operator_steering_target(&mut tx, id).await?)
        }
        _ => None,
    };
    if let Some(row) = sqlx::query("SELECT digest,disposition,response_json FROM direct_chat_receipts WHERE owner=? AND request_id=?")
        .bind(&owner).bind(request_id).fetch_optional(&mut *tx).await? {
        if row.get::<&str,_>("digest") != digest {
            return Err(AppError::Conflict("requestId already used for a different message".into()));
        }
        return match row.get::<&str,_>("disposition") {
            "ordinary" => Ok(None),
            "delivered" => serde_json::from_str(row.get("response_json")).map(Some)
                .map_err(|_| AppError::Conflict("The saved reply is unavailable".into())),
            "expired" => Err(AppError::Conflict("The question expired. Check the chat before replying.".into())),
            _ => Err(AppError::Conflict("Reply delivery is unconfirmed. Check the chat before replying.".into())),
        };
    }
    let prior: bool = match target {
        Target::Peer(_) => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM peer_assignment_receipts WHERE request_id=?1
            UNION ALL SELECT 1 FROM runtime_run_command_admissions WHERE logical_owner='desktop-direct' AND request_id=?1)")
            .bind(request_id).fetch_one(&mut *tx).await?,
        Target::Start(_) => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_run_command_admissions WHERE logical_owner=? AND request_id=?)")
            .bind(&owner).bind(request_id).fetch_one(&mut *tx).await?,
        Target::Steer(id) => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM run_steering WHERE run_id=? AND request_id=?)")
            .bind(id).bind(request_id).fetch_one(&mut *tx).await?,
    };
    if prior {
        return if question_id.is_none() {
            Ok(None)
        } else {
            Err(AppError::Conflict("requestId has already been used".into()))
        };
    }
    if let Some(target) = steering {
        if target.writable_conversation()? != conversation_id {
            return Err(AppError::Conflict("The run changed conversations".into()));
        }
    }
    let run_id = match target {
        Target::Steer(id) => Some(id),
        _ => None,
    };
    let peer = match target {
        Target::Peer(id) => Some(id),
        _ => None,
    };
    // A steering request is bound to its own run. Durable tasks have no live input run.
    if run_id.is_none() {
        let questions: Vec<String> = sqlx::query_scalar(
            "SELECT question_id FROM operator_task_questions
             WHERE json_extract(origin,'$.channel')='desktop'
             AND json_extract(origin,'$.conversationId')=?
             AND json_extract(origin,'$.requesterId')='local'",
        )
        .bind(conversation_id)
        .fetch_all(&mut *tx)
        .await?;
        if let Some(id) = question_id.filter(|id| questions.iter().any(|q| q == id)) {
            if state.input_gate.has_pending(id) {
                return Err(ambiguous());
            }
            let bot = match peer {
                Some(id) => id.to_owned(),
                None => state.engine()?.agent_manager().get_main().id,
            };
            let origin = rushdino_agent::tasks::TaskOrigin {
                channel: "desktop".into(),
                account_id: None,
                thread_id: None,
                requester_id: "local".into(),
                conversation_id: conversation_id.into(),
                reply_bot_id: bot,
                source_message_id: request_id.into(),
            };
            rushdino_agent::tasks::TaskStore::answer_in(&mut tx, &origin, id, text.trim()).await?;
            let reply =
                record_reply(state, &mut tx, peer, conversation_id, text.trim(), None).await?;
            sqlx::query("INSERT INTO direct_chat_receipts(owner,request_id,digest,disposition,question_id,response_json) VALUES(?,?,?,'delivered',?,?)")
                .bind(owner).bind(request_id).bind(digest).bind(id).bind(json!(&reply).to_string()).execute(&mut *tx).await?;
            tx.commit().await?;
            state
                .runtime
                .agent_runtime()
                .commit_notifier()
                .notify_conversation(conversation_id);
            rushdino_agent::engine::task_runtime::signal();
            return Ok(Some(reply));
        }
        if question_id.is_none() && !questions.is_empty() {
            let competing_live = state
                .input_gate
                .chat_candidates(conversation_id)
                .iter()
                .any(|(q, _)| answer_from_chat(q, text).is_some());
            let brief = strip_enclosing_punctuation(text).to_lowercase();
            if competing_live
                || (questions.len() > 1
                    && matches!(
                        brief.as_str(),
                        "ok" | "okay"
                            | "yes"
                            | "no"
                            | "sure"
                            | "được"
                            | "ừ"
                            | "có"
                            | "không"
                            | "đồng ý"
                            | "👍"
                    ))
            {
                return Err(ambiguous());
            }
        }
    }
    let answer = select_answer(
        &state.input_gate,
        conversation_id,
        run_id,
        question_id,
        text,
    )?;
    let generation = answer.as_ref().map(|a| a.generation.to_string());
    let inserted = sqlx::query("INSERT INTO direct_chat_receipts(owner,request_id,digest,disposition,question_id,generation) VALUES(?,?,?,?,?,?) ON CONFLICT(generation) DO NOTHING")
        .bind(owner).bind(request_id).bind(digest)
        .bind(if answer.is_some() {"prepared"} else {"ordinary"})
        .bind(answer.as_ref().map(|a| &a.request.request_id)).bind(&generation)
        .execute(&mut *tx).await?;
    if inserted.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "This question already has a reply in progress".into(),
        ));
    }
    tx.commit().await?;
    let Some(answer) = answer else {
        return Ok(None);
    };
    let peer = peer.map(str::to_owned);
    let state = state.clone();
    let message = text.trim().to_owned();
    // Keep the handoff alive even if the POST disconnects.
    tokio::spawn(async move { deliver(&state, answer, peer, &message).await })
        .await
        .map_err(|_| AppError::Conflict("Reply delivery is unconfirmed".into()))?
        .map(Some)
}

async fn deliver(
    state: &AppState,
    answer: Answer,
    peer: Option<String>,
    message: &str,
) -> Result<Reply> {
    let request = answer.request;
    let generation = answer.generation.to_string();
    if let Err(error) = state
        .input_gate
        .submit_chat_answer(
            &request.request_id,
            answer.generation,
            InputRequestResult::submitted(answer.values),
        )
        .await
    {
        sqlx::query("UPDATE direct_chat_receipts SET disposition='expired' WHERE generation=? AND disposition='prepared'")
            .bind(generation).execute(state.pool().as_ref()).await?;
        return Err(error);
    }
    let mut tx = state.pool().begin_with("BEGIN IMMEDIATE").await?;
    let conversation = &request.conversation_id;
    let reply = record_reply(
        state,
        &mut tx,
        peer.as_deref(),
        conversation,
        message,
        Some(&request),
    )
    .await?;
    let updated = sqlx::query("UPDATE direct_chat_receipts SET disposition='delivered',response_json=? WHERE generation=? AND disposition='prepared'")
        .bind(json!(&reply).to_string()).bind(generation).execute(&mut *tx).await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict("Reply delivery is unconfirmed".into()));
    }
    tx.commit().await?;
    state
        .runtime
        .agent_runtime()
        .commit_notifier()
        .notify_conversation(conversation);
    Ok(reply)
}

async fn record_reply(
    state: &AppState,
    tx: &mut sqlx::SqliteConnection,
    peer: Option<&str>,
    conversation: &str,
    message: &str,
    request: Option<&InputRequest>,
) -> Result<Reply> {
    Ok(if let Some(peer) = peer {
        Reply::Peer(
            state
                .engine()?
                .record_handled_direct_operator_message(tx, peer, message)
                .await?,
        )
    } else {
        let messages = rushdino_agent::conversation::ConversationManager::new(state.pool());
        let entry = rushdino_common::models::Message::new(
            uuid::Uuid::new_v4().to_string(),
            rushdino_common::models::Role::User,
            message,
        );
        messages
            .insert_message(tx, conversation, &entry, false)
            .await?;
        sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
            .bind(entry.created_at.to_rfc3339())
            .bind(conversation)
            .execute(&mut *tx)
            .await?;
        Reply::Main {
            run_id: request
                .and_then(|r| r.run_id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            session_id: request.map_or_else(|| conversation.to_owned(), |r| r.session_id.clone()),
        }
    })
}

fn ambiguous() -> AppError {
    AppError::Conflict("Several questions are waiting. Select a question before replying.".into())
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
