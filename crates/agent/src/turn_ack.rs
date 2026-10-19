//! Dino's one-line "on it" reply, saved with the first tool step of a chat turn
//! so the user hears back at once instead of waiting for the whole turn.
use std::{future::Future, sync::Arc, time::Duration};

use chrono::Utc;
use rushdino_common::{
    models::{Message, Role, ToolCall},
    Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};
use tokio::{
    sync::Mutex,
    task::{AbortHandle, JoinHandle},
};
use uuid::Uuid;

use crate::{conversation::ConversationManager, tracing::TraceContext};

const MAX_ACK_CHARS: usize = 160;
const MAX_REQUEST_CHARS: usize = 600;
const ACK_LIMIT: Duration = Duration::from_secs(10);

/// Writes the reply when Dino starts tool work without saying anything.
pub(crate) struct AckWriter {
    pub provider: Arc<Provider>,
    pub model: Option<String>,
    pub trace: Option<Arc<TraceContext>>,
}

pub(crate) struct TurnAck {
    conversation: Arc<ConversationManager>,
    conversation_id: String,
    writer: Option<AckWriter>,
    state: Mutex<AckState>,
}

#[derive(Default)]
struct AckState {
    /// The first real tool step was handled; later steps change nothing.
    shown: bool,
    step_id: Option<String>,
    /// The reply being written, started at the turn's first tool call.
    writing: Option<JoinHandle<Option<String>>>,
    /// Every task this turn started, stopped once the turn has its answer.
    tasks: Vec<AbortHandle>,
}

impl TurnAck {
    pub(crate) fn new(
        conversation: Arc<ConversationManager>,
        conversation_id: String,
        writer: Option<AckWriter>,
    ) -> Self {
        Self {
            conversation,
            conversation_id,
            writer,
            state: Mutex::new(AckState::default()),
        }
    }

    /// Shows the turn's first tool step that has text, or its first real one
    /// with a reply written for it, right away. Writing starts at the first tool
    /// call, even tool discovery, so the reply is ready sooner. A turn
    /// acknowledges once.
    async fn acknowledge(&self, step: &Message, request: &str) -> Result<()> {
        let mut state = self.state.lock().await;
        let Some(calls) = step.tool_calls.as_deref() else {
            return Ok(());
        };
        if state.shown {
            return Ok(());
        }
        let spoken = clean_ack(&step.content).is_some();
        if state.writing.is_none() && !spoken {
            let writing = self.write(request, calls);
            state
                .tasks
                .extend(writing.as_ref().map(JoinHandle::abort_handle));
            state.writing = writing;
        }
        if !spoken && !acts(calls) {
            return Ok(());
        }
        state.shown = true;
        state.step_id = Some(step.id.clone());
        if spoken {
            if let Some(writing) = state.writing.take() {
                writing.abort();
            }
            return save_step(
                &self.conversation,
                &self.conversation_id,
                step,
                &step.content,
            )
            .await;
        }
        let Some(writing) = state.writing.take() else {
            return Ok(());
        };
        let conversation = self.conversation.clone();
        let conversation_id = self.conversation_id.clone();
        let step = step.clone();
        let saving = tokio::spawn(async move {
            let Ok(Some(text)) = writing.await else {
                return;
            };
            if let Err(error) = save_step(&conversation, &conversation_id, &step, &text).await {
                tracing::warn!(error = %error, "turn acknowledgement was not saved");
            }
        });
        state.tasks.push(saving.abort_handle());
        Ok(())
    }

    fn write(&self, request: &str, calls: &[ToolCall]) -> Option<JoinHandle<Option<String>>> {
        let writer = self.writer.as_ref()?;
        let provider = writer.provider.clone();
        let model = writer.model.clone();
        let trace = writer.trace.clone();
        let prompt = ack_prompt(request, calls);
        Some(tokio::spawn(async move {
            let written = crate::tracing::scope::within(
                trace.as_ref(),
                tokio::time::timeout(ACK_LIMIT, write_ack(&provider, model, prompt)),
            )
            .await;
            match written {
                Ok(Ok(text)) => text,
                Ok(Err(error)) => {
                    tracing::warn!(error = %error, "turn acknowledgement failed");
                    None
                }
                Err(_) => None,
            }
        }))
    }

    /// Drops a reply still being written once the turn has its answer.
    pub(crate) async fn finish(&self) {
        let mut state = self.state.lock().await;
        state.writing = None;
        for task in state.tasks.drain(..) {
            task.abort();
        }
    }

