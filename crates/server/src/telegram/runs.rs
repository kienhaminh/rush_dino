use std::{sync::Arc, time::Duration};

use tokio::sync::oneshot;

use rushdino_agent::{AssistantRunOutput, InputRequest};
use rushdino_common::{config::CredentialsConfig, Result};

use super::{
    connection_fingerprint, pairing_storage,
    storage::{self, InboxRecord, UpdateReceipt},
    valid_telegram_group_id as valid_group_chat_id, Admission, TelegramGateway,
};

pub(super) struct RunReceivers {
    pub result_rx: oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
    pub input_rx: tokio::sync::mpsc::Receiver<InputRequest>,
}

impl TelegramGateway {
    pub(super) async fn wait_new_run(
        self: Arc<Self>,
        update: InboxRecord,
        run_id: String,
        session_id: String,
        engine: Arc<rushdino_agent::AgentEngine>,
        receivers: RunReceivers,
        run_token: Option<String>,
    ) {
        let RunReceivers {
            mut result_rx,
            mut input_rx,
        } = receivers;
        let mut inputs_open = true;
        let mut outcome: Option<std::result::Result<String, String>> = None;
        while outcome.is_none() {
            tokio::select! {
                result = &mut result_rx => {
                    outcome = Some(match result {
                        Ok(Ok(run_output)) => Ok(run_output.response.content),
                        Ok(Err(error)) => Err(error),
                        Err(error) => Err(error.to_string()),
                    });
                }
                input = input_rx.recv(), if inputs_open => match input {
                    Some(request) => self.ask_in_chat(&update, &request, run_token.as_deref()).await,
                    None => inputs_open = false,
                },
            }
        }

        self.input_gate.unregister_session(&session_id).await;
        self.stop_waiting(&update);
        self.finish_run(
            &update,
            &run_id,
            &engine,
            outcome.unwrap(),
            run_token.as_deref(),
        )
        .await;
        self.clear_active(&update);
    }

