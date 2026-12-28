use std::sync::Arc;

use tokio::sync::oneshot;
use uuid::Uuid;

use rushdino_common::{
    models::LOCAL_CONVERSATION_OWNER_ID,
    timing::{self, Stage},
    AppError, Result,
};

use super::{accepts_new_work, AdmissionOrigin, RunStart};
use crate::{
    caller::{self, Caller},
    engine::{
        context::title_from, AgentEngine, AssistantRunJob, AssistantRunOutput,
        AssistantRunOverrides,
    },
    runtime::{
        AgentRuntime, AssistantRunParams, RunDetail, RunListFilter, RunOriginMetadata, RunSnapshot,
    },
};

pub enum AtomicRunAdmission {
    Accepted(serde_json::Value),
    Replayed(Option<serde_json::Value>),
}

impl AgentEngine {
    /// Resolve persisted addresses by exact bot ID. Only unaddressed chats use the default bot.
    async fn direct_target(
        &self,
        source: &str,
        conversation: &str,
        overrides: &mut AssistantRunOverrides,
    ) -> Result<String> {
        let target = match source {
            "desktop_peer" => conversation.strip_prefix("desktop-peer:"),
            rushdino_common::models::TELEGRAM_DM_SOURCE => conversation
                .strip_prefix("telegram-dm:")
                .and_then(|rest| rest.split_once(':'))
                .map(|(bot, _)| bot),
            _ => return Ok(self.agent_manager.get_main().id),
        };
        let bot = target
            .and_then(|id| self.agent_manager.get_by_id(id))
            .ok_or_else(|| AppError::NotFound("Direct chat bot unavailable".into()))?;
        let active:bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' AND kind='user' AND parent_id IS NULL AND archived_at IS NULL)")
            .bind(conversation).fetch_one(self.pool.as_ref()).await?;
        if !active {
            return Err(AppError::Validation("Direct chat unavailable".into()));
        }
        if overrides.provider.is_none() && overrides.model.is_none() {
            // A profile/model pair is an explicit pin. A custom endpoint may serve
            // that model without advertising it in its discovery catalog.
            let choice = match (bot.profile_id.as_deref(), bot.model.as_deref()) {
                (Some(profile), Some(model))
                    if !profile.trim().is_empty() && !model.trim().is_empty() =>
                {
                    self.background.assignment_pinned(profile, model).await?
                }
                _ => self.background.available_for_bot(&bot).await?,
            };
            overrides.provider = Some(choice.provider);
            overrides.provider_name = Some(choice.provider_name);
            overrides.model = Some(choice.model);
            overrides.profile_id = choice.profile_id;
        }
        overrides.thinking_level = overrides.thinking_level.take().or(bot.effort);
        Ok(bot.id)
    }

    /// Atomically checks idempotency/maintenance, writes the completed admission receipt and queued
    /// run row in one `BEGIN IMMEDIATE` transaction, then enters the conversation lane under lock.
    pub async fn start_run_with_receipt(
        self: &Arc<Self>,
        caller: Option<&Caller>,
        start: RunStart<'_>,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<AtomicRunAdmission> {
        self.start_with_source(caller, start, logical_owner, request_id, digest, None)
            .await
    }

    /// Admit a paired DM and its immutable return address in the same transaction.
    pub async fn start_telegram_run(
        self: &Arc<Self>,
        origin: &crate::tasks::TaskOrigin,
        text: &str,
        task_allowed: bool,
    ) -> Result<AtomicRunAdmission> {
        let session_id = Uuid::new_v4().to_string();
        let digest = rushdino_common::digest::sha256_null_delimited(&[
            &origin.conversation_id,
            &origin.source_message_id,
        ]);
        self.start_with_source(
            None,
            RunStart {
                session_id: &session_id,
                conversation_id: &origin.conversation_id,
                message: text,
                overrides: Default::default(),
            },
            &origin.conversation_id,
            &origin.source_message_id,
            &digest,
            Some((origin, task_allowed)),
        )
        .await
    }

