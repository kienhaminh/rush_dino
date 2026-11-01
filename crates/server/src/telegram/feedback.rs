use std::{sync::Arc, time::Duration};

use rushdino_agent::RunState;
use tokio::{task::JoinHandle, time::Instant};

use super::{
    client::{ApiFailure, TelegramClient},
    connection_fingerprint,
    storage::InboxRecord,
    Admission, TelegramGateway,
};

const TYPING_REFRESH: Duration = Duration::from_secs(4);
const STATE_REFRESH: Duration = Duration::from_millis(500);

pub(super) struct FeedbackTask(JoinHandle<()>);

impl Drop for FeedbackTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl TelegramGateway {
    pub(super) async fn start_feedback(
        self: &Arc<Self>,
        update: &InboxRecord,
        run_id: &str,
        acknowledge: bool,
    ) -> Option<FeedbackTask> {
        if update.is_group() && !update.direct_addressed {
            return None;
        }
        let (config, credentials) = self.load_settings().ok()?;
        let token = credentials.telegram_bot_token.as_deref()?;
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        if !matches!(self.dispatch_admission(update).await, Admission::Allowed) {
            return None;
        }
        let client = TelegramClient::new(&config.telegram.api_base_url, token).ok()?;
        if acknowledge {
            self.spawn_acknowledgement(update, &client, &fingerprint);
        }
        let gateway = self.clone();
        let update = update.clone();
        let run_id = run_id.to_owned();
        Some(FeedbackTask(tokio::spawn(async move {
            let mut next_typing = Instant::now();
            loop {
                let Some(engine) = gateway.runtime.engine_opt() else {
                    break;
                };
                let Ok(run) = engine.get_run(&run_id).await else {
                    break;
                };
                if run.state.is_terminal() {
                    break;
                }
                if run.state == RunState::Running
                    && Instant::now() >= next_typing
                    && gateway.feedback_allowed(&update, &fingerprint).await
                    && gateway.feedback_due()
                {
                    let started_at = Instant::now();
                    if let Err(failure) = client
                        .send_typing(update.chat_id, update.message_thread_id)
                        .await
                    {
                        gateway.feedback_failed("typing", &failure);
                        if failure.category == "telegram_api_rejected_request"
                            || failure.category == "telegram_authentication_failed"
                        {
                            break;
                        }
                    }
                    next_typing = started_at + TYPING_REFRESH;
                }
                tokio::time::sleep(STATE_REFRESH).await;
            }
        })))
    }

    /// Reacts 👍 to `update` when the destination still allows feedback.
    pub(super) async fn acknowledge(self: &Arc<Self>, update: &InboxRecord) {
        let Ok((config, credentials)) = self.load_settings() else {
            return;
        };
        let Some(token) = credentials.telegram_bot_token.as_deref() else {
            return;
        };
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        let Ok(client) = TelegramClient::new(&config.telegram.api_base_url, token) else {
            return;
        };
        self.spawn_acknowledgement(update, &client, &fingerprint);
    }

    fn spawn_acknowledgement(
        self: &Arc<Self>,
        update: &InboxRecord,
        client: &TelegramClient,
        fingerprint: &str,
    ) {
        let Some(message_id) = update.message_id else {
            return;
        };
        let gateway = self.clone();
        let update = update.clone();
        let fingerprint = fingerprint.to_owned();
        let client = client.clone();
        tokio::spawn(async move {
            if gateway.feedback_allowed(&update, &fingerprint).await && gateway.feedback_due() {
                if let Err(failure) = client.acknowledge_message(update.chat_id, message_id).await {
                    gateway.feedback_failed("reaction", &failure);
                }
            }
        });
    }

    async fn feedback_allowed(&self, update: &InboxRecord, fingerprint: &str) -> bool {
        let Ok((config, credentials)) = self.load_settings() else {
            return false;
        };
        let Some(token) = credentials.telegram_bot_token.as_deref() else {
            return false;
        };
        connection_fingerprint(token, &config.telegram.api_base_url) == fingerprint
            && matches!(self.dispatch_admission(update).await, Admission::Allowed)
    }

    fn feedback_due(&self) -> bool {
        self.feedback_retry_at
            .lock()
            .expect("Telegram feedback retry lock poisoned")
            .is_some_and(|at| at <= Instant::now())
    }

    fn feedback_failed(&self, effect: &'static str, failure: &ApiFailure) {
        if failure.category == "telegram_rate_limited" {
            let next = Instant::now()
                .checked_add(Duration::from_secs(failure.retry_after_secs.unwrap_or(4)));
            let mut retry_at = self
                .feedback_retry_at
                .lock()
                .expect("Telegram feedback retry lock poisoned");
            *retry_at = match (*retry_at, next) {
                (Some(current), Some(next)) => Some(current.max(next)),
                _ => None,
            };
        }
        tracing::debug!(
            effect,
            category = failure.category,
            "Telegram feedback unavailable"
        );
    }
}
