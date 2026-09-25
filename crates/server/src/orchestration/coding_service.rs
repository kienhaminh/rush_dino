//! Durable code-stage dispatch. Only observed test-mode fixture connections qualify.
mod run;
use super::{
    cancel_service::barrier,
    candidate_workspace::{self, WorkspaceRecord},
    connection_context,
    launch_window::LaunchWindow,
    work_store::{CodingAdmission, CodingLaunch, StoreError},
    OrchestrationService,
};
use rushdino_common::{
    orchestration::{FakeProbeConfig, PlanNode, PlanRole, PlanV1, ProbeTask},
    PilotBudget, PilotNetworkPolicy, PilotScope, PilotWorkspace,
};
use serde_json::json;
use std::sync::Arc;

struct CodingDispatch {
    owner: String,
    work: String,
    revision: String,
    run: String,
    node: PlanNode,
    connection: String,
    fingerprint: String,
    config: FakeProbeConfig,
    workspace: WorkspaceRecord,
    budget: PilotBudget,
    launch: CodingLaunch,
}
impl OrchestrationService {
    pub(crate) fn start_coding_dispatch(self: &Arc<Self>) {
        if self.execution_enabled {
            tokio::spawn(self.clone().dispatch_coding());
        }
    }
    async fn dispatch_coding(self: Arc<Self>) {
        let Ok(_serial) = self.coding_dispatch_gate.try_lock() else {
            return;
        };
        loop {
            let window = LaunchWindow::open(&self.launch_gate).await;
            let dispatch = match self.next_coding_dispatch().await {
                Ok(Some(d)) => d,
                Ok(None) => return,
                Err(_) => {
                    tracing::error!("Coding dispatch deferred: persistence unavailable");
                    return;
                }
            };
            let stop = self.register_launch(&dispatch.launch.attempt_id, &dispatch.work);
            window.close();
            self.run_coding(dispatch, stop).await;
        }
    }
    async fn next_coding_dispatch(&self) -> Result<Option<CodingDispatch>, StoreError> {
        if self.store.unresolved_invocations().await? {
            return Ok(None);
        }
        for (owner, work) in self.store.coding_queue().await? {
            let Some(snapshot) = self.store.get_work(&owner, &work).await? else {
                continue;
            };
            let revision = snapshot["revisionId"]
                .as_str()
                .ok_or(StoreError::Corrupt("revision"))?
                .to_owned();
            let run = snapshot["runId"]
                .as_str()
                .ok_or(StoreError::Corrupt("run"))?
                .to_owned();
            let plan: PlanV1 = serde_json::from_value(self.store.coding_plan(&owner, &work).await?)
                .map_err(|_| StoreError::Corrupt("coding plan"))?;
            let nodes = plan
                .nodes
                .iter()
                .filter(|n| n.role == PlanRole::Code)
                .collect::<Vec<_>>();
            if nodes.len() != 1 {
                self.store
                    .hold_coding(
                        &owner,
                        &work,
                        "waiting_for_input",
                        "coding_shape_unsupported",
                    )
                    .await?;
                continue;
            }
            let node = nodes[0].clone();
            let policy = &snapshot["policySnapshot"];
            let workspace_policy: PilotWorkspace =
                serde_json::from_value(policy["workspace"].clone())
                    .map_err(|_| StoreError::Corrupt("workspace policy"))?;
            let scope: PilotScope = serde_json::from_value(policy["scope"].clone())
                .map_err(|_| StoreError::Corrupt("scope policy"))?;
            let budget: PilotBudget = serde_json::from_value(policy["budget"].clone())
                .map_err(|_| StoreError::Corrupt("budget policy"))?;
            if !matches!(scope.network_policy, PilotNetworkPolicy::Denied)
                || !scope.allowed_operations.iter().any(|s| s == "edit")
                || !scope.allowed_tools.iter().any(|s| s == "shell")
                || scope.allowed_tools.iter().any(|s| s != "shell")
                || !self.pilot.as_ref().is_some_and(|p| p.test_mode)
            {
                self.store
                    .hold_coding(
                        &owner,
                        &work,
                        "waiting_for_input",
                        "coding_scope_unsupported",
                    )
                    .await?;
                continue;
            }
            let report = self
                .connection_report(&owner, Some(&work), ProbeTask::Code)
                .await
                .map_err(|_| StoreError::Invalid("code_connection_not_ready"))?;
            let ready = report["items"]
                .as_array()
                .and_then(|items| items.iter().find(|v| v["readiness"] == "ready"));
            let Some(ready) = ready else {
                self.store
                    .hold_coding(
                        &owner,
                        &work,
                        "waiting_for_connection",
                        "code_connection_not_ready",
                    )
                    .await?;
                continue;
            };
            let connection = ready["connectionId"]
                .as_str()
                .ok_or(StoreError::Corrupt("connection"))?
                .to_owned();
            let fingerprint = ready["contextFingerprint"]
                .as_str()
                .ok_or(StoreError::Corrupt("connection context"))?
                .to_owned();
            let evidence = ready["qualifiedEvidenceIds"]
                .as_array()
                .ok_or(StoreError::Corrupt("evidence"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            let config = self
                .connection(&connection)
                .ok()
                .and_then(connection_context::fixture)
                .cloned()
                .ok_or(StoreError::Invalid("adapter_unqualified"))?;
            let base = snapshot["baseCommit"]
                .as_str()
                .ok_or(StoreError::Corrupt("base commit"))?;
            let workspace = match self.store.coding_workspace(&run).await? {
                Some(record) => record,
                None => match candidate_workspace::provision(
                    &self.candidate_root,
                    &run,
                    &workspace_policy,
                    base,
                )
                .await
                {
                    Ok(record) => {
                        self.store
                            .register_coding_workspace(&owner, &work, &run, &record)
                            .await?;
                        record
                    }
                    Err(error) => {
                        self.store
                            .hold_coding(&owner, &work, "waiting_for_input", error.code())
                            .await?;
                        continue;
                    }
                },
            };
            let tokens = budget
                .max_tokens
                .saturating_sub(snapshot["budget"]["tokensUsedKnown"].as_u64().unwrap_or(0))
                .saturating_sub(snapshot["budget"]["tokensReserved"].as_u64().unwrap_or(0))
                .max(1);
            let input = json!({"protocolVersion":1,"workId":work,"revisionId":revision,"runId":run,"nodeId":node.id,"baseCommit":base,"instructions":node.instructions,"inputs":node.inputs,"outputs":node.outputs,"editablePaths":workspace_policy.editable_paths,"scope":scope,"synthetic":true,"requestedModel":node.requirements.model});
            barrier(self.barrier_dir().as_deref(), "code-before-intent").await;
            self.fault("crash-before-code-intent");
            let launch = self
                .store
                .admit_coding(CodingAdmission {
                    owner: &owner,
                    work: &work,
                    revision: &revision,
                    run: &run,
                    node: &node,
                    connection: &connection,
                    fingerprint: &fingerprint,
                    evidence: &evidence,
                    workspace: &workspace,
                    input,
                    timeout_ms: config.timeout_ms,
                    token_limit: tokens,
                })
                .await;
            match launch {
                Ok(launch) => {
                    return Ok(Some(CodingDispatch {
                        owner,
                        work,
                        revision,
                        run,
                        node,
                        connection,
                        fingerprint,
                        config,
                        workspace,
                        budget,
                        launch,
                    }))
                }
                Err(StoreError::Conflict("invocation_unresolved")) => return Ok(None),
                Err(StoreError::Unavailable(e)) => return Err(StoreError::Unavailable(e)),
                Err(error) => {
                    self.store
                        .hold_coding(&owner, &work, "waiting_for_input", error.code())
                        .await?
                }
            }
        }
        Ok(None)
    }
}