    async fn start_with_source(
        self: &Arc<Self>,
        caller: Option<&Caller>,
        start: RunStart<'_>,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
        telegram: Option<(&crate::tasks::TaskOrigin, bool)>,
    ) -> Result<AtomicRunAdmission> {
        let RunStart {
            session_id,
            conversation_id,
            message,
            mut overrides,
        } = start;
        if let Some(caller) = caller {
            match &caller.context().space_binding {
                crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. } => {
                    let mission = caller
                        .mission_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            AppError::Validation(
                                "a fenced turn without a mission cannot start another turn".into(),
                            )
                        })?;
                    overrides.mission_id = Some(mission);
                }
                crate::space_binding::SpaceBinding::DesktopSpace { mission_id, .. } => {
                    overrides.mission_id = Some(mission_id.clone());
                }
                crate::space_binding::SpaceBinding::None => {}
            }
        }
        let space_mission: Option<String> = sqlx::query_scalar(
            "SELECT mission_id FROM space_files WHERE conversation_id = ?1 LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        if let Some(bound_mission) = space_mission.filter(|s| !s.trim().is_empty()) {
            if overrides
                .mission_id
                .as_deref()
                .is_some_and(|m| m != bound_mission)
            {
                return Err(AppError::Validation(
                    "conversation belongs to a different Space mission".into(),
                ));
            }
            overrides.mission_id = Some(bound_mission);
        }
        let conversation = self
            .conversation
            .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, conversation_id)
            .await?;
        caller::may_start_turn(caller)?;
        let user_input = caller::turn_input(caller, message);
        let bot_id = self
            .direct_target(&conversation.source, conversation_id, &mut overrides)
            .await?;
        if !accepts_new_work(&conversation.source, &conversation.id, &bot_id) {
            return Err(AppError::Validation(
                "Historical chats are read-only".into(),
            ));
        }
        self.safety.check_spend_budget().await?;

        let mission_id = overrides.mission_id.clone();
        let provider = overrides.provider.as_ref().unwrap_or(&self.provider);
        let provider_name = overrides
            .provider_name
            .clone()
            .unwrap_or_else(|| self.provider_name.clone());
        let model = overrides
            .model
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let thinking_level_override = overrides.thinking_level;
        let source = if overrides.recovery_attempt > 0 {
            Some("recovery".to_owned())
        } else {
            None
        };

        let origin = if caller.is_none() {
            AdmissionOrigin::DirectOperator
        } else {
            AdmissionOrigin::Untrusted
        };

        // Lock order invariant: acquire the conversation lane lock BEFORE opening SQLite write tx.
        let guard = self.runtime.lock_lane_owned(conversation_id).await;
        let run_id = Uuid::new_v4().to_string();
        let receipt = serde_json::json!({
            "run": {
                "id": run_id,
                "state": "queued",
                "outcome": "pending",
                "error": null
            }
        });

        timing::scope(&run_id, "admission", async {
            let admission = Stage::new("admission", "total");
            let mut tx = match timing::begin(&self.pool, "admission", true).await {
                Ok(tx) => tx,
                Err(error) => {
                    self.runtime.retire_if_idle_owned(conversation_id, &guard);
                    drop(guard);
                    return Err(error.into());
                }
            };
            match crate::runtime::store::RunStore::lookup_run_command_in(
                &mut tx,
                logical_owner,
                request_id,
                digest,
            )
            .await
            {
                Ok(Some(prior)) => {
                    drop(tx);
                    self.runtime.retire_if_idle_owned(conversation_id, &guard);
                    drop(guard);
                    return Ok(AtomicRunAdmission::Replayed(prior.receipt().cloned()));
                }
                Ok(None) => {}
                Err(error) => {
                    drop(tx);
                    self.runtime.retire_if_idle_owned(conversation_id, &guard);
                    drop(guard);
                    return Err(error);
                }
            }
            let title =
                title_from(caller::agent_turn(&user_input).map_or(&user_input, |(_, words)| words));
            let params = AssistantRunParams {
                session_id,
                conversation_id,
                title,
                input_text: &user_input,
                provider: &provider_name,
                model: &model,
                fallback_profile_id: overrides.profile_id.as_deref(),
                origin: RunOriginMetadata { source },
                parent_session_id: conversation.parent_id.as_deref(),
                parent_run_id: None,
                selected_skills: &overrides.selected_skills,
            };
            let job = AssistantRunJob {
                bot_id,
                run_id: run_id.clone(),
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.clone(),
                origin,
                provider_override: overrides.provider,
                provider_name: provider_name.clone(),
                model: model.clone(),
                thinking_level_override,
                mission_id,
                ephemeral_context: overrides.ephemeral_context,
                recovery_attempt: overrides.recovery_attempt,
                completion_tx: None,
            };
            self.commit_and_enqueue_run(
                tx,
                guard,
                params,
                job,
                Some((logical_owner, request_id, digest, &receipt)),
                telegram,
            )
            .await?;
            admission.finish();
            Ok(AtomicRunAdmission::Accepted(receipt))
        })
        .await
    }

    pub async fn submit_http_run_with_overrides(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
    )> {
        self.admit_assistant_run(
            session_id,
            conversation_id,
            user_input,
            AdmissionOrigin::DirectOperator,
            overrides,
        )
        .await
    }

    /// Checks the conversation accepts new work, picks the model, queues the
    /// run in its conversation lane and starts it when the lane is free.
    pub(super) async fn admit_assistant_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        mut overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
    )> {
        self.safety.check_spend_budget().await?;
        let (completion_tx, result_rx) = oneshot::channel();
        let mut mission_id = overrides.mission_id.clone();
        let space_mission: Option<String> = sqlx::query_scalar(
            "SELECT mission_id FROM space_files WHERE conversation_id = ?1 LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        if let Some(bound_mission) = space_mission.filter(|s| !s.trim().is_empty()) {
            if mission_id.as_deref().is_some_and(|m| m != bound_mission) {
                return Err(AppError::Validation(
                    "conversation belongs to a different Space mission".into(),
                ));
            }
            mission_id = Some(bound_mission);
        }
        let conversation = self
            .conversation
            .get_owned_conversation("local", conversation_id)
            .await?;
        let bot_id = self
            .direct_target(&conversation.source, conversation_id, &mut overrides)
            .await?;
        if !accepts_new_work(&conversation.source, &conversation.id, &bot_id) {
            return Err(rushdino_common::AppError::Validation(
                "Historical chats are read-only".into(),
            ));
        }
        let provider = overrides.provider.as_ref().unwrap_or(&self.provider);
        let provider_name = overrides
            .provider_name
            .clone()
            .unwrap_or_else(|| self.provider_name.clone());
        let model = overrides
            .model
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let thinking_level_override = overrides.thinking_level;
        let source: Option<String> = if overrides.recovery_attempt > 0 {
            Some("recovery".into())
        } else {
            None
        };

        // Lock order invariant: acquire the conversation lane lock BEFORE opening SQLite write tx.
        let guard = self.runtime.lock_lane_owned(conversation_id).await;
        let run_id = Uuid::new_v4().to_string();
        timing::scope(&run_id, "admission", async {
            let admission = Stage::new("admission", "total");
            let tx = match timing::begin(&self.pool, "admission", true).await {
                Ok(tx) => tx,
                Err(error) => {
                    self.runtime.retire_if_idle_owned(conversation_id, &guard);
                    drop(guard);
                    return Err(error.into());
                }
            };
            let title =
                title_from(caller::agent_turn(user_input).map_or(user_input, |(_, words)| words));
            let params = AssistantRunParams {
                session_id,
                conversation_id,
                title,
                input_text: user_input,
                provider: &provider_name,
                model: &model,
                fallback_profile_id: overrides.profile_id.as_deref(),
                origin: RunOriginMetadata { source },
                parent_session_id: conversation.parent_id.as_deref(),
                parent_run_id: None,
                selected_skills: &overrides.selected_skills,
            };
            crate::source_reads::seed_outside(&run_id, &overrides.outside_sources);
            let job = AssistantRunJob {
                bot_id,
                run_id: run_id.clone(),
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                origin,
                provider_override: overrides.provider,
                provider_name: provider_name.clone(),
                model: model.clone(),
                thinking_level_override,
                mission_id,
                ephemeral_context: overrides.ephemeral_context,
                recovery_attempt: overrides.recovery_attempt,
                completion_tx: Some(completion_tx),
            };
            let snapshot = self
                .commit_and_enqueue_run(tx, guard, params, job, None, None)
                .await?;
            admission.finish();
            Ok((snapshot, result_rx))
        })
        .await
    }

    async fn commit_and_enqueue_run(
        self: &Arc<Self>,
        mut tx: sqlx::Transaction<'_, sqlx::Sqlite>,
        mut guard: tokio::sync::OwnedMutexGuard<crate::runtime::service::ConversationLane>,
        params: AssistantRunParams<'_>,
        job: AssistantRunJob,
        receipt_record: Option<(&str, &str, &str, &serde_json::Value)>,
        telegram: Option<(&crate::tasks::TaskOrigin, bool)>,
    ) -> Result<RunSnapshot> {
        let conversation_id = job.conversation_id.clone();
        let run_id = job.run_id.clone();
        if self.safety.maintenance.maintenance() {
            drop(tx);
            self.runtime.retire_if_idle_owned(&conversation_id, &guard);
            drop(guard);
            return Err(AppError::Conflict(
                "update_maintenance: server is preparing for an update".into(),
            ));
        }
        let body = Stage::new("admission", "body");
        if let Some((logical_owner, request_id, digest, receipt)) = receipt_record {
            if let Err(error) = crate::runtime::store::RunStore::insert_completed_run_command_in(
                &mut tx,
                logical_owner,
                request_id,
                digest,
                &run_id,
                receipt,
            )
            .await
            {
                drop(tx);
                self.runtime.retire_if_idle_owned(&conversation_id, &guard);
                drop(guard);
                return Err(error);
            }
        }
        let inserted: Result<()> = async {
            AgentRuntime::insert_assistant_run_in(&mut tx, &run_id, params).await?;
            if let Some((origin,task_allowed))=telegram {
                let account=origin.account_id.as_deref().unwrap_or_default();
                let thread=origin.thread_id.as_deref().unwrap_or_default();
                let expected=format!("telegram-dm:{}:{account}:{}{}",job.bot_id,origin.requester_id,origin.thread_id.as_ref().map(|t| format!(":{t}")).unwrap_or_default());
                if conversation_id!=expected || origin.reply_bot_id!=job.bot_id || !crate::operator_chat::is_dm(&job.bot_id,&conversation_id) {
                    return Err(AppError::Validation("Invalid Telegram reply address".into()));
                }
                let inserted=sqlx::query("INSERT INTO telegram_dm_replies(session_id,run_id,conversation_id,bot_id,account_id,chat_id,thread_id,message_id)
                    SELECT ?1,?2,?3,b.id,?5,c.allowed_chat_id,NULLIF(?7,''),?8 FROM bots b JOIN bot_telegram_connections c ON c.agent_id=b.id
                    WHERE b.id=?4 AND c.enabled=1 AND c.allowed_chat_id=?6")
                    .bind(&job.session_id).bind(&run_id).bind(&conversation_id).bind(&job.bot_id).bind(account)
                    .bind(&origin.requester_id).bind(thread).bind(&origin.source_message_id).execute(&mut *tx).await?;
                if inserted.rows_affected()!=1 {return Err(AppError::Conflict("Telegram pairing changed".into()));}
                sqlx::query("INSERT OR IGNORE INTO telegram_inbound_messages(bot_id,account_id,chat_id,thread_id,message_id) VALUES(?,?,?,?,?)")
                    .bind(&job.bot_id).bind(account).bind(&origin.requester_id).bind(thread).bind(&origin.source_message_id).execute(&mut *tx).await?;
                if task_allowed {
                    sqlx::query("INSERT INTO task_external_sources(receipt_id,origin) VALUES(?,?)")
                        .bind(&run_id).bind(sqlx::types::Json(origin)).execute(&mut *tx).await?;
                }
            } else if job.recovery_attempt>0 && conversation_id.starts_with("telegram-dm:") {
                sqlx::query("UPDATE telegram_dm_replies SET run_id=? WHERE session_id=? AND conversation_id=? AND bot_id=? AND state='pending'")
                    .bind(&run_id).bind(&job.session_id).bind(&conversation_id).bind(&job.bot_id).execute(&mut *tx).await?;
            }
            if conversation_id.starts_with("desktop-peer:")
                && job.origin == AdmissionOrigin::DirectOperator
            {
                crate::agent_message_store::insert_structured(
                    &mut tx,
                    crate::agent_message_store::SendMessageOptions {
                        id: Some(run_id.clone()),
                        from: crate::team_ops::OPERATOR_ID.into(),
                        to: job.bot_id.clone(),
                        content: job.user_input.clone(),
                        state: crate::agent_message_store::AgentMessageState::Processed,
                        root_run_id: Some(run_id.clone()),
                        root_chat_conversation_id: Some(conversation_id.clone()),
                        ..Default::default()
                    },
                )
                .await?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = inserted {
            drop(tx);
            self.runtime.retire_if_idle_owned(&conversation_id, &guard);
            drop(guard);
            if error.to_string().contains("update_maintenance") {
                return Err(AppError::Conflict(
                    "update_maintenance: server is preparing for an update".into(),
                ));
            }
            return Err(error);
        }
        body.finish();
        if let Err(error) = timing::measure("admission", "commit", tx.commit()).await {
            self.runtime.retire_if_idle_owned(&conversation_id, &guard);
            drop(guard);
            return Err(error.into());
        }

        self.pending_assistant_runs
            .hold(job, Some(self.clone()))
            .await;
        let (snapshot, start_now) = match self
            .runtime
            .enqueue_committed_run_under_guard(&conversation_id, &run_id, &mut guard)
            .await
        {
            Ok(admitted) => admitted,
            Err(error) => {
                self.pending_assistant_runs.take(&run_id).await;
                drop(guard);
                return Err(error);
            }
        };
        drop(guard);
        self.runtime.notify_run_snapshot(&snapshot).await;
        if let Some(trace_id) = &snapshot.trace_id {
            timing::bind_trace(trace_id);
        }
        if start_now {
            self.launch_held_run(&run_id).await;
        }
        Ok(snapshot)
    }

    /// Spawns a held run; a run its lane has already taken is left alone.
    pub(crate) async fn launch_held_run(self: &Arc<Self>, run_id: &str) {
        if let Some(job) = self.pending_assistant_runs.take(run_id).await {
            self.clone().spawn_assistant_run(job);
        }
    }

    /// The runs `filter` wants of the sessions `caller` reads (`caller::SessionReach`), as
    /// `ensure_sees_run` decides for one run.
    pub async fn list_runs(
        &self,
        mut filter: RunListFilter,
        caller: Option<&Caller>,
    ) -> Result<Vec<RunSnapshot>> {
        filter.reach = Some(caller::SessionReach::of(caller));
        self.runtime.list_runs(filter).await
    }

    /// A run with its latest events; a run `caller` does not see is not found.
    pub async fn get_run_detail(
        &self,
        run_id: &str,
        event_limit: i64,
        caller: Option<&Caller>,
    ) -> Result<RunDetail> {
        self.ensure_sees_run(run_id, caller).await?;
        self.runtime.get_run_detail(run_id, event_limit).await
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunSnapshot> {
        self.runtime.get_run(run_id).await
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<RunSnapshot> {
        let outcome = self.runtime.abort_run(run_id).await?;
        if outcome.removed_from_queue {
            if let Some(job) = self.pending_assistant_runs.take(run_id).await {
                if let Some(tx) = job.completion_tx {
                    let _ = tx.send(Err("run aborted before execution started".to_owned()));
                }
            }
        }
        Ok(outcome.snapshot)
    }

    pub async fn list_session_runs(
        &self,
        conversation_id: &str,
        limit: i64,
    ) -> Result<Vec<RunSnapshot>> {
        self.runtime.list_session_runs(conversation_id, limit).await
    }
}
