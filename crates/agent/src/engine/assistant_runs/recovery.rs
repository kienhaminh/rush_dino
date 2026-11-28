use std::collections::HashMap;
use std::sync::Arc;

use uuid::Uuid;

use rushdino_common::Result;
use rushdino_providers::Provider;

use super::{AdmissionOrigin, PendingMainRecovery, RecoveryMetadata};
use crate::{
    caller::{self, Caller, Turn},
    engine::{AgentEngine, AssistantRunJob, AssistantRunOverrides},
};

impl AgentEngine {
    async fn fail_saved_approval(
        &self,
        root: &str,
        checkpoint: &serde_json::Value,
        reason: &str,
    ) -> Result<()> {
        let mut frames = vec![checkpoint];
        let mut ids = std::collections::HashSet::from([root]);
        while let Some(frame) = frames.pop() {
            if let Some(id) = frame["metadata"]["child_run_id"].as_str() {
                ids.insert(id);
            }
            if let Some(children) = frame["react"]["children"].as_object() {
                frames.extend(children.values());
            }
        }
        for id in ids {
            if let Ok(run) = self.runtime.get_run(id).await {
                if !matches!(
                    run.state,
                    crate::runtime::RunState::Completed
                        | crate::runtime::RunState::Failed
                        | crate::runtime::RunState::Aborted
                ) {
                    self.runtime.mark_failed(id, reason).await?;
                }
            }
        }
        Ok(())
    }

    pub async fn recover_shell_approvals(
        self: &Arc<Self>,
        mut providers: HashMap<String, std::result::Result<Arc<Provider>, String>>,
    ) -> Result<()> {
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        for (run_id, mut checkpoint, _) in store.resumable().await? {
            if let Ok(approvals) = store.open_approvals(&run_id).await {
                crate::approval_checkpoint::stamp_approvals(&mut checkpoint, &approvals);
            }
            let recovered = serde_json::from_value::<RecoveryMetadata>(
                checkpoint.get("engine").cloned().unwrap_or_default(),
            );
            let metadata = match recovered {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Invalid saved approval context: {error}"),
                    )
                    .await?;
                    continue;
                }
            };
            let provider_override = match providers.remove(&run_id) {
                Some(Ok(provider)) if provider.model() == metadata.model => Some(provider),
                None if metadata.provider_name == self.provider_name
                    && metadata.model == self.provider.model() =>
                {
                    None
                }
                failure => {
                    let reason = match failure {
                        Some(Err(error)) => error,
                        _ => "original provider and model are unavailable".into(),
                    };
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Approval recovery: {reason}"),
                    )
                    .await?;
                    continue;
                }
            };
            let job = AssistantRunJob {
                run_id: run_id.clone(),
                session_id: metadata.session_id,
                conversation_id: metadata.conversation_id,
                user_input: metadata.user_input,
                provider_override,
                provider_name: metadata.provider_name,
                model: metadata.model,
                thinking_level_override: metadata.thinking_level,
                permission_policy: crate::caller::PermissionPolicy::Standard,
                permission_task: metadata.permission_task,
                permission_verified: metadata.permission_verified,
                mission_id: metadata.mission_id,
                oversight: None,
                recovery_attempt: 0,
                completion_tx: None,
            };
            if let Err(error) = self.admit_held_run(job).await {
                tracing::error!(%run_id, %error, "failed to recover approval run");
                self.fail_saved_approval(&run_id, &checkpoint, &error.to_string())
                    .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn publish_recovery_notice(
        &self,
        conversation_id: &str,
        run_id: &str,
        text: &str,
    ) {
        let id = format!("recovery:{run_id}:{}", Uuid::new_v4());
        if let Err(error) = sqlx::query(
            "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
             SELECT ?,?,?,'progress',?,? WHERE EXISTS(SELECT 1 FROM conversations WHERE id=?)",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(run_id)
        .bind(text)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(conversation_id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::warn!(
                run_id = %run_id,
                conversation_id = %conversation_id,
                %error,
                "failed to publish fallback recovery notice"
            );
        }
    }

    pub(super) fn wake_main_for_recovery(
        self: &Arc<Self>,
        recovery: PendingMainRecovery,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>> {
        let engine = self.clone();
        Box::pin(async move {
            let recovery_caller = Caller {
                actor: "recovery".to_owned(),
                turn: Turn::Agent,
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                permission_verified: false,
                mission_id: recovery.mission_id.clone(),
                oversight: recovery.oversight,
                ..Default::default()
            };
            let prompt = crate::run_recovery::build_main_recovery_prompt(
                recovery.kind,
                &recovery.failed_run_id,
                &recovery.original_user_input,
                &recovery.summary,
            );
            let input = caller::turn_input(Some(&recovery_caller), &prompt);
            let overrides = AssistantRunOverrides {
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                oversight: recovery.oversight,
                provider: recovery.provider_override.clone(),
                provider_name: Some(recovery.provider_name.clone()),
                model: Some(recovery.model.clone()),
                thinking_level: recovery.thinking_level_override.clone(),
                recovery_attempt: recovery.next_attempt,
                ..Default::default()
            };
            if let Err(error) = engine
                .admit_assistant_run(
                    &recovery.session_id,
                    &recovery.conversation_id,
                    &input,
                    AdmissionOrigin::Untrusted,
                    overrides,
                    Some((false, recovery.mission_id.clone())),
                )
                .await
            {
                tracing::warn!(
                    failed_run_id = %recovery.failed_run_id,
                    conversation_id = %recovery.conversation_id,
                    %error,
                    "failed to admit recovery run"
                );
                let notice = crate::run_recovery::fallback_recovery_notice(&recovery.summary);
                engine
                    .publish_recovery_notice(
                        &recovery.conversation_id,
                        &recovery.failed_run_id,
                        &notice,
                    )
                    .await;
            }
        })
    }
}
