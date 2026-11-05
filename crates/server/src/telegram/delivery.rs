use chrono::Utc;
use rushdino_common::{config::TelegramDeliveryTransport, Result};

use super::{
    client::SendFailure, connection_fingerprint, pairing_storage, status_error, storage,
    valid_telegram_group_id as valid_group_chat_id, TelegramClient, TelegramGateway,
};

impl TelegramGateway {
    pub(super) async fn deliver_pending(&self) -> Result<()> {
        let (config, credentials) = match self.load_settings() {
            Ok(settings) => settings,
            Err(_) => {
                self.mtproto.lock().await.take();
                return Ok(());
            }
        };
        if !config.telegram.enabled {
            self.mtproto.lock().await.take();
            return Ok(());
        }
        let transport = config.telegram.delivery_transport;
        let transport_name = match transport {
            TelegramDeliveryTransport::BotApi => "bot_api",
            TelegramDeliveryTransport::Mtproto => "mtproto",
        };
        {
            let mut connection = self.mtproto.lock().await;
            let expected = super::mtproto::credential_fingerprint(&credentials);
            if transport == TelegramDeliveryTransport::BotApi
                || connection
                    .as_ref()
                    .is_some_and(|connection| connection.fingerprint != expected)
            {
                connection.take();
            }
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
        for item in
            storage::list_pending_outbox_for_transport(self.pool.as_ref(), bot_id, transport_name)
                .await?
        {
            let (current_config, current_credentials) = match self.load_settings() {
                Ok(settings) => settings,
                Err(_) => break,
            };
            if !current_config.telegram.enabled
                || current_config.telegram.delivery_transport != transport
            {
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
                    && pairing_storage::is_owner(
                        self.pool.as_ref(),
                        &current_config.telegram.allowed_user_ids,
                        &fingerprint,
                        item.bot_id,
                        item.user_id,
                    )
                    .await?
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
            if let Some(notification_id) = item.kind.strip_prefix("notification:") {
                let exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM user_notifications WHERE id=?)",
                )
                .bind(notification_id)
                .fetch_one(self.pool.as_ref())
                .await?;
                if !exists {
                    storage::cancel_outbox(
                        self.pool.as_ref(),
                        &item.id,
                        "Source notification was removed.",
                    )
                    .await?;
                    continue;
                }
            }
            if item
                .delivery_transport
                .as_deref()
                .is_some_and(|bound| bound != transport_name)
            {
                continue;
            }
            if !outbox_is_due(&item.next_attempt_at) {
                continue;
            }
            if transport == TelegramDeliveryTransport::Mtproto {
                let Some(random_id) =
                    storage::claim_mtproto_outbox(self.pool.as_ref(), &item.id, item.attempts)
                        .await?
                else {
                    continue;
                };
                if item
                    .mtproto_random_id
                    .is_some_and(|bound| bound != random_id)
                {
                    return Err(rushdino_common::AppError::Validation(
                        "MTProto delivery identity changed".into(),
                    ));
                }
                let expected = super::mtproto::credential_fingerprint(&current_credentials);
                let mut cached = self.mtproto.lock().await;
                if cached
                    .as_ref()
                    .is_some_and(|connection| connection.fingerprint != expected)
                {
                    cached.take();
                }
                let result = async {
                    if cached.is_none() {
                        *cached = Some(super::mtproto::Connection::connect(&self.config_path, &self.credentials_path, &current_credentials).await?);
                    }
                    let connection = cached.as_ref().expect("connection initialized");
                    let valid = match self.load_settings() {
                        Ok((config, credentials)) if config.telegram.enabled
                            && config.telegram.delivery_transport == transport
                            && super::mtproto::credential_fingerprint(&credentials) == expected => {
                            if item.is_group {
                                config.telegram.allowed_group_ids.contains(&item.chat_id)
                            } else {
                                pairing_storage::is_owner(self.pool.as_ref(), &config.telegram.allowed_user_ids, &fingerprint, item.bot_id, item.user_id).await.unwrap_or(false)
                            }
                        }
                        _ => false,
                    };
                    if !valid || connection.bot_id != item.bot_id {
                        return Err(super::mtproto::Failure {
                            message: "Telegram configuration changed; delivery paused until the original bot and transport are available.",
                            retry_after_secs: Some(60),
                        });
                    }
                    let claim_exists: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM telegram_outbox o WHERE o.id=? AND o.state='sending' AND o.attempts=? AND (o.kind NOT LIKE 'notification:%' OR EXISTS(SELECT 1 FROM user_notifications n WHERE o.kind='notification:'||n.id)))"
                    ).bind(&item.id).bind(item.attempts.saturating_add(1)).fetch_one(self.pool.as_ref()).await
                        .map_err(|_| super::mtproto::Failure { message: "MTProto delivery authorization could not be checked.", retry_after_secs: None })?;
                    if !claim_exists {
                        return Err(super::mtproto::Failure { message: "Source delivery was removed; sending stopped.", retry_after_secs: None });
                    }
                    connection.send(item.chat_id, &item.text, item.message_thread_id, item.reply_to_message_id, random_id).await
                }.await;
                match result {
                    Ok(()) => storage::mark_outbox_sent(self.pool.as_ref(), &item.id).await?,
                    Err(failure) => {
                        cached.take();
                        storage::retry_outbox(
                            self.pool.as_ref(),
                            &item.id,
                            item.attempts.saturating_add(1),
                            failure.message,
                            failure.retry_after_secs,
                        )
                        .await?;
                    }
                }
                continue;
            }
            if !storage::claim_outbox(self.pool.as_ref(), &item.id, item.attempts).await? {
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
                Ok(()) => storage::mark_outbox_sent(self.pool.as_ref(), &item.id).await?,
                Err(SendFailure::Unconfirmed) => {
                    tracing::warn!(outbox_id=%item.id, "Telegram delivery unconfirmed; automatic resend stopped");
                }
                Err(SendFailure::Rejected(failure)) => {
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
