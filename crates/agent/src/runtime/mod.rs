pub(crate) mod background_process_output;
pub mod background_processes;
pub(crate) mod background_scope;
pub mod context;
pub(crate) mod event_triggers;
pub(crate) mod heartbeat;
pub mod process_wake;
pub(crate) mod registry;
pub(crate) mod service;
pub mod sessions;
pub(crate) mod store;
pub mod system_broker;
pub mod task_waits;
pub(crate) mod trigger_condition;
mod types;

pub use service::{AbortRunOutcome, AgentRuntime, AssistantRunParams, NewRunRecord};
pub use types::{
    current_plan_step, RunDetail, RunEventRecord, RunKind, RunListFilter, RunOriginMetadata,
    RunPlanStep, RunPlanStepStatus, RunPolicySnapshot, RunSnapshot, RunState,
    SelectedSkillProvenance,
};

/// Terminal marker written when startup closes an interrupted run.
pub const RESTART_INTERRUPTED_REASON: &str =
    "server restarted before the run reached a terminal state";

/// A stopped run or aborted ancestor must not start or publish another step.
/// A completed parent run does NOT stop an asynchronous child run (e.g. a teammate inbox turn
/// started from `message_agent` after Main's turn completed).
pub async fn check_active_execution(
    context: Option<&crate::runtime_context::ToolExecutionContext>,
) -> rushdino_common::Result<()> {
    let Some(context) = context else {
        return Ok(());
    };
    if let Some(token) = context.cancellation_token.as_ref() {
        return if token.is_cancelled() {
            Err(rushdino_common::AppError::Agent(
                "run cancelled or closed".into(),
            ))
        } else {
            Ok(())
        };
    }
    let (Some(run), Some(pool)) = (context.run_id.as_deref(), context.run_pool.as_ref()) else {
        return Ok(());
    };
    let mut connection =
        rushdino_common::timing::measure("active_execution", "acquire", pool.acquire()).await?;
    let execute = rushdino_common::timing::Stage::new("active_execution", "execute");
    let active: bool = sqlx::query_scalar(
        "WITH RECURSIVE owners(id,parent_run_id,state,abort_requested,depth) AS (\
           SELECT id,parent_run_id,state,abort_requested,0 FROM runtime_runs WHERE id=?1 \
           UNION ALL \
           SELECT r.id,r.parent_run_id,r.state,r.abort_requested,o.depth+1 \
           FROM runtime_runs r JOIN owners o ON r.id=o.parent_run_id\
         ) \
         SELECT EXISTS(SELECT 1 FROM owners WHERE depth=0) \
           AND NOT EXISTS(\
             SELECT 1 FROM owners \
             WHERE abort_requested=1 \
                OR state='aborted' \
                OR (depth=0 AND state IN ('completed','failed'))\
           )",
    )
    .bind(run)
    .fetch_one(&mut *connection)
    .await?;
    execute.finish();
    if active {
        Ok(())
    } else {
        Err(rushdino_common::AppError::Agent(
            "run cancelled or closed".into(),
        ))
    }
}

/// Drop an in-flight provider request when its durable execution owner stops.
pub(crate) async fn interrupt_on_abort<T>(
    context: Option<&crate::runtime_context::ToolExecutionContext>,
    work: impl std::future::Future<Output = rushdino_common::Result<T>>,
) -> rushdino_common::Result<T> {
    let Some(context) = context else {
        return work.await;
    };
    if context.run_id.is_none() && context.cancellation_token.is_none() {
        return work.await;
    }
    let Some(token) = context.cancellation_token.as_ref() else {
        check_active_execution(Some(context)).await?;
        return work.await;
    };
    if token.is_cancelled() {
        return Err(rushdino_common::AppError::Agent(
            "run cancelled or closed".into(),
        ));
    }
    tokio::select! {
        biased;
        () = token.cancelled() => Err(rushdino_common::AppError::Agent(
            "run cancelled or closed".into(),
        )),
        result = work => result,
    }
}
