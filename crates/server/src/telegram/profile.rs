use rushdino_common::{AppError, Result};
use serde_json::json;

use crate::channels::ProfileChange;

use super::{client::parse_telegram_response, normalize_token, TelegramManager};

impl TelegramManager {
    fn profile_token(&self, bot_id: &str) -> Result<String> {
        // Populate the existing cache first, then inspect one consistent snapshot.
        self.get_bot_token(bot_id).map_err(|_| {
            AppError::Provider("Unable to read Telegram account configuration.".into())
        })?;
        let cache = self.tokens.read().unwrap_or_else(|e| e.into_inner());
        let map = cache.as_ref().ok_or_else(|| {
            AppError::Provider("Unable to read Telegram account configuration.".into())
        })?;
        let token = normalize_token(map.get(bot_id))
            .ok_or_else(|| AppError::Validation("This bot has no Telegram account.".into()))?;
        let account = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            .ok_or_else(|| {
                AppError::Validation("Invalid Telegram account configuration.".into())
            })?;
        if map.iter().any(|(id, value)| {
            id != bot_id
                && value
                    .trim()
                    .split_once(':')
                    .and_then(|(id, _)| id.parse::<u64>().ok())
                    == Some(account)
        }) {
            return Err(AppError::Conflict(
                "Telegram account is assigned to more than one bot.".into(),
            ));
        }
        Ok(token)
    }

    pub(super) async fn update_telegram_profile(
        &self,
        bot_id: &str,
        change: ProfileChange,
    ) -> Result<()> {
        let token = self.profile_token(bot_id)?;
        let base = self.api_base.read().await.clone();
        let (method, payload) = match change {
            ProfileChange::Name(value) => ("setMyName", json!({"name": value})),
            ProfileChange::Description(value) => {
                ("setMyDescription", json!({"description": value}))
            }
            ProfileChange::ShortDescription(value) => {
                ("setMyShortDescription", json!({"short_description": value}))
            }
            ProfileChange::RemovePhoto => ("removeMyProfilePhoto", json!({})),
            ProfileChange::Photo(bytes) => {
                let form = reqwest::multipart::Form::new()
                    .text(
                        "photo",
                        json!({"type": "static", "photo": "attach://avatar"}).to_string(),
                    )
                    .part(
                        "avatar",
                        reqwest::multipart::Part::bytes(bytes)
                            .file_name("avatar.jpg")
                            .mime_str("image/jpeg")
                            .map_err(|_| {
                                AppError::Provider(
                                    "Unable to prepare Telegram profile photo.".into(),
                                )
                            })?,
                    );
                let response = self
                    .client
                    .post(format!("{base}/bot{token}/setMyProfilePhoto"))
                    .multipart(form)
                    .send()
                    .await
                    .map_err(|_| AppError::Provider("Telegram profile request failed.".into()))?;
                return check_result(response).await;
            }
        };
        let response = self
            .client
            .post(format!("{base}/bot{token}/{method}"))
            .json(&payload)
            .send()
            .await
            .map_err(|_| AppError::Provider("Telegram profile request failed.".into()))?;
        check_result(response).await
    }
}

async fn check_result(response: reqwest::Response) -> Result<()> {
    if parse_telegram_response::<bool>(response).await? {
        Ok(())
    } else {
        Err(AppError::Provider(
            "Telegram did not update the profile.".into(),
        ))
    }
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
