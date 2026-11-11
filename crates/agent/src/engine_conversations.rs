use std::collections::HashSet;

use rushdino_common::models::{ConversationKind, Role};
use rushdino_common::{models::Message, Result};
use rushdino_providers::{catalog::context_budget, Provider};

impl crate::engine::AgentEngine {
    pub async fn list_owned_conversations(
        &self,
        owner_id: &str,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_owned_conversations(owner_id).await
    }

    pub async fn get_owned_conversation(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<rushdino_common::models::Conversation> {
        self.conversation.get_owned_conversation(owner_id, id).await
    }

    pub async fn create_owned_conversation(
        &self,
        owner_id: &str,
        source: &str,
        title: &str,
    ) -> Result<rushdino_common::models::Conversation> {
        self.conversation
            .create_owned_conversation(owner_id, source, title)
            .await
    }

    pub async fn list_project_conversations(
        &self,
        owner_id: &str,
        project_id: &str,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation
            .list_project_conversations(owner_id, project_id)
            .await
    }

    pub async fn list_conversations(&self) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_conversations().await
    }

    pub async fn list_agent_conversations(
        &self,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_agent_conversations().await
    }

    pub async fn latest_usage_metric(
        &self,
        conversation_id: &str,
    ) -> Result<Option<crate::usage_metrics_store::UsageMetricSnapshot>> {
        self.usage_metrics
            .latest_usage_for_conversation(conversation_id)
            .await
    }

    /// Returns the response duration in milliseconds for the most recent completed
    /// run associated with this conversation. Returns `None` if no completed run exists
    /// or if timing data is unavailable.
    pub async fn latest_run_timing_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<i64>> {
        let runs = self
            .runtime
            .list_runs(crate::runtime::RunListFilter {
                conversation_id: Some(conversation_id.to_owned()),
                state: Some(crate::runtime::RunState::Completed),
                limit: 1,
                ..Default::default()
            })
            .await?;

        let Some(run) = runs.into_iter().next() else {
            return Ok(None);
        };

        let (Some(started), Some(completed)) = (run.started_at, run.completed_at) else {
            return Ok(None);
        };

        let Ok(start) = chrono::DateTime::parse_from_rfc3339(&started) else {
            return Ok(None);
        };
        let Ok(end) = chrono::DateTime::parse_from_rfc3339(&completed) else {
            return Ok(None);
        };

        Ok(Some((end - start).num_milliseconds()))
    }

    pub async fn get_conversation_messages(&self, id: &str) -> Result<Vec<Message>> {
        let mut messages = self.conversation.get_messages(id).await?;
        let ids = messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let links = self.tracer.traces_for_messages(&ids).await;
        for message in &mut messages {
            if let Some(trace_id) = links.get(&message.id) {
                message.trace_id = Some(trace_id.clone());
            }
        }
        Ok(messages)
    }

    /// Rebinds the conversation to the current prompt snapshot without clearing history.
    /// Returns `false` when the bound Epoch already matches the latest snapshot.
    pub async fn refresh_conversation_prompt(&self, conversation_id: &str) -> Result<bool> {
        let conversation = self.conversation.get_conversation(conversation_id).await?;
        if conversation.kind != ConversationKind::User {
            return Err(rushdino_common::AppError::Validation(
                "Only user conversations can refresh their prompt.".to_owned(),
            ));
        }
        self.runtime
            .with_idle_conversation_lane(conversation_id, async {
                let Some(binding) = self.epochs.conversation_binding(conversation_id).await? else {
                    return Ok(false);
                };
                let fresh = self
                    .conversation_snapshot(conversation_id, binding.variant)
                    .await;
                if binding.epoch.digest == fresh.digest() {
                    return Ok(false);
                }
                self.retire_bootstrap();
                let epoch = self
                    .epochs
                    .rebind_conversation(conversation_id, binding.variant, fresh)
                    .await?;
                self.pending_epoch_cache
                    .store(conversation_id, &epoch.id, false);
                Ok(true)
            })
            .await
    }