    /// Removes the early step after a failed turn, whose tool results are never
    /// stored: a tool call without results would break the next request.
    pub(crate) async fn retract(&self) -> Result<()> {
        self.finish().await;
        let state = self.state.lock().await;
        let Some(id) = state.step_id.as_deref() else {
            return Ok(());
        };
        sqlx::query("DELETE FROM messages WHERE id=? AND conversation_id=?")
            .bind(id)
            .bind(&self.conversation_id)
            .execute(self.conversation.pool().as_ref())
            .await?;
        Ok(())
    }
}

tokio::task_local! {
    static TURN_ACK: Arc<TurnAck>;
}

/// Runs a chat turn whose first tool step reaches the user right away.
pub(crate) async fn within<F: Future>(ack: Arc<TurnAck>, future: F) -> F::Output {
    TURN_ACK.scope(ack, future).await
}

/// Acknowledges the user's `request` with `step`, the turn's newest tool-calling message.
pub(crate) async fn acknowledge(step: &Message, request: &str) {
    let Ok(ack) = TURN_ACK.try_with(Arc::clone) else {
        return;
    };
    if let Err(error) = ack.acknowledge(step, request).await {
        tracing::warn!(error = %error, "turn acknowledgement was not saved");
    }
}

/// Tool discovery alone is not an action the user needs to hear about.
fn acts(calls: &[ToolCall]) -> bool {
    calls.iter().any(|call| call.name != "tool_search")
}

async fn write_ack(
    provider: &Provider,
    model: Option<String>,
    prompt: String,
) -> Result<Option<String>> {
    let response = crate::tracing::traced::chat(
        provider,
        ChatRequest {
            messages: vec![Message::new(Uuid::new_v4().to_string(), Role::User, prompt)],
            tools: None,
            temperature: Some(0.3),
            max_tokens: Some(80),
            model,
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
        },
        crate::tracing::Purpose::TurnAck,
        None,
    )
    .await?;
    Ok(clean_ack(&response.content))
}

fn ack_prompt(request: &str, calls: &[ToolCall]) -> String {
    let tools = calls
        .iter()
        .map(|call| call.name.as_str())
        .filter(|name| *name != "tool_search")
        .collect::<Vec<_>>();
    let using = if tools.is_empty() {
        String::new()
    } else {
        format!(" with these tools: {}", tools.join(", "))
    };
    format!(
        "You are Dino, the user's assistant. You are starting work on the user's message{using}. \
         Write the one short sentence you send first so the user knows you are on it, like a \
         colleague replying by chat (for example \"Để mình tìm trên web nhé.\"). Say what you \
         are about to do, not the result, and do not answer the message. Write in the same \
         language as the user's message. Reply with that one sentence only.\n\n\
         User's message:\n{}",
        truncate(request.trim(), MAX_REQUEST_CHARS),
    )
}

/// The first sentence of `raw`, without wrapping quotes, capped in length.
fn clean_ack(raw: &str) -> Option<String> {
    let line = raw.trim().lines().next()?.trim();
    let line = line
        .trim_matches(|c| matches!(c, '"' | '“' | '”' | '\'' | '`'))
        .trim();
    let line = first_sentence(line).trim_end_matches(['"', '”', '\'']);
    (!line.is_empty()).then(|| truncate(line, MAX_ACK_CHARS))
}

/// Text up to the first sentence end: `.`, `!`, `?` or `…` before a space, the
/// end, or a new sentence glued on ("nhé.Theo"); "1.25" is not an end.
fn first_sentence(text: &str) -> &str {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        let ends = chars
            .peek()
            .is_none_or(|(_, next)| next.is_whitespace() || next.is_uppercase() || *next == '[');
        if ends {
            return &text[..at + c.len_utf8()];
        }
    }
    text
}

fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// Saves `step` showing `text`, or fills in its text when the turn already
/// saved it empty. The turn's final save skips a message that already exists.
async fn save_step(
    conversation: &ConversationManager,
    conversation_id: &str,
    step: &Message,
    text: &str,
) -> Result<()> {
    let message = Message {
        content: text.to_owned(),
        ..step.clone()
    };
    let mut tx = conversation.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !conversation
        .insert_message(&mut tx, conversation_id, &message, true)
        .await?
    {
        sqlx::query(
            "UPDATE messages SET content=? WHERE id=? AND conversation_id=? AND content=''",
        )
        .bind(text)
        .bind(&step.id)
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
        .bind(Utc::now().to_rfc3339())
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "turn_ack_tests.rs"]
mod tests;
