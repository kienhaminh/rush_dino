use std::{sync::Arc, time::Duration};

use serde_json::json;
use tokio::sync::oneshot;

use rushdino_agent::{AssistantRunOutput, InputRequest};
use rushdino_common::{
    config::{CredentialsConfig, TelegramGroupResponseMode},
    models::LOCAL_CONVERSATION_OWNER_ID,
    AppError, Result,
};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use super::{
    connection_fingerprint, pairing_storage,
    storage::{self, InboxRecord},
    valid_telegram_group_id as valid_group_chat_id, Admission, TelegramGateway,
};
use crate::approval_gate::ApprovalRequest;

struct RunReceivers {
    result_rx: oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
    approval_rx: tokio::sync::mpsc::Receiver<ApprovalRequest>,
    input_rx: tokio::sync::mpsc::Receiver<InputRequest>,
}

impl TelegramGateway {
    pub(super) async fn process_inbox(self: &Arc<Self>, bot_id: i64) -> Result<()> {
        for update in storage::inbox_to_process(self.pool.as_ref(), bot_id).await? {
            let update_active = self
                .active_updates
                .lock()
                .expect("Telegram active update lock poisoned")
                .contains(&(bot_id, update.update_id));
            let topic_active = update.group_topic_key().is_some_and(|key| {
                self.active_group_topics
                    .lock()
                    .expect("Telegram group active topic lock poisoned")
                    .contains(&key)
            });
            if update_active || topic_active {
                continue;
            }
            match update.state.as_str() {
                "dispatching" => {
                    if update.run_id.is_none() {
                        self.recover_ambiguous(update).await?;
                    }
                }
                "running" => {
                    let Some(run_id) = update.run_id.clone() else {
                        self.recover_ambiguous(update).await?;
                        continue;
                    };
                    self.mark_active(&update);
                    let gateway = self.clone();
                    tokio::spawn(async move {
                        gateway.recover_run(update, run_id).await;
                    });
                }
                "received" => self.dispatch(update).await?,
                "observing" if update.is_group() => {
                    self.observe_group_and_finish(update, "completed", None)
                        .await?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn dispatch(self: &Arc<Self>, update: InboxRecord) -> Result<()> {
        match self.dispatch_admission(&update).await {
            Admission::Paused => return Ok(()),
            Admission::Revoked => {
                storage::finish_update_with_reason(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ignored",
                    Some("filtered"),
                )
                .await?;
                return Ok(());
            }
            Admission::Allowed => {}
        }
        if update.is_group() {
            return self.dispatch_group(update).await;
        }
        if check_body_size(update.text.len()).is_err()
            || scan_prompt_injection(&update.text).taint >= TaintLevel::Malicious
        {
            self.enqueue_if_allowed(
                &update,
                "result",
                "I could not process that message because it did not pass the safety checks.",
                None,
            )
            .await?;
            storage::finish_update_with_reason(
                self.pool.as_ref(),
                update.bot_id,
                update.update_id,
                "failed",
                Some("filtered"),
            )
            .await?;
            return Ok(());
        }
        let engine = self.runtime.engine()?;
        let conversation_id = self
            .bind_conversation(&engine, update.bot_id, update.chat_id, update.user_id)
            .await?;
        match self.dispatch_admission(&update).await {
            Admission::Paused => return Ok(()),
            Admission::Revoked => {
                storage::finish_update_with_reason(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ignored",
                    Some("filtered"),
                )
                .await?;
                return Ok(());
            }
            Admission::Allowed => {}
        }
        storage::set_update_dispatching(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            &conversation_id,
            "direct",
        )
        .await?;

        let session_id = format!("telegram:{}:{}", update.bot_id, update.update_id);
        let approval_rx = self.approval_gate.register_session(&session_id).await;
        let input_rx = self.input_gate.register_session(&session_id).await;
        let (run, result_rx) = match engine
            .submit_http_run(&session_id, &conversation_id, &update.text)
            .await
        {
            Ok(result) => result,
            Err(_) => {
                self.approval_gate.unregister_session(&session_id).await;
                self.input_gate.unregister_session(&session_id).await;
                self.enqueue_if_allowed(
                    &update,
                    "result",
                    "The request could not be started. Check RushDino desktop for details.",
                    None,
                )
                .await?;
                storage::finish_update(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "failed",
                )
                .await?;
                return Ok(());
            }
        };
        let feedback = self.start_feedback(&update, &run.id, true).await;
        self.mark_active(&update);
        if let Err(error) = storage::set_update_running(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            &run.id,
        )
        .await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to persist Telegram run receipt");
        }
        let gateway = self.clone();
        let run_id = run.id.clone();
        let run_token = self.current_token();
        tokio::spawn(async move {
            let _feedback = feedback;
            gateway
                .wait_new_run(
                    update,
                    run_id,
                    session_id,
                    engine,
                    RunReceivers {
                        result_rx,
                        approval_rx,
                        input_rx,
                    },
                    run_token,
                )
                .await;
        });
        Ok(())
    }

    async fn dispatch_group(self: &Arc<Self>, update: InboxRecord) -> Result<()> {
        if check_body_size(update.text.len()).is_err() {
            storage::finish_update_with_reason(
                self.pool.as_ref(),
                update.bot_id,
                update.update_id,
                "ignored",
                Some("filtered"),
            )
            .await?;
            return Ok(());
        }
        if scan_prompt_injection(&update.text).taint >= TaintLevel::Malicious {
            return self
                .observe_group_and_finish(update, "ignored", Some("filtered"))
                .await;
        }

        let Ok((config, _)) = self.load_settings() else {
            return Ok(());
        };
        let thread_id = update.message_thread_id.unwrap_or_default();
        let proactive = !update.direct_addressed
            && config.telegram.group_response_mode == TelegramGroupResponseMode::Selective
            && !storage::group_cooldown_active(
                self.pool.as_ref(),
                update.bot_id,
                update.chat_id,
                thread_id,
                config.telegram.group_cooldown_secs,
            )
            .await?;
        if !update.direct_addressed && !proactive {
            let response_reason =
                if config.telegram.group_response_mode == TelegramGroupResponseMode::MentionsOnly {
                    "mentions_only"
                } else {
                    "cooldown"
                };
            return self
                .observe_group_and_finish(update, "completed", Some(response_reason))
                .await;
        }

        let response_reason = if update.direct_addressed {
            "direct"
        } else {
            "proactive"
        };

        let engine = self.runtime.engine()?;
        let conversation_id = self.bind_group_conversation(&engine, &update).await?;
        match self.dispatch_admission(&update).await {
            Admission::Paused => return Ok(()),
            Admission::Revoked => {
                storage::finish_update_with_reason(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ignored",
                    Some("filtered"),
                )
                .await?;
                return Ok(());
            }
            Admission::Allowed => {}
        }
        storage::set_update_dispatching(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            &conversation_id,
            response_reason,
        )
        .await?;

        let session_id = format!("telegram:{}:{}", update.bot_id, update.update_id);
        let approval_rx = self.approval_gate.register_session(&session_id).await;
        let input_rx = self.input_gate.register_session(&session_id).await;
        let user_input = group_user_input(&update);
        let (run, result_rx) = match engine
            .submit_http_run(&session_id, &conversation_id, &user_input)
            .await
        {
            Ok(result) => result,
            Err(_) => {
                self.approval_gate.unregister_session(&session_id).await;
                self.input_gate.unregister_session(&session_id).await;
                storage::finish_update(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "failed",
                )
                .await?;
                return Ok(());
            }
        };
        let feedback = self.start_feedback(&update, &run.id, true).await;
        self.mark_active(&update);
        if let Err(error) = storage::set_update_running(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            &run.id,
        )
        .await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to persist Telegram run receipt");
        }
        let gateway = self.clone();
        let run_id = run.id.clone();
        let run_token = self.current_token();
        tokio::spawn(async move {
            let _feedback = feedback;
            gateway
                .wait_new_run(
                    update,
                    run_id,
                    session_id,
                    engine,
                    RunReceivers {
                        result_rx,
                        approval_rx,
                        input_rx,
                    },
                    run_token,
                )
                .await;
        });
        Ok(())
    }

    async fn observe_group_and_finish(
        &self,
        update: InboxRecord,
        final_state: &str,
        response_reason: Option<&str>,
    ) -> Result<()> {
        match self.dispatch_admission(&update).await {
            Admission::Paused => return Ok(()),
            Admission::Revoked => {
                storage::finish_update_with_reason(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ignored",
                    Some("filtered"),
                )
                .await?;
                return Ok(());
            }
            Admission::Allowed => {}
        }
        let engine = self.runtime.engine()?;
        let conversation_id = self.bind_group_conversation(&engine, &update).await?;
        match self.dispatch_admission(&update).await {
            Admission::Paused => return Ok(()),
            Admission::Revoked => {
                storage::finish_update_with_reason(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ignored",
                    Some("filtered"),
                )
                .await?;
                return Ok(());
            }
            Admission::Allowed => {}
        }
        storage::set_update_observing(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            &conversation_id,
            response_reason,
        )
        .await?;
        let user_input = group_user_input(&update);
        let message_id = format!(
            "telegram-observation:{}:{}",
            update.bot_id, update.update_id
        );
        engine
            .observe_telegram_group_message(&conversation_id, &user_input, &message_id)
            .await?;
        storage::finish_update(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            final_state,
        )
        .await?;
        Ok(())
    }

    async fn bind_group_conversation(
        &self,
        engine: &rushdino_agent::AgentEngine,
        update: &InboxRecord,
    ) -> Result<String> {
        let thread_id = update.message_thread_id.unwrap_or_default();
        if let Some((conversation_id, _)) = storage::find_group_binding(
            self.pool.as_ref(),
            update.bot_id,
            update.chat_id,
            thread_id,
        )
        .await?
        {
            let conversation = engine
                .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &conversation_id)
                .await?;
            if conversation.source != "telegram" {
                return Err(AppError::Validation(
                    "Telegram group binding points to a non-Telegram conversation".to_owned(),
                ));
            }
            return Ok(conversation_id);
        }

        let group_title = update
            .chat_title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("Telegram group");
        let title = if thread_id == 0 {
            format!("Telegram · {group_title}")
        } else {
            format!("Telegram · {group_title} · topic {thread_id}")
        };
        let conversation = engine
            .create_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, "telegram", &title)
            .await?;
        storage::insert_group_binding(
            self.pool.as_ref(),
            update.bot_id,
            update.chat_id,
            thread_id,
            &conversation.id,
            &title,
        )
        .await
    }