    /// Manually summarize older context while preserving the transcript. Returns `false` when
    /// there is only the latest exchange or no eligible history to summarize.
    pub async fn compact_conversation(
        &self,
        conversation_id: &str,
        provider: &Provider,
        model: &str,
    ) -> Result<bool> {
        self.compact_conversation_mode(conversation_id, provider, model, None)
            .await
    }

    /// A preliminary check; admission and publication recheck the same policy under the lane.
    pub async fn idle_compaction_candidate(
        &self,
        id: &str,
        settings: &rushdino_common::config::AutoCompactionConfig,
    ) -> Result<Option<crate::ContextMeasurement>> {
        settings.validate()?;
        if !settings.enabled {
            return Ok(None);
        }
        let mut connection = self.pool.acquire().await?;
        let Some(measured) = crate::idle_compaction::measurement(&mut connection, id).await? else {
            return Ok(None);
        };
        let limit = context_budget(&measured.model, self.config.max_context_tokens);
        if crate::idle_compaction::eligible(
            &mut connection,
            id,
            &measured.provider,
            &measured.model,
            limit,
            chrono::Utc::now(),
            settings,
        )
        .await?
        {
            Ok(Some(measured))
        } else {
            Ok(None)
        }
    }

    /// Summarize an idle session using its measured model and preserving owner-specific Epochs.
    pub async fn compact_idle_conversation(
        &self,
        conversation_id: &str,
        provider: &Provider,
        model: &str,
        settings: &rushdino_common::config::AutoCompactionConfig,
    ) -> Result<bool> {
        settings.validate()?;
        if !settings.enabled {
            return Ok(false);
        }
        self.compact_conversation_mode(conversation_id, provider, model, Some(settings))
            .await
    }

