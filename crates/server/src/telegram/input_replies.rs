//! A Telegram run that needs input asks in its chat in plain text; the next message from the
//! same user in that chat (and topic) answers it instead of starting a new run.

use std::sync::Arc;

use serde_json::{json, Value};

use rushdino_agent::{InputFieldSpec, InputFieldType, InputRequest, InputRequestSpec};
use rushdino_common::{AppError, Result};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use super::{
    storage::{InboxRecord, UpdateReceipt},
    Admission, TelegramGateway,
};

/// `(bot_id, chat_id, topic, user_id)`: only this sender in this chat and topic answers.
pub(super) type WaitKey = (i64, i64, i64, i64);

#[derive(Clone)]
pub(super) struct InputWait {
    request_id: String,
    /// The update whose run asked.
    update_id: i64,
}

fn wait_key(update: &InboxRecord) -> WaitKey {
    let topic = if update.is_group() {
        update.message_thread_id.unwrap_or_default()
    } else {
        0
    };
    (update.bot_id, update.chat_id, topic, update.user_id)
}

impl TelegramGateway {
    /// Sends the question of `request` to the chat of `update` and waits there for the answer.
    pub(super) async fn ask_in_chat(
        &self,
        update: &InboxRecord,
        request: &InputRequest,
        token: Option<&str>,
    ) {
        self.input_waits
            .lock()
            .expect("Telegram input wait lock poisoned")
            .insert(
                wait_key(update),
                InputWait {
                    request_id: request.request_id.clone(),
                    update_id: update.update_id,
                },
            );
        let text = question_text(&request.payload.spec);
        if let Err(error) = self
            .enqueue_if_allowed(
                update,
                &format!("input:{}", request.request_id),
                &text,
                token,
            )
            .await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to queue Telegram question");
        }
    }

    /// Stops waiting for answers to the run of `update`.
    pub(super) fn stop_waiting(&self, update: &InboxRecord) {
        let mut waits = self
            .input_waits
            .lock()
            .expect("Telegram input wait lock poisoned");
        let key = wait_key(update);
        if waits
            .get(&key)
            .is_some_and(|wait| wait.update_id == update.update_id)
        {
            waits.remove(&key);
        }
    }

    /// Answers the question waiting in the chat of `update` with its text. Returns `false`
    /// when nothing there waits for this sender, the wait went stale, or the message must
    /// take the normal path (paused gateway or a failed safety check).
    pub(super) async fn answer_waiting_input(
        self: &Arc<Self>,
        update: &InboxRecord,
    ) -> Result<bool> {
        let key = wait_key(update);
        let waiting = self
            .input_waits
            .lock()
            .expect("Telegram input wait lock poisoned")
            .get(&key)
            .cloned();
        let Some(wait) = waiting.filter(|wait| wait.update_id != update.update_id) else {
            return Ok(false);
        };
        if !matches!(self.dispatch_admission(update).await, Admission::Allowed)
            || check_body_size(update.text.len()).is_err()
            || scan_prompt_injection(&update.text).taint >= TaintLevel::Malicious
        {
            return Ok(false);
        }
        {
            let mut waits = self
                .input_waits
                .lock()
                .expect("Telegram input wait lock poisoned");
            if waits
                .get(&key)
                .is_none_or(|current| current.request_id != wait.request_id)
            {
                return Ok(false);
            }
            waits.remove(&key);
        }
        let Some(spec) = self
            .input_gate
            .list_pending()
            .await
            .into_iter()
            .find(|request| request.request_id == wait.request_id)
            .map(|request| request.payload.spec)
        else {
            return Ok(false);
        };
        let request = match self
            .input_gate
            .answer_in_words(&wait.request_id, reply_values(&spec, &update.text))
            .await
        {
            Ok(request) => request,
            Err(AppError::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        self.acknowledge(update).await;
        let receipt = UpdateReceipt::new(self.pool.as_ref(), update);
        receipt
            .dispatching(&request.conversation_id, "input_reply")
            .await?;
        receipt.finish("completed").await?;
        Ok(true)
    }
}

/// The question as one plain message: the agent's wording, then the fields and choices.
pub(super) fn question_text(spec: &InputRequestSpec) -> String {
    let mut text = spec.title.trim().to_owned();
    if let Some(description) = spec
        .description
        .as_deref()
        .map(str::trim)
        .filter(|description| !description.is_empty())
    {
        text.push_str("\n\n");
        text.push_str(description);
    }
    match spec.fields.as_slice() {
        [field] => {
            if !field.options.is_empty() {
                text.push('\n');
                for (index, option) in field.options.iter().enumerate() {
                    text.push_str(&format!("\n{}. {}", index + 1, option.label));
                }
            }
        }
        fields => {
            text.push('\n');
            for field in fields {
                text.push_str(&format!("\n- {}", field.label));
                if !field.options.is_empty() {
                    let labels: Vec<_> = field
                        .options
                        .iter()
                        .map(|option| option.label.as_str())
                        .collect();
                    text.push_str(&format!(" ({})", labels.join(", ")));
                }
            }
        }
    }
    text
}

/// Reads a free-text reply into values for `spec`. A single field gets the reply under its
/// name, as the chosen option or yes/no when it reads as one; a form gets it as `reply`.
pub(super) fn reply_values(spec: &InputRequestSpec, reply: &str) -> Value {
    let reply = reply.trim();
    let [field] = spec.fields.as_slice() else {
        return json!({ "reply": reply });
    };
    let value = match field.field_type {
        InputFieldType::Select | InputFieldType::Radio => option_value(field, reply)
            .map(Value::from)
            .unwrap_or_else(|| Value::from(reply)),
        InputFieldType::Multiselect => {
            let chosen: Option<Vec<_>> = reply
                .split([',', '\n'])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(|part| option_value(field, part))
                .collect();
            match chosen {
                Some(values) if !values.is_empty() => json!(values),
                _ => Value::from(reply),
            }
        }
        InputFieldType::Boolean | InputFieldType::Checkbox => match yes_no(reply) {
            Some(answer) => Value::Bool(answer),
            None => Value::from(reply),
        },
        InputFieldType::Number => reply
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| reply.parse::<f64>().map(Value::from))
            .unwrap_or_else(|_| Value::from(reply)),
        InputFieldType::Text | InputFieldType::Textarea | InputFieldType::Date => {
            Value::from(reply)
        }
    };
    json!({ field.name.as_str(): value })
}

/// The option a reply names by its number, label or value.
fn option_value(field: &InputFieldSpec, reply: &str) -> Option<String> {
    let reply = reply.trim().trim_end_matches(['.', '!']);
    if let Ok(index) = reply.parse::<usize>() {
        return field
            .options
            .get(index.checked_sub(1)?)
            .map(|option| option.value.clone());
    }
    field
        .options
        .iter()
        .find(|option| {
            option.label.eq_ignore_ascii_case(reply) || option.value.eq_ignore_ascii_case(reply)
        })
        .map(|option| option.value.clone())
}

fn yes_no(reply: &str) -> Option<bool> {
    match reply
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase()
        .as_str()
    {
        "yes" | "y" | "true" | "ok" | "okay" => Some(true),
        "no" | "n" | "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[path = "input_replies_tests.rs"]
mod tests;
