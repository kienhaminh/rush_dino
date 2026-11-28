mod service;
pub(crate) mod store;
mod types;

pub use service::{AbortRunOutcome, AgentRuntime, AssistantRunParams, NewRunRecord, RunCounts};
pub use types::{
    RunDetail, RunEventRecord, RunKind, RunListFilter, RunOriginMetadata, RunPolicySnapshot,
    RunSnapshot, RunState, SelectedSkillProvenance,
};

/// A stopped run or ancestor must not start or publish another step.
pub(crate) async fn check_active_execution() -> rushdino_common::Result<()> {
    let Some(context) = crate::runtime_context::current_tool_execution_context() else {
        return Ok(());
    };
    let (Some(run), Some(pool)) = (context.run_id, crate::approval_checkpoint::bound_pool()) else {
        return Ok(());
    };
    let mut connection =
        rushdino_common::timing::measure("active_execution", "acquire", pool.acquire()).await?;
    let execute = rushdino_common::timing::Stage::new("active_execution", "execute");
    let active: bool = sqlx::query_scalar("WITH RECURSIVE owners(id,parent_run_id,state,abort_requested) AS (SELECT id,parent_run_id,state,abort_requested FROM runtime_runs WHERE id=? UNION SELECT r.id,r.parent_run_id,r.state,r.abort_requested FROM runtime_runs r JOIN owners o ON r.id=o.parent_run_id) SELECT EXISTS(SELECT 1 FROM owners) AND NOT EXISTS(SELECT 1 FROM owners WHERE abort_requested=1 OR state IN ('completed','failed','aborted'))")
        .bind(run).fetch_one(&mut *connection).await?;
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
    work: impl std::future::Future<Output = rushdino_common::Result<T>>,
) -> rushdino_common::Result<T> {
    if crate::runtime_context::current_tool_execution_context()
        .and_then(|context| context.run_id)
        .is_none()
        || crate::approval_checkpoint::bound_pool().is_none()
    {
        return work.await;
    }
    let stopped = async {
        loop {
            check_active_execution().await?;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    };
    tokio::select! {
        biased;
        result = stopped => result,
        result = work => result,
    }
}