    async fn bind_conversation(
        &self,
        engine: &rushdino_agent::AgentEngine,
        bot_id: i64,
        chat_id: i64,
        user_id: i64,
    ) -> Result<String> {
        if let Some((bound_user, conversation_id)) =
            storage::find_binding(self.pool.as_ref(), bot_id, chat_id).await?
        {
            if bound_user != user_id {
                return Err(AppError::Validation(
                    "Telegram chat identity does not match its saved binding".to_owned(),
                ));
            }
            let conversation = engine
                .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &conversation_id)
                .await?;
            if conversation.source != "telegram" {
                return Err(AppError::Validation(
                    "Telegram binding points to a non-Telegram conversation".to_owned(),
                ));
            }
            return Ok(conversation_id);
        }

        let conversation = engine
            .create_owned_conversation(
                LOCAL_CONVERSATION_OWNER_ID,
                "telegram",
                &format!("Telegram chat {chat_id}"),
            )
            .await?;
        storage::insert_binding(
            self.pool.as_ref(),
            bot_id,
            chat_id,
            user_id,
            &conversation.id,
        )
        .await?;
        Ok(conversation.id)
    }

    async fn wait_new_run(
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
            mut approval_rx,
            mut input_rx,
        } = receivers;
        let mut approvals_open = true;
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
                approval = approval_rx.recv(), if approvals_open => match approval {
                    Some(request) => {
                        let text = format!("RushDino needs approval to run {}. Review and approve it in the RushDino desktop app.", request.tool);
                        if let Err(error) = self.enqueue_if_allowed(&update, &format!("approval:{}", request.request_id), &text, run_token.as_deref()).await {
                            tracing::warn!(error = %error, update_id = update.update_id, "failed to queue Telegram approval notice");
                        }
                    }
                    None => approvals_open = false,
                },
                input = input_rx.recv(), if inputs_open => match input {
                    Some(request) => self.notify_input(&update, request, run_token.as_deref()).await,
                    None => inputs_open = false,
                },
            }
        }

        self.approval_gate.unregister_session(&session_id).await;
        self.input_gate.unregister_session(&session_id).await;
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

    async fn notify_input(&self, update: &InboxRecord, request: InputRequest, token: Option<&str>) {
        let title = request.payload.spec.title;
        let text =
            format!("RushDino needs your input: {title}. Continue in the RushDino desktop app.");
        if let Err(error) = self
            .enqueue_if_allowed(
                update,
                &format!("input:{}", request.request_id),
                &text,
                token,
            )
            .await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to queue Telegram input notice");
        }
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
            if let Err(error) = storage::finish_update_with_reason(
                self.pool.as_ref(),
                update.bot_id,
                update.update_id,
                state,
                Some("silent"),
            )
            .await
            {
                tracing::warn!(error = %error, update_id = update.update_id, "failed to finish silent Telegram group run");
            }
            return;
        }
        if update.is_group() && state == "failed" && !update.direct_addressed {
            if let Err(error) =
                storage::finish_update(self.pool.as_ref(), update.bot_id, update.update_id, state)
                    .await
            {
                tracing::warn!(error = %error, update_id = update.update_id, "failed to finish failed Telegram group run");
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
        if let Err(error) =
            storage::finish_update(self.pool.as_ref(), update.bot_id, update.update_id, state).await
        {
            tracing::warn!(error = %error, update_id = update.update_id, "failed to finish Telegram inbox record");
        }
    }

    async fn recover_run(self: Arc<Self>, update: InboxRecord, run_id: String) {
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
                if let Err(error) = storage::finish_update(
                    self.pool.as_ref(),
                    update.bot_id,
                    update.update_id,
                    "ambiguous",
                )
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
            self.start_feedback(&update, &run_id, false).await
        };
        if initial.state == rushdino_agent::RunState::AwaitingApproval {
            let token = self.current_token();
            self.enqueue_if_allowed(
                &update,
                "recovered_approval",
                "RushDino is waiting for approval. Review the request in the RushDino desktop app.",
                token.as_deref(),
            )
            .await
            .ok();
        } else if initial.state == rushdino_agent::RunState::AwaitingInput {
            let token = self.current_token();
            self.enqueue_if_allowed(
                &update,
                "recovered_input",
                "RushDino is waiting for input. Continue in the RushDino desktop app.",
                token.as_deref(),
            )
            .await
            .ok();
        }

        let outcome = loop {
            match engine
                .wait_for_run(&run_id, Duration::from_secs(5), true)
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
        let token = self.current_token();
        self.finish_run(&update, &run_id, &engine, outcome, token.as_deref())
            .await;
        self.clear_active(&update);
    }

    async fn recover_ambiguous(&self, update: InboxRecord) -> Result<()> {
        if !update.is_group() {
            self.notify_ambiguous(&update).await?;
        }
        storage::finish_update(
            self.pool.as_ref(),
            update.bot_id,
            update.update_id,
            "ambiguous",
        )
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

    async fn enqueue_if_allowed(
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
        } else if config.telegram.allowed_user_ids.contains(&update.user_id) {
            true
        } else {
            match pairing_storage::is_paired_user(
                self.pool.as_ref(),
                &fingerprint,
                update.bot_id,
                update.user_id,
            )
            .await
            {
                Ok(paired) => paired,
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
        if config.telegram.allowed_user_ids.contains(&update.user_id) {
            return Ok(true);
        }
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        pairing_storage::is_paired_user(
            self.pool.as_ref(),
            &fingerprint,
            update.bot_id,
            update.user_id,
        )
        .await
    }

    fn current_token(&self) -> Option<String> {
        CredentialsConfig::load_from_path(&self.credentials_path)
            .ok()
            .and_then(|credentials| credentials.with_env_fallbacks().telegram_bot_token)
    }

    fn mark_active(&self, update: &InboxRecord) {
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

fn group_user_input(update: &InboxRecord) -> String {
    json!({
        "chat": {
            "id": update.chat_id,
            "title": update.chat_title,
            "type": update.chat_type,
            "thread_id": update.message_thread_id,
        },
        "sender": {
            "id": update.user_id,
            "name": update.author_display_name,
            "username": update.author_username,
        },
        "message_id": update.message_id,
        "date": update.message_date,
        "direct_addressed": update.direct_addressed,
        "reply_to": update.reply_to_message_id.map(|message_id| json!({
            "message_id": message_id,
            "sender_id": update.reply_to_author_id,
            "sender_name": update.reply_to_author_display_name,
            "sender_username": update.reply_to_author_username,
            "text": update.reply_to_text,
        })),
        "text": update.text,
    })
    .to_string()
}
