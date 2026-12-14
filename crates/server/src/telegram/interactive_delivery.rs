//! Single-message Telegram sends and edits, with a delivery receipt for the caller.
use super::{
    client::{delivery_request_error, parse_delivery_response},
    TelegramManager, TELEGRAM_MAX_MESSAGE_CHARS,
};
use crate::channels::platform::DeliveryError;

impl TelegramManager {
    pub(super) async fn set_interactive_pin(
        &self,
        bot_id: &str,
        account: u64,
        chat: &str,
        message: &str,
        pin: bool,
    ) -> std::result::Result<(), DeliveryError> {
        let token = self.interactive_token(bot_id, account)?;
        let mut body = serde_json::json!({"chat_id": parse_id(chat, false)?, "message_id": parse_id(message, true)?});
        let method = if pin {
            body["disable_notification"] = serde_json::json!(true);
            "pinChatMessage"
        } else {
            "unpinChatMessage"
        };
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/{method}"))
            .json(&body)
            .send()
            .await
            .map_err(delivery_request_error)?;
        let success: bool = parse_delivery_response(response).await?;
        if !success {
            return Err(DeliveryError::Permanent(
                "Telegram did not confirm the pin action".into(),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn send_interactive_poll(
        &self,
        bot_id: &str,
        account: u64,
        chat: &str,
        thread: &str,
        question: &str,
        options: &[String],
    ) -> std::result::Result<String, DeliveryError> {
        if question.trim().is_empty()
            || question.chars().count() > 300
            || !(2..=10).contains(&options.len())
            || options
                .iter()
                .any(|s| s.trim().is_empty() || s.chars().count() > 100)
        {
            return Err(DeliveryError::Permanent("invalid Telegram poll".into()));
        }
        self.check_outgoing_text(question)?;
        for option in options {
            self.check_outgoing_text(option)?;
        }
        self.check_outgoing_text(&format!("{}\n{}", question, options.join("\n")))?;
        let token = self.interactive_token(bot_id, account)?;
        let mut body = serde_json::json!({"chat_id": parse_id(chat, false)?, "question": question,
            "options": options.iter().map(|text| serde_json::json!({"text":text})).collect::<Vec<_>>(), "is_anonymous": true});
        if !thread.is_empty() {
            body["message_thread_id"] = serde_json::json!(parse_id(thread, true)?);
        }
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/sendPoll"))
            .json(&body)
            .send()
            .await
            .map_err(delivery_request_error)?;
        let sent: serde_json::Value = parse_delivery_response(response).await?;
        let id = sent
            .get("message_id")
            .and_then(|v| v.as_i64())
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                DeliveryError::Permanent("Telegram may have delivered the poll without a valid message ID; do not retry blindly".into())
            })?;
        Ok(id.to_string())
    }

    fn interactive_token(
        &self,
        bot_id: &str,
        account: u64,
    ) -> std::result::Result<String, DeliveryError> {
        let token = self
            .get_bot_token(bot_id)
            .map_err(|_| DeliveryError::Permanent("could not load Telegram credentials".into()))?
            .ok_or_else(|| DeliveryError::Permanent("Telegram account is unavailable".into()))?;
        if token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            != Some(account)
        {
            return Err(DeliveryError::Permanent(
                "Telegram account changed before delivery".into(),
            ));
        }
        Ok(token)
    }

    fn interactive_text(&self, text: &str) -> std::result::Result<String, DeliveryError> {
        self.check_outgoing_text(text)?;
        let rendered = if text.contains('|') && text.contains('\n') {
            super::table_text::render_tables(text)
        } else {
            text.to_owned()
        };
        if rendered.trim().is_empty() || rendered.chars().count() > TELEGRAM_MAX_MESSAGE_CHARS {
            return Err(DeliveryError::Permanent(
                "invalid Telegram message text length".into(),
            ));
        }
        self.check_outgoing_text(&rendered)?;
        Ok(rendered)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn send_interactive_text(
        &self,
        bot_id: &str,
        account: u64,
        chat: &str,
        thread: &str,
        reply: Option<&str>,
        text: &str,
    ) -> std::result::Result<String, DeliveryError> {
        let text = self.interactive_text(text)?;
        let token = self.interactive_token(bot_id, account)?;
        let chat = parse_id(chat, false)?;
        let mut body = serde_json::json!({"chat_id": chat, "text": text});
        if !thread.is_empty() {
            body["message_thread_id"] = serde_json::json!(parse_id(thread, true)?);
        }
        if let Some(reply) = reply {
            body["reply_parameters"] = serde_json::json!({"message_id": parse_id(reply, true)?, "allow_sending_without_reply": false});
        }
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/sendMessage"))
            .json(&body)
            .send()
            .await
            .map_err(delivery_request_error)?;
        let sent: serde_json::Value = parse_delivery_response(response).await?;
        let id = sent
            .get("message_id")
            .and_then(|v| v.as_i64())
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                DeliveryError::Permanent("Telegram may have delivered the message without a valid message ID; do not retry blindly".into())
            })?;
        Ok(id.to_string())
    }

    pub(super) async fn edit_interactive_text(
        &self,
        bot_id: &str,
        account: u64,
        chat: &str,
        message: &str,
        text: &str,
    ) -> std::result::Result<(), DeliveryError> {
        let text = self.interactive_text(text)?;
        let token = self.interactive_token(bot_id, account)?;
        let body = serde_json::json!({"chat_id": parse_id(chat, false)?, "message_id": parse_id(message, true)?, "text": text});
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/editMessageText"))
            .json(&body)
            .send()
            .await
            .map_err(delivery_request_error)?;
        let edited: serde_json::Value = parse_delivery_response(response).await?;
        if edited.get("message_id").and_then(|v| v.as_i64()) != Some(parse_id(message, true)?) {
            return Err(DeliveryError::Permanent(
                "Telegram edit response had no matching message ID".into(),
            ));
        }
        Ok(())
    }
}

fn parse_id(raw: &str, positive: bool) -> std::result::Result<i64, DeliveryError> {
    raw.parse::<i64>()
        .ok()
        .filter(|id| if positive { *id > 0 } else { *id != 0 })
        .ok_or_else(|| DeliveryError::Permanent("invalid Telegram identifier".into()))
}