    async fn compact_conversation_mode(
        &self,
        conversation_id: &str,
        provider: &Provider,
        model: &str,
        idle: Option<&rushdino_common::config::AutoCompactionConfig>,
    ) -> Result<bool> {
        let conversation = self.conversation.get_conversation(conversation_id).await?;
        if idle.is_none() && conversation.kind != ConversationKind::User {
            return Err(rushdino_common::AppError::Validation(
                "Only user conversations can be compacted manually.".to_owned(),
            ));
        }
        let context_model = format!("{}/{model}", provider.label());
        self.runtime
            .with_idle_conversation_lane(conversation_id, async {
                let max_tokens = context_budget(model, self.config.max_context_tokens);
                if let Some(settings) = idle {
                    if !crate::idle_compaction::eligible(
                        &mut *self.pool.acquire().await?,
                        conversation_id,
                        provider.label(),
                        model,
                        max_tokens,
                        chrono::Utc::now(),
                        settings,
                    )
                    .await?
                    {
                        return Ok(false);
                    }
                }
                let mut messages = self
                    .conversation
                    .context_messages_for_compaction(conversation_id, &context_model)
                    .await?;
                let persisted_ids: HashSet<String> =
                    messages.iter().map(|message| message.id.clone()).collect();
                let mut prefix = Message::new(
                    uuid::Uuid::new_v4().to_string(),
                    Role::System,
                    String::new(),
                );
                prefix.is_ephemeral = Some(true);
                messages.insert(0, prefix);

                if !crate::compaction::needs_manual_compaction(
                    &messages,
                    max_tokens,
                    &self.config.compaction,
                ) {
                    return Ok(false);
                }
                let auth_method = match provider.kind_and_auth().1 {
                    rushdino_common::config::AuthMethod::ApiKey => "apikey",
                    rushdino_common::config::AuthMethod::OAuth => "oauth",
                    rushdino_common::config::AuthMethod::None => "none",
                };
                let trace = crate::tracing::TraceContext::root(
                    self.tracer.clone(),
                    uuid::Uuid::new_v4().to_string(),
                    crate::tracing::ModelIdentity {
                        provider: provider.label().to_owned(),
                        model: model.to_owned(),
                        auth_method: auth_method.to_owned(),
                    },
                    crate::tracing::SpanStart {
                        input_excerpt: Some(if idle.is_some() {
                            "Idle session context compaction"
                        } else {
                            "Manual conversation compaction"
                        }),
                        attributes: Some(serde_json::json!({"purpose":"compaction"})),
                        attribution: crate::tracing::Attribution {
                            conversation_id: Some(conversation_id.to_owned()),
                            ..Default::default()
                        },
                        ..crate::tracing::SpanStart::new(
                            crate::tracing::SpanKind::Request,
                            "request",
                        )
                    },
                );
                let result: Result<bool> = async {
                    let (compacted, changed) = crate::tracing::scope::within(
                        Some(&trace),
                        crate::compaction::compact_messages_manually(
                            provider,
                            &messages,
                            max_tokens,
                            &self.config.compaction,
                        ),
                    )
                    .await?;
                    if !changed {
                        return Ok(false);
                    }

                    let (summary_index, summary) = compacted
                        .iter()
                        .enumerate()
                        .rev()
                        .find_map(|(index, message)| {
                            (!persisted_ids.contains(&message.id))
                                .then(|| crate::compaction::summary_of(message).map(|s| (index, s)))
                                .flatten()
                        })
                        .ok_or_else(|| {
                            rushdino_common::AppError::Agent(
                                "Manual compaction did not produce a summary exchange.".to_owned(),
                            )
                        })?;
                    let start_message_id = compacted
                        .iter()
                        .skip(summary_index + 2)
                        .find(|message| {
                            persisted_ids.contains(&message.id)
                                && message.role != Role::System
                                && message.is_ephemeral != Some(true)
                        })
                        .map(|message| message.id.clone())
                        .ok_or_else(|| {
                            rushdino_common::AppError::Agent(
                                "Manual compaction did not retain a stored conversation message."
                                    .to_owned(),
                            )
                        })?;

                    let fresh = if conversation.kind == ConversationKind::User {
                        Some(
                            self.conversation_snapshot(
                                conversation_id,
                                crate::epoch::PromptVariant::Operator,
                            )
                            .await,
                        )
                    } else {
                        None
                    };
                    let compacted = self
                        .conversation
                        .persist_context_compaction(
                            conversation_id,
                            &context_model,
                            &start_message_id,
                            summary,
                            crate::epoch::PromptVariant::Operator,
                            fresh,
                            idle.map(|settings| (provider.label(), model, max_tokens, settings)),
                        )
                        .await?;
                    if compacted && conversation.kind == ConversationKind::User {
                        self.retire_bootstrap();
                        if let Ok(Some(binding)) =
                            self.epochs.conversation_binding(conversation_id).await
                        {
                            self.pending_epoch_cache.store(
                                conversation_id,
                                &binding.epoch.id,
                                false,
                            );
                        }
                    }
                    Ok(compacted)
                }
                .await;
                match result {
                    Ok(compacted) => {
                        trace.finish_ok(None);
                        Ok(compacted)
                    }
                    Err(error) => {
                        trace.finish_error(Some(&error.to_string()));
                        Err(error)
                    }
                }
            })
            .await
    }

    /// Ensure the desktop conversation exists.
    pub async fn ensure_app_conversations(&self) -> Result<rushdino_common::models::Conversation> {
        self.conversation
            .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
            .await
    }

    pub async fn get_session_record(
        &self,
        id: &str,
    ) -> Result<crate::conversation::ConversationRecord> {
        self.conversation.get_conversation_record(id).await
    }

    pub async fn reset_session(&self, id: &str) -> Result<()> {
        self.conversation.reset_conversation(id).await?;
        self.process_launcher
            .processes
            .stop_conversation(id, crate::background_processes::reason::RESET)
            .await;
        self.runtime.caller_tokens().revoke_conversation(id);
        let cleared = self.runtime.delete_session_runs(id).await?;
        self.pending_assistant_runs.clear(&cleared).await;
        Ok(())
    }
}