    async fn finish_run(
        &self,
        update: &InboxRecord,
        run_id: &str,
        engine: &rushdino_agent::AgentEngine,
        outcome: std::result::Result<String, String>,
        run_token: Option<&str>,
    ) {
        let (state, response) = match outcome {
            Ok(content) => ("completed", Some(content)),
            Err(_) => match engine.get_run(run_id).await {
                Ok(snapshot) if snapshot.state == rushdino_agent::RunState::Completed => {
                    ("completed", snapshot.output_text)
                }
                _ => ("failed", None),
            },
        };
        let response = response.unwrap_or_else(|| {
            "The request did not complete. Check RushDino desktop for details.".to_owned()
        });
        if update.is_group()
            && (response.trim().is_empty() || response.trim() == "[TELEGRAM_SILENT]")
        {
            if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), update)
                .finish_with_reason(state, Some("silent"))
                .await
            {
                tracing::warn!(error = %error, update_id = update.update_id, "failed to finish silent Telegram group run");
            }
            return;
        }
        if update.is_group() && state == "failed" && !update.direct_addressed {
            if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), update)
                .finish(state)
                .await
            {
                tracing::warn!(error = %error, update_id = update.update_id, "failed to finish failed Telegram group run");
            }
            return;
        }
        match self.dispatch_admission(update).await {
            Admission::Allowed => {}
            Admission::Paused => return,
            Admission::Revoked => {
                if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), update)
                    .finish_with_reason("ignored", Some("filtered"))
                    .await
                {
                    tracing::warn!(%error, "failed to retire revoked Telegram result");
                }
                return;
            }
        }
        if !update.is_group() {
            if let Err(error) = self.enqueue_notifications().await {
                tracing::warn!(%error, "failed to queue explicit Telegram updates before final reply");
                return;
            }
        }
        if !update.is_group()
            && self
                .final_already_notified(update, run_id, &response)
                .await
                .unwrap_or(false)
        {
            if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), update)
                .finish(state)
                .await
            {
                tracing::warn!(%error, "failed to finish Telegram run after explicit message");
            }
            return;
        }
        let enqueue_result = if update.is_group() {
            self.enqueue_group_response(
                update,
                "result",
                &response,
                run_token,
                !update.direct_addressed,
            )
            .await
        } else {
            self.enqueue_if_allowed(update, "result", &response, run_token)
                .await
        };
        if let Err(error) = enqueue_result {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to queue Telegram run result");
            return;
        }
        if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), update)
            .finish(state)
            .await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to finish Telegram inbox record");
        }
    }

    pub(super) async fn recover_run(self: Arc<Self>, update: InboxRecord, run_id: String) {
        let Some(engine) = self.runtime.engine_opt() else {
            self.clear_active(&update);
            return;
        };
        let initial = match engine.get_run(&run_id).await {
            Ok(snapshot) => snapshot,
            Err(_) => {
                if let Err(error) = self.notify_ambiguous(&update).await {
                    tracing::warn!(error = %error, update_id = update.update_id, "failed to queue ambiguous Telegram run notice");
                    self.clear_active(&update);
                    return;
                }
                if let Err(error) = UpdateReceipt::new(self.pool.as_ref(), &update)
                    .finish("ambiguous")
                    .await
                {
                    tracing::warn!(error = %error, update_id = update.update_id, "failed to mark missing Telegram runtime receipt");
                }
                self.clear_active(&update);
                return;
            }
        };
        let _feedback = if initial.state.is_terminal() {
            None
        } else {
            self.start_feedback(&update, &run_id).await
        };
        if initial.state == rushdino_agent::RunState::AwaitingInput {
            let token = self.current_token();
            match self.input_gate.find_pending_for_run(&run_id).await {
                Some(request) => self.ask_in_chat(&update, &request, token.as_deref()).await,
                None => {
                    self.enqueue_if_allowed(
                        &update,
                        "recovered_input",
                        "I lost the question I asked you after a restart. Send your request again.",
                        token.as_deref(),
                    )
                    .await
                    .ok();
                }
            }
        }

        let outcome = loop {
            match engine
                .wait_for_run(&run_id, Duration::from_secs(5), true, None)
                .await
            {
                Ok(snapshot) if snapshot.state == rushdino_agent::RunState::Completed => {
                    break Ok(snapshot.output_text.unwrap_or_default());
                }
                Ok(snapshot) if snapshot.state.is_terminal() => {
                    break Err(snapshot.error.unwrap_or_default());
                }
                Ok(_) => continue,
                Err(_) => break Err("runtime receipt unavailable".to_owned()),
            }
        };
        self.stop_waiting(&update);
        let token = self.current_token();
        self.finish_run(&update, &run_id, &engine, outcome, token.as_deref())
            .await;
        self.clear_active(&update);
    }

    pub(super) async fn recover_ambiguous(&self, update: InboxRecord) -> Result<()> {
        if !update.is_group() {
            self.notify_ambiguous(&update).await?;
        }
        UpdateReceipt::new(self.pool.as_ref(), &update)
            .finish("ambiguous")
            .await?;
        Ok(())
    }

    async fn notify_ambiguous(&self, update: &InboxRecord) -> Result<()> {
        if update.is_group() {
            return Ok(());
        }
        let message = "I could not confirm whether this request completed after a restart, so I did not rerun it. Check the RushDino desktop transcript before resubmitting.";
        let token = self.current_token();
        self.enqueue_if_allowed(update, "ambiguous", message, token.as_deref())
            .await
    }

    pub(super) async fn enqueue_if_allowed(
        &self,
        update: &InboxRecord,
        kind: &str,
        text: &str,
        run_token: Option<&str>,
    ) -> Result<()> {
        self.enqueue_with_group_context(update, kind, text, run_token, false)
            .await
    }

    async fn enqueue_group_response(
        &self,
        update: &InboxRecord,
        kind: &str,
        text: &str,
        run_token: Option<&str>,
        proactive: bool,
    ) -> Result<()> {
        self.enqueue_with_group_context(update, kind, text, run_token, proactive)
            .await
    }

    async fn enqueue_with_group_context(
        &self,
        update: &InboxRecord,
        kind: &str,
        text: &str,
        run_token: Option<&str>,
        proactive: bool,
    ) -> Result<()> {
        if !self.send_allowed_now(update).await? {
            return Ok(());
        }
        let current_token = CredentialsConfig::load_from_path(&self.credentials_path)
            .ok()
            .and_then(|credentials| credentials.with_env_fallbacks().telegram_bot_token);
        let safe_text = [run_token, current_token.as_deref()]
            .into_iter()
            .flatten()
            .filter(|token| !token.trim().is_empty())
            .fold(text.to_owned(), |message, token| {
                message.replace(token, "[redacted]")
            });
        storage::enqueue_text(
            self.pool.as_ref(),
            storage::OutboxEntry {
                bot_id: update.bot_id,
                chat_id: update.chat_id,
                user_id: update.user_id,
                update_id: update.update_id,
                kind,
                text: &safe_text,
                message_thread_id: if update.is_group() {
                    update.message_thread_id
                } else {
                    None
                },
                reply_to_message_id: update.is_group().then_some(update.message_id).flatten(),
                proactive: proactive && update.is_group(),
            },
        )
        .await
    }

    pub(super) async fn dispatch_admission(&self, update: &InboxRecord) -> Admission {
        let Ok((config, credentials)) = self.load_settings() else {
            return Admission::Paused;
        };
        if !config.telegram.enabled {
            return Admission::Paused;
        }
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        let destination_allowed = if update.is_group() {
            valid_group_chat_id(update.chat_id)
                && config.telegram.allowed_group_ids.contains(&update.chat_id)
        } else if update.user_id <= 0 || update.user_id > 4_503_599_627_370_495 {
            false
        } else {
            match pairing_storage::is_owner(
                self.pool.as_ref(),
                &config.telegram.allowed_user_ids,
                &fingerprint,
                update.bot_id,
                update.user_id,
            )
            .await
            {
                Ok(owner) => owner,
                Err(_) => return Admission::Paused,
            }
        };
        if !destination_allowed {
            return Admission::Revoked;
        }
        match storage::get_runtime_status(self.pool.as_ref()).await {
            Ok(status)
                if status.state == "connected"
                    && status.bot_id == Some(update.bot_id)
                    && status.token_fingerprint.as_deref() == Some(fingerprint.as_str()) =>
            {
                Admission::Allowed
            }
            _ => Admission::Paused,
        }
    }

    async fn send_allowed_now(&self, update: &InboxRecord) -> Result<bool> {
        let Ok((config, credentials)) = self.load_settings() else {
            return Ok(false);
        };
        if !config.telegram.enabled {
            return Ok(false);
        }
        if update.is_group() {
            return Ok(valid_group_chat_id(update.chat_id)
                && config.telegram.allowed_group_ids.contains(&update.chat_id));
        }
        if update.user_id <= 0 || update.user_id > 4_503_599_627_370_495 {
            return Ok(false);
        }
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        pairing_storage::is_owner(
            self.pool.as_ref(),
            &config.telegram.allowed_user_ids,
            &fingerprint,
            update.bot_id,
            update.user_id,
        )
        .await
    }

    /// Whether the sender of `update` is the paired or an allowed owner of this bot.
    pub(super) async fn sender_is_owner(&self, update: &InboxRecord) -> Result<bool> {
        if update.author_is_bot {
            return Ok(false);
        }
        let Ok((config, credentials)) = self.load_settings() else {
            return Ok(false);
        };
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        pairing_storage::is_owner(
            self.pool.as_ref(),
            &config.telegram.allowed_user_ids,
            &fingerprint,
            update.bot_id,
            update.user_id,
        )
        .await
    }

    pub(super) fn current_token(&self) -> Option<String> {
        CredentialsConfig::load_from_path(&self.credentials_path)
            .ok()
            .and_then(|credentials| credentials.with_env_fallbacks().telegram_bot_token)
    }

    pub(super) fn mark_active(&self, update: &InboxRecord) {
        self.active_updates
            .lock()
            .expect("Telegram active update lock poisoned")
            .insert((update.bot_id, update.update_id));
        if let Some(key) = update.group_topic_key() {
            self.active_group_topics
                .lock()
                .expect("Telegram group active topic lock poisoned")
                .insert(key);
        }
    }

    fn clear_active(&self, update: &InboxRecord) {
        self.active_updates
            .lock()
            .expect("Telegram active update lock poisoned")
            .remove(&(update.bot_id, update.update_id));
        if let Some(key) = update.group_topic_key() {
            self.active_group_topics
                .lock()
                .expect("Telegram group active topic lock poisoned")
                .remove(&key);
        }
    }
}
