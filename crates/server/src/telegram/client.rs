use serde::Deserialize;

use rushdino_common::{AppError, Result};

use super::TelegramManager;

pub(super) const TELEGRAM_API_DEFAULT_BASE: &str = "https://api.telegram.org";
pub(super) const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4000;

#[derive(Debug, Deserialize)]
struct TelegramApiResponse<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TelegramBotIdentity {
    pub username: Option<String>,
    pub first_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUpdate {
    pub update_id: i64,
    pub message: Option<TelegramMessage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramMessage {
    pub chat: TelegramChat,
    pub from: Option<TelegramUser>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub chat_type: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUser {
    #[serde(default)]
    pub is_bot: bool,
    pub username: Option<String>,
}

impl TelegramManager {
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
            "allowed_updates": ["message"],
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
        for chunk in chunk_telegram_text(text, TELEGRAM_MAX_MESSAGE_CHARS) {
            self.send_message(token, chat_id, &chunk).await?;
        }
        Ok(())
    }

    async fn send_message(&self, token: &str, chat_id: i64, text: &str) -> Result<()> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/sendMessage");
        let response = self
            .client
            .post(url)
            .json(&serde_json::json!({
                "chat_id": chat_id,
                "text": text,
            }))
            .send()
            .await
            .map_err(|_| {
                AppError::Provider(
                    "Telegram API request failed. Check network access and try again.".into(),
                )
            })?;
        let _: serde_json::Value = parse_telegram_response(response).await?;
        Ok(())
    }
}

async fn parse_telegram_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::Validation(
            "Telegram rejected the bot token. Check or replace the token.".into(),
        ));
    }
    if status == reqwest::StatusCode::CONFLICT {
        return Err(AppError::Conflict(
            "Another client is already polling this Telegram bot.".into(),
        ));
    }
    let body = response
        .json::<TelegramApiResponse<T>>()
        .await
        .map_err(|_| AppError::Provider("Telegram returned an invalid response.".into()))?;
    if !body.ok {
        return Err(match body.error_code {
            Some(401) => AppError::Validation(
                "Telegram rejected the bot token. Check or replace the token.".into(),
            ),
            Some(409) => {
                AppError::Conflict("Another client is already polling this Telegram bot.".into())
            }
            Some(code) => AppError::Provider(format!("Telegram API returned error {code}.")),
            None => AppError::Provider(format!("Telegram API returned HTTP {}.", status.as_u16())),
        });
    }
    body.result
        .ok_or_else(|| AppError::Provider("Telegram API response had no result.".into()))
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
