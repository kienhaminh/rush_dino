use std::sync::Arc;

use super::{AdmissionOrigin, PendingMainRecovery};
use crate::{
    caller::{self, Caller, TurnAuthority},
    engine::{AgentEngine, AssistantRunOverrides},
};

impl AgentEngine {
    pub(super) fn wake_main_for_recovery(
        self: &Arc<Self>,
        recovery: PendingMainRecovery,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>> {
        let engine = self.clone();
        Box::pin(async move {
            let recovery_caller = Caller {
                actor: "recovery".to_owned(),
                turn: TurnAuthority::Agent,
                mission_id: recovery.mission_id.clone(),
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
                provider: recovery.provider_override.clone(),
                provider_name: Some(recovery.provider_name.clone()),
                model: Some(recovery.model.clone()),
                thinking_level: recovery.thinking_level_override.clone(),
                recovery_attempt: recovery.next_attempt,
                mission_id: recovery.mission_id.clone(),
                ..Default::default()
            };
            if let Err(error) = engine
                .admit_assistant_run(
                    &recovery.session_id,
                    &recovery.conversation_id,
                    &input,
                    AdmissionOrigin::Untrusted,
                    overrides,
                )
                .await
            {
                if recovery.conversation_id.starts_with("telegram-dm:") {
                    engine.finish_dm_attempt(&recovery.failed_run_id).await;
                }
                tracing::warn!(
                    failed_run_id = %recovery.failed_run_id,
                    conversation_id = %recovery.conversation_id,
                    %error,
                    "failed to admit recovery run"
                );
            }
        })
    }
}
