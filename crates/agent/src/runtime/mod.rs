mod service;
pub(crate) mod store;
mod types;

pub use service::{AbortRunOutcome, AgentRuntime, AssistantRunParams, NewRunRecord, RunCounts};
pub use types::{
    RunDetail, RunEventRecord, RunKind, RunListFilter, RunOriginMetadata, RunPolicySnapshot,
    RunSnapshot, RunState, SelectedSkillProvenance,
};

/// Stop waits for the active step, but never starts another model/tool step.
pub(crate) async fn check_active_execution() -> rushdino_common::Result<()> {
    let Some(context) = crate::tools::bash::current_tool_execution_context() else {
        return Ok(());
    };
    let (Some(run), Some(pool)) = (context.run_id, crate::approval_checkpoint::bound_pool()) else {
        return Ok(());
    };
    let active: bool = sqlx::query_scalar("WITH RECURSIVE owners(id,parent_run_id,state,abort_requested) AS (SELECT id,parent_run_id,state,abort_requested FROM runtime_runs WHERE id=? UNION SELECT r.id,r.parent_run_id,r.state,r.abort_requested FROM runtime_runs r JOIN owners o ON r.id=o.parent_run_id) SELECT EXISTS(SELECT 1 FROM owners) AND NOT EXISTS(SELECT 1 FROM owners WHERE abort_requested=1 OR state IN ('completed','failed','aborted'))")
        .bind(run).fetch_one(&*pool).await?;
    if active {
        Ok(())
    } else {
        Err(rushdino_common::AppError::Agent(
            "run aborted or closed".into(),
        ))
    }
}
