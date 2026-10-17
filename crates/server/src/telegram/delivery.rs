use chrono::Utc;
use rushdino_common::Result;

use super::{
    connection_fingerprint, pairing_storage, status_error, storage,
    valid_telegram_group_id as valid_group_chat_id, TelegramClient, TelegramGateway,
};

impl TelegramGateway {
    pub(super) async fn deliver_pending(&self) -> Result<()> {
        let (config, credentials) = match self.load_settings() {
            Ok(settings) => settings,
            Err(_) => return Ok(()),
        };
        if !config.telegram.enabled {
            return Ok(());
        }
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        let status = storage::get_runtime_status(self.pool.as_ref()).await?;
        if status.state != "connected"
            || status.token_fingerprint.as_deref() != Some(fingerprint.as_str())
        {
            return Ok(());
        }
        let Some(bot_id) = status.bot_id else {
            return Ok(());
        };
        let api = match TelegramClient::new(&config.telegram.api_base_url, token) {
            Ok(client) => client,
            Err(_) => return Ok(()),
        };
        for item in storage::list_pending_outbox(self.pool.as_ref(), bot_id).await? {
            let (current_config, current_credentials) = match self.load_settings() {
                Ok(settings) => settings,
                Err(_) => break,
            };
            if !current_config.telegram.enabled {
                break;
            }
            let current_token = current_credentials
                .telegram_bot_token
                .as_deref()
                .unwrap_or_default();
            let current_fingerprint =
                connection_fingerprint(current_token, &current_config.telegram.api_base_url);
            if current_fingerprint != fingerprint {
                break;
            }
            let current_status = storage::get_runtime_status(self.pool.as_ref()).await?;
            if current_status.state != "connected"
                || current_status.token_fingerprint.as_deref() != Some(fingerprint.as_str())
                || current_status.bot_id != Some(item.bot_id)
            {
                break;
            }
            let destination_allowed = if item.is_group {
                valid_group_chat_id(item.chat_id)
                    && current_config
                        .telegram
                        .allowed_group_ids
                        .contains(&item.chat_id)
            } else {
                item.user_id > 0
                    && item.user_id <= 4_503_599_627_370_495
                    && (current_config
                        .telegram
                        .allowed_user_ids
                        .contains(&item.user_id)
                        || pairing_storage::is_paired_user(
                            self.pool.as_ref(),
                            &fingerprint,
                            item.bot_id,
                            item.user_id,
                        )
                        .await?)
            };
            if !destination_allowed {
                storage::cancel_outbox(
                    self.pool.as_ref(),
                    &item.id,
                    "Telegram destination was removed from the allowlist.",
                )
                .await?;
                continue;
            }
            if !outbox_is_due(&item.next_attempt_at) {
                continue;
            }
            match api
                .send_message(
                    item.chat_id,
                    &item.text,
                    item.message_thread_id,
                    item.reply_to_message_id,
                )
                .await
            {
                Ok(message_id) => {
                    storage::mark_outbox_sent(self.pool.as_ref(), &item.id, message_id).await?
                }
                Err(failure) => {
                    let attempt = item.attempts.saturating_add(1);
                    let safe_error = status_error(failure.category);
                    storage::retry_outbox(
                        self.pool.as_ref(),
                        &item.id,
                        attempt,
                        safe_error,
                        failure.retry_after_secs,
                    )
                    .await?;
                    if failure.category == "polling_conflict" {
                        self.set_status_error(
                            failure.category,
                            Some(item.bot_id),
                            Some(&fingerprint),
                        )
                        .await;
                    }
                }
            }
        }
        Ok(())
    }
}

fn outbox_is_due(value: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|at| at.with_timezone(&Utc) <= Utc::now())
        .unwrap_or(false)
}
