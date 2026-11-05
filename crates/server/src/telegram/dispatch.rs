use std::sync::Arc;

use serde_json::json;

use rushdino_agent::AgentEngine;
use rushdino_common::{
    config::TelegramGroupResponseMode, models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result,
};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use super::{
    runs::RunReceivers,
    storage::{self, InboxRecord, UpdateReceipt},
    Admission, TelegramGateway,
};

impl TelegramGateway {
    pub(super) async fn process_inbox(self: &Arc<Self>, bot_id: i64) -> Result<()> {
        for update in storage::inbox_to_process(self.pool.as_ref(), bot_id).await? {
            if update.state == "received"
                && !update.author_is_bot
                && self.answer_waiting_input(&update).await?
            {
                continue;
            }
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
        if !self.admitted(&update).await? {
            return Ok(());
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
            UpdateReceipt::new(self.pool.as_ref(), &update)
                .finish_with_reason("failed", Some("filtered"))
                .await?;
            return Ok(());
        }
        let engine = self.runtime.engine()?;
        let conversation_id = self
            .bind_conversation(&engine, update.bot_id, update.chat_id, update.user_id)
            .await?;
        if !self.admitted(&update).await? {
            return Ok(());
        }
        let input = update.text.clone();
        self.start_run(update, engine, &conversation_id, "direct", input)
            .await
    }

    async fn dispatch_group(self: &Arc<Self>, update: InboxRecord) -> Result<()> {
        if check_body_size(update.text.len()).is_err() {
            UpdateReceipt::new(self.pool.as_ref(), &update)
                .finish_with_reason("ignored", Some("filtered"))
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
        if update.author_is_bot && !update.direct_addressed {
            return UpdateReceipt::new(self.pool.as_ref(), &update)
                .finish_with_reason("ignored", Some("mentions_only"))
                .await;
        }
        let thread_id = update.message_thread_id.unwrap_or_default();
        let proactive = !update.author_is_bot
            && !update.direct_addressed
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

        if update.author_is_bot
            && storage::group_bot_limit_reached(self.pool.as_ref(), &update).await?
        {
            return UpdateReceipt::new(self.pool.as_ref(), &update)
                .finish_with_reason("ignored", Some("bot_limit"))
                .await;
        }

        let response_reason = if update.direct_addressed {
            "direct"
        } else {
            "proactive"
        };

        let engine = self.runtime.engine()?;
        let conversation_id = self.bind_group_conversation(&engine, &update).await?;
        if !self.admitted(&update).await? {
            return Ok(());
        }
        let input = group_user_input(&update, self.sender_is_owner(&update).await?);
        self.start_run(update, engine, &conversation_id, response_reason, input)
            .await
    }

    /// Records the dispatch, submits `input` as a run in `conversation_id` and waits for it
    /// in the background.
    async fn start_run(
        self: &Arc<Self>,
        update: InboxRecord,
        engine: Arc<AgentEngine>,
        conversation_id: &str,
        response_reason: &str,
        input: String,
    ) -> Result<()> {
        let trusted_operator = !update.is_group() && self.sender_is_owner(&update).await?;
        let receipt = UpdateReceipt::new(self.pool.as_ref(), &update);
        receipt
            .dispatching(conversation_id, response_reason)
            .await?;

        let session_id = format!("telegram:{}:{}", update.bot_id, update.update_id);
        let input_rx = self.input_gate.register_session(&session_id).await;
        let submitted =
            match crate::run_overrides::resolve_main_run_overrides(self.runtime.as_ref(), None)
                .await
            {
                Ok(overrides) if trusted_operator => {
                    engine
                        .submit_http_run_with_overrides(
                            &session_id,
                            conversation_id,
                            &input,
                            overrides,
                        )
                        .await
                }
                Ok(overrides) => {
                    engine
                        .submit_untrusted_http_run_with_overrides(
                            &session_id,
                            conversation_id,
                            &input,
                            overrides,
                        )
                        .await
                }
                Err(error) => Err(error),
            };
        let (run, result_rx) = match submitted {
            Ok(result) => result,
            Err(_) => {
                self.input_gate.unregister_session(&session_id).await;
                if !update.is_group() {
                    self.enqueue_if_allowed(
                        &update,
                        "result",
                        "The request could not be started. Check RushDino desktop for details.",
                        None,
                    )
                    .await?;
                }
                receipt.finish("failed").await?;
                return Ok(());
            }
        };
        let feedback = self.start_feedback(&update, &run.id).await;
        self.mark_active(&update);
        if let Err(error) = receipt.running(&run.id).await {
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
        if !self.admitted(&update).await? {
            return Ok(());
        }
        let engine = self.runtime.engine()?;
        let conversation_id = self.bind_group_conversation(&engine, &update).await?;
        if !self.admitted(&update).await? {
            return Ok(());
        }
        let receipt = UpdateReceipt::new(self.pool.as_ref(), &update);
        receipt.observing(&conversation_id, response_reason).await?;
        let user_input = group_user_input(&update, self.sender_is_owner(&update).await?);
        let message_id = format!(
            "telegram-observation:{}:{}",
            update.bot_id, update.update_id
        );
        engine
            .observe_telegram_group_message(&conversation_id, &user_input, &message_id)
            .await?;
        receipt.finish(final_state).await?;
        Ok(())
    }

    /// Whether `update` may be dispatched now; a revoked destination finishes it as filtered.
    async fn admitted(&self, update: &InboxRecord) -> Result<bool> {
        match self.dispatch_admission(update).await {
            Admission::Paused => Ok(false),
            Admission::Revoked => {
                UpdateReceipt::new(self.pool.as_ref(), update)
                    .finish_with_reason("ignored", Some("filtered"))
                    .await?;
                Ok(false)
            }
            Admission::Allowed => Ok(true),
        }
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
            return telegram_conversation(engine, conversation_id, "Telegram group binding").await;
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
            return telegram_conversation(engine, conversation_id, "Telegram binding").await;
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
}

async fn telegram_conversation(
    engine: &AgentEngine,
    conversation_id: String,
    binding: &str,
) -> Result<String> {
    let conversation = engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &conversation_id)
        .await?;
    if conversation.source != "telegram" {
        return Err(AppError::Validation(format!(
            "{binding} points to a non-Telegram conversation"
        )));
    }
    Ok(conversation_id)
}

/// `owner` says the sender is the paired or an allowed owner, whose words are the user's.
fn group_user_input(update: &InboxRecord, owner: bool) -> String {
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
            "is_bot": update.author_is_bot,
            "owner": owner,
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
