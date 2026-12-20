use std::time::Duration;

use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::channels::DeliveryError;

use super::TelegramManager;

pub(super) const TELEGRAM_API_DEFAULT_BASE: &str = "https://api.telegram.org";
pub(crate) const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4000;

#[derive(Debug, Deserialize)]
struct TelegramResponseParameters {
    #[serde(default)]
    retry_after: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct TelegramApiResponse<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<i64>,
    #[serde(default)]
    parameters: Option<TelegramResponseParameters>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TelegramBotIdentity {
    #[serde(default)]
    pub id: Option<i64>,
    pub username: Option<String>,
    pub first_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUpdate {
    pub update_id: i64,
    pub message: Option<TelegramMessage>,
    #[serde(default)]
    pub callback_query: Option<TelegramCallbackQuery>,
    #[serde(default)]
    pub my_chat_member: Option<TelegramChatMemberUpdated>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramCallbackQuery {
    pub id: String,
    pub from: TelegramUser,
    #[serde(default)]
    pub message: Option<TelegramMessage>,
    #[serde(default)]
    pub data: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChatMemberUpdated {
    pub chat: TelegramChat,
    pub from: Option<TelegramUser>,
    pub old_chat_member: Option<TelegramChatMember>,
    pub new_chat_member: TelegramChatMember,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChatMember {
    pub status: String,
    #[serde(default)]
    pub is_member: Option<bool>,
}

impl TelegramChatMember {
    pub fn is_present(&self) -> Option<bool> {
        match self.status.as_str() {
            "creator" | "administrator" | "member" => Some(true),
            "restricted" => self.is_member,
            "left" | "kicked" => Some(false),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramMessage {
    #[serde(default)]
    pub message_id: i64,
    #[serde(default)]
    pub message_thread_id: Option<i64>,
    #[serde(default)]
    pub is_topic_message: bool,
    pub chat: TelegramChat,
    pub from: Option<TelegramUser>,
    #[serde(default)]
    pub sender_chat: Option<serde_json::Value>,
    pub text: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub document: Option<TelegramFile>,
    #[serde(default)]
    pub photo: Option<Vec<TelegramFile>>,
    #[serde(default)]
    pub voice: Option<TelegramFile>,
    #[serde(default)]
    pub audio: Option<TelegramFile>,
    #[serde(default)]
    pub video: Option<TelegramFile>,
    #[serde(default)]
    pub animation: Option<TelegramFile>,
    #[serde(default)]
    pub video_note: Option<TelegramFile>,
    #[serde(default)]
    pub sticker: Option<TelegramSticker>,
    pub forward_origin: Option<serde_json::Value>,
    #[serde(default)]
    pub reply_to_message: Option<Box<TelegramMessage>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramFile {
    pub file_id: String,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramSticker {
    pub file_id: String,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub is_animated: bool,
    #[serde(default)]
    pub is_video: bool,
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<TelegramFile>,
}

impl TelegramMessage {
    pub(super) fn is_human(&self) -> bool {
        self.sender_chat.is_none() && self.from.as_ref().is_some_and(|sender| !sender.is_bot)
    }

    pub(super) fn human_text(&self) -> Option<&str> {
        if !self.is_human() {
            return None;
        }
        self.text
            .as_deref()
            .or(self.caption.as_deref())
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub chat_type: String,
    pub username: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUser {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub is_bot: bool,
    pub username: Option<String>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
}

impl TelegramUser {
    /// The name people see: first and last name, else the username.
    pub fn display_name(&self) -> String {
        let name = [self.first_name.as_deref(), self.last_name.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if name.is_empty() {
            self.username.clone().unwrap_or_else(|| self.id.to_string())
        } else {
            name
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct SentMessage {
    message_id: i64,
}

/// Where an outgoing Telegram message goes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TelegramTarget {
    pub chat_id: i64,
    pub thread_id: Option<i64>,
    pub reply_to: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum MembershipCheck {
    Present,
    Absent,
    DeletedGroup,
    SkipChat,
    Backoff,
}

impl TelegramManager {
    pub(super) async fn own_membership(
        &self,
        token: &str,
        chat_id: i64,
        user_id: i64,
    ) -> MembershipCheck {
        let base = self.api_base.read().await.clone();
        let member_request = self
            .client
            .post(format!("{base}/bot{token}/getChatMember"))
            .json(&serde_json::json!({"chat_id": chat_id, "user_id": user_id}));
        let membership = match Self::check_group_access::<TelegramChatMember>(member_request).await
        {
            Ok(member) => match member.is_present() {
                Some(true) => MembershipCheck::Present,
                Some(false) => MembershipCheck::Absent,
                None => MembershipCheck::SkipChat,
            },
            Err(outcome @ (MembershipCheck::SkipChat | MembershipCheck::Absent)) => outcome,
            Err(outcome) => return outcome,
        };
        // Telegram can still expose the bot's old member record for a deleted basic group.
        // Reading its member count checks whether the group is still active.
        let count_request = self
            .client
            .post(format!("{base}/bot{token}/getChatMemberCount"))
            .json(&serde_json::json!({"chat_id": chat_id}));
        match Self::check_group_access::<u64>(count_request).await {
            Ok(_) | Err(MembershipCheck::SkipChat) => membership,
            Err(outcome) => outcome,
        }
    }

    async fn check_group_access<T: serde::de::DeserializeOwned>(
        request: reqwest::RequestBuilder,
    ) -> std::result::Result<T, MembershipCheck> {
        let response = request.send().await.map_err(|_| MembershipCheck::Backoff)?;
        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 429 || status.is_server_error() {
            return Err(MembershipCheck::Backoff);
        }
        let body = response
            .json::<TelegramApiResponse<T>>()
            .await
            .map_err(|error| {
                if error.is_decode() {
                    MembershipCheck::SkipChat
                } else {
                    MembershipCheck::Backoff
                }
            })?;
        if status.is_success() && body.ok {
            return body.result.ok_or(MembershipCheck::SkipChat);
        }
        if matches!(body.error_code, Some(401 | 429 | 500..=599)) {
            return Err(MembershipCheck::Backoff);
        }
        // Only specific chat-scoped errors are evidence of removal.
        if matches!(status.as_u16(), 400 | 403) && matches!(body.error_code, Some(400 | 403)) {
            let description = body
                .description
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if status == reqwest::StatusCode::FORBIDDEN
                && body.error_code == Some(403)
                && description == "forbidden: the group chat was deleted"
            {
                return Err(MembershipCheck::DeletedGroup);
            }
            if matches!(
                description.as_str(),
                "bad request: chat not found"
                    | "forbidden: bot was kicked from the supergroup chat"
                    | "forbidden: bot was kicked from the group chat"
                    | "forbidden: bot is not a member of the supergroup chat"
                    | "forbidden: bot is not a member of the group chat"
            ) {
                return Err(MembershipCheck::Absent);
            }
        }
        Err(MembershipCheck::SkipChat)
    }

    pub(super) async fn get_me(&self, token: &str) -> Result<TelegramBotIdentity> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/getMe");
        let response = self.client.get(url).send().await.map_err(|_| {
            AppError::Provider(
                "Telegram API request failed. Check network access and try again.".into(),
            )
        })?;
        parse_telegram_response(response).await
    }

    pub(super) async fn get_updates(
        &self,
        token: &str,
        offset: i64,
        timeout_secs: u64,
    ) -> Result<Vec<TelegramUpdate>> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/getUpdates");
        let mut body = serde_json::json!({
            "timeout": timeout_secs,
            "allowed_updates": ["message", "my_chat_member", "callback_query"],
        });
        if offset > 0 {
            body["offset"] = serde_json::json!(offset);
        }
        let response = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                AppError::Provider(
                    "Telegram API request failed. Check network access and try again.".into(),
                )
            })?;
        parse_telegram_response(response).await
    }

    pub(super) async fn send_text_chunks(
        &self,
        token: &str,
        chat_id: i64,
        text: &str,
    ) -> Result<()> {
        self.send_to(
            token,
            TelegramTarget {
                chat_id,
                ..Default::default()
            },
            text,
        )
        .await
        .map(|_| ())
    }

    /// Sends `text` in chunks to `target` and returns the first chunk's message id.
    pub(crate) async fn send_to(
        &self,
        token: &str,
        target: TelegramTarget,
        text: &str,
    ) -> Result<Option<i64>> {
        self.send_to_classified(token, target, text)
            .await
            .map_err(|err| AppError::Provider(err.message().to_owned()))
    }

    /// Sends `text` in chunks, preserving whether an error is safe to retry (at-most-once).
    pub(crate) async fn send_to_classified(
        &self,
        token: &str,
        target: TelegramTarget,
        text: &str,
    ) -> std::result::Result<Option<i64>, DeliveryError> {
        self.check_outgoing_text(text)?;
        let rendered = super::readable_text::readable(text);
        if rendered != text {
            self.check_outgoing_text(&rendered)?;
        }
        let text = rendered.as_ref();
        let mut first = None;
        for (index, chunk) in chunk_telegram_text(text, TELEGRAM_MAX_MESSAGE_CHARS)
            .into_iter()
            .enumerate()
        {
            let reply_to = if index == 0 { target.reply_to } else { None };
            match self
                .send_message(token, target, reply_to, &chunk, None)
                .await
            {
                Ok(id) => {
                    first.get_or_insert(id);
                }
                Err(err) => {
                    // Once chunk #0 is sent, retrying the whole message would duplicate it.
                    if index > 0 {
                        return Err(DeliveryError::Permanent(err.message().to_owned()));
                    }
                    return Err(err);
                }
            }
        }
        Ok(first)
    }

    pub(super) async fn answer_callback_query(
        &self,
        token: &str,
        callback_query_id: &str,
    ) -> Result<()> {
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/answerCallbackQuery"))
            .json(&serde_json::json!({"callback_query_id": callback_query_id}))
            .send()
            .await
            .map_err(|_| {
                AppError::Provider(
                    "Telegram API request failed. Check network access and try again.".into(),
                )
            })?;
        let success: bool = parse_telegram_response(response).await?;
        if !success {
            return Err(AppError::Provider(
                "Telegram could not answer the callback query.".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn set_reaction(
        &self,
        token: &str,
        chat_id: i64,
        message_id: i64,
        emoji: &str,
    ) -> std::result::Result<(), DeliveryError> {
        let base = self.api_base.read().await.clone();
        let response = self
            .client
            .post(format!("{base}/bot{token}/setMessageReaction"))
            .json(&serde_json::json!({
                "chat_id": chat_id,
                "message_id": message_id,
                "reaction": [{ "type": "emoji", "emoji": emoji }],
                "is_big": false,
            }))
            .send()
            .await
            .map_err(delivery_request_error)?;
        let result: bool = parse_delivery_response(response).await?;
        if !result {
            return Err(DeliveryError::Permanent(
                "Telegram could not set the message reaction.".to_owned(),
            ));
        }
        Ok(())
    }

    pub(super) async fn send_message(
        &self,
        token: &str,
        target: TelegramTarget,
        reply_to: Option<i64>,
        text: &str,
        markup: Option<&serde_json::Value>,
    ) -> std::result::Result<i64, DeliveryError> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/sendMessage");
        let mut body = serde_json::json!({
            "chat_id": target.chat_id,
            "text": text,
        });
        if let Some(thread_id) = target.thread_id {
            body["message_thread_id"] = serde_json::json!(thread_id);
        }
        if let Some(reply_to) = reply_to {
            body["reply_parameters"] =
                serde_json::json!({ "message_id": reply_to, "allow_sending_without_reply": true });
        }
        if let Some(markup) = markup {
            body["reply_markup"] = markup.clone();
        }
        let response = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(delivery_request_error)?;
        let sent: serde_json::Value = parse_delivery_response(response).await?;
        Ok(serde_json::from_value::<SentMessage>(sent)
            .map(|sent| sent.message_id)
            .unwrap_or_default())
    }
}

// A connect failure guarantees the request never reached Telegram. Other transport failures
// can happen after delivery. Keep token-bearing request URLs out of both errors.
pub(super) fn delivery_request_error(err: reqwest::Error) -> DeliveryError {
    if err.is_connect() {
        DeliveryError::Transient {
            message: "Telegram API connection failed. Check network access and try again."
                .to_owned(),
            retry_after: None,
        }
    } else {
        DeliveryError::Permanent(
            "Telegram API request failed. Check network access and try again.".to_owned(),
        )
    }
}

enum ParsedTelegramError {
    App(AppError),
    Delivery(DeliveryError),
}

async fn parse_telegram_api_body<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> std::result::Result<T, ParsedTelegramError> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        let msg = "Telegram rejected the bot token. Check or replace the token.".to_owned();
        return Err(ParsedTelegramError::App(AppError::Validation(msg)));
    }
    if status == reqwest::StatusCode::CONFLICT {
        let msg = "Another client is already polling this Telegram bot.".to_owned();
        return Err(ParsedTelegramError::App(AppError::Conflict(msg)));
    }
    let body = response
        .json::<TelegramApiResponse<T>>()
        .await
        .map_err(|_| {
            if matches!(status.as_u16(), 429 | 502 | 503 | 504) {
                ParsedTelegramError::Delivery(DeliveryError::Transient {
                    message: format!("Telegram API returned HTTP {}.", status.as_u16()),
                    retry_after: None,
                })
            } else {
                ParsedTelegramError::Delivery(DeliveryError::Permanent(
                    "Telegram returned an invalid response.".to_owned(),
                ))
            }
        })?;
    if !body.ok {
        let retry_after = body
            .parameters
            .and_then(|params| params.retry_after)
            .map(Duration::from_secs);
        return Err(match body.error_code {
            Some(401) => ParsedTelegramError::App(AppError::Validation(
                "Telegram rejected the bot token. Check or replace the token.".into(),
            )),
            Some(409) => ParsedTelegramError::App(AppError::Conflict(
                "Another client is already polling this Telegram bot.".into(),
            )),
            Some(429) => ParsedTelegramError::Delivery(DeliveryError::Transient {
                message: "Telegram API rate limit exceeded (429).".to_owned(),
                retry_after,
            }),
            Some(code @ 502..=504) => ParsedTelegramError::Delivery(DeliveryError::Transient {
                message: format!("Telegram API returned transient error {code}."),
                retry_after: None,
            }),
            Some(code) => ParsedTelegramError::Delivery(DeliveryError::Permanent(format!(
                "Telegram API returned error {code}."
            ))),
            None if matches!(status.as_u16(), 429 | 502 | 503 | 504) => {
                ParsedTelegramError::Delivery(DeliveryError::Transient {
                    message: format!("Telegram API returned HTTP {}.", status.as_u16()),
                    retry_after,
                })
            }
            None => ParsedTelegramError::Delivery(DeliveryError::Permanent(format!(
                "Telegram API returned HTTP {}.",
                status.as_u16()
            ))),
        });
    }
    body.result.ok_or_else(|| {
        ParsedTelegramError::Delivery(DeliveryError::Permanent(
            "Telegram API response had no result.".to_owned(),
        ))
    })
}

pub(super) async fn parse_telegram_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T> {
    parse_telegram_api_body(response)
        .await
        .map_err(|err| match err {
            ParsedTelegramError::App(app_err) => app_err,
            ParsedTelegramError::Delivery(delivery) => {
                AppError::Provider(delivery.message().to_owned())
            }
        })
}

pub(super) async fn parse_delivery_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> std::result::Result<T, DeliveryError> {
    parse_telegram_api_body(response)
        .await
        .map_err(|err| match err {
            ParsedTelegramError::App(app_err) => DeliveryError::Permanent(app_err.to_string()),
            ParsedTelegramError::Delivery(delivery) => delivery,
        })
}

pub(crate) fn chunk_telegram_text(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() || max_chars == 0 {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if rest.chars().count() <= max_chars {
            chunks.push(rest.to_owned());
            break;
        }
        let hard_split = rest
            .char_indices()
            .nth(max_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        let window = &rest[..hard_split];
        let split_at = window
            .rfind('\n')
            .filter(|pos| *pos > 0)
            .or_else(|| window.rfind(' ').filter(|pos| *pos > 0))
            .unwrap_or(hard_split);
        let piece = rest[..split_at].trim_end();
        if !piece.is_empty() {
            chunks.push(piece.to_owned());
        }
        rest = rest[split_at..].trim_start();
    }
    chunks
}
