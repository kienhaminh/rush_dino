use super::*;
use crate::orchestration::{
    invocation::{self, CoderOutcome, StopSignal},
    result_archive::{ArchiveKind, ArchivePayload, ProcessIdentity, ResultArchive},
    work_store::{NoLaunchProof, ReservationSettlement},
};
use chrono::Utc;
use rushdino_common::orchestration::CoderOutcomeKind;
use std::time::Duration;

impl OrchestrationService {
    pub(super) async fn run_coding(&self, d: CodingDispatch, stop: StopSignal) {
        let barriers = self.barrier_dir();
        barrier(barriers.as_deref(), "code-intent-before-spawn").await;
        self.fault("crash-after-code-intent");
        let window = LaunchWindow::open(&self.launch_gate).await;
        let fenced = self
            .store
            .invocation_fenced(&d.launch.attempt_id)
            .await
            .unwrap_or(true);
        let unchanged = match self.connection(&d.connection) {
            Ok(profile) => connection_context::inspect(profile)
                .await
                .is_ok_and(|c| c.fingerprint == d.fingerprint),
            Err(_) => false,
        };
        let validation =
            candidate_workspace::validate(&self.candidate_root, &d.workspace, &d.node.inputs).await;
        let timeout = (d.launch.deadline - Utc::now())
            .to_std()
            .unwrap_or(Duration::ZERO);
        let outcome = if fenced || !unchanged || timeout.is_zero() || validation.is_err() {
            CoderOutcome {
                code: if fenced {
                    "work_cancelled"
                } else if !unchanged {
                    "connection_context_changed"
                } else if timeout.is_zero() {
                    "deadline_expired"
                } else {
                    validation
                        .as_ref()
                        .err()
                        .map_or("workspace_invalid", |e| e.code())
                },
                reply: None,
                identity: None,
                process_stopped: true,
                effects_known: true,
            }
        } else {
            let record = d.launch.attempt_id.clone();
            let store = self.store.clone();
            let recorded = window.clone();
            let hold = barriers.clone();
            invocation::invoke_coder(
                &d.config,
                &d.workspace.path,
                d.launch.input.clone(),
                timeout,
                d.budget.max_output_bytes.min(d.config.max_output_bytes) as usize,
                stop,
                move |identity| async move {
                    barrier(hold.as_deref(), "code-spawn-before-record").await;
                    store
                        .record_process(
                            &record,
                            identity.pid,
                            &identity.invocation_token,
                            identity.start_marker.as_deref(),
                        )
                        .await?;
                    recorded.close();
                    barrier(hold.as_deref(), "code-process-recorded").await;
                    Ok::<_, StoreError>(())
                },
            )
            .await
        };
        // No snapshot is taken while the runner can still own a mutating process.
        barrier(barriers.as_deref(), "code-stopped-before-freeze").await;
        let _window = if window.is_open() {
            window
        } else {
            LaunchWindow::open(&self.launch_gate).await
        };
        let finished = self.record_coding_outcome(&d, outcome).await;
        self.release_launch(&d.launch.attempt_id);
        if finished.is_err() {
            tracing::error!("Coding result persistence deferred; invocation remains unresolved");
        }
    }

    async fn record_coding_outcome(
        &self,
        d: &CodingDispatch,
        outcome: CoderOutcome,
    ) -> Result<(), StoreError> {
        let stopped = outcome.code == invocation::STOP_REQUESTED && outcome.process_stopped;
        let known = stopped || (outcome.process_stopped && outcome.effects_known);
        let no_launch = known && outcome.identity.is_none();
        let mut code = outcome.code.to_owned();
        let mut candidate = None;
        let mut tokens = None;
        let mut cost = None;
        let mut model = None;
        let fenced = self.store.invocation_fenced(&d.launch.attempt_id).await?;
        if let Some(reply) = outcome.reply {
            tokens = reply.actual_tokens;
            cost = reply.actual_cost_usd;
            model = reply.effective_model;
            if tokens.is_some_and(|n| n > d.launch.token_limit) {
                code = "coder_usage_exceeded".into();
            } else if !reply.scope_observed {
                code = "coder_scope_unobserved".into();
            } else if reply.outcome == CoderOutcomeKind::Candidate && known && !no_launch && !fenced
            {
                let context = candidate_workspace::CandidateContext {
                    owner_id: d.owner.clone(),
                    work_id: d.work.clone(),
                    revision_id: d.revision.clone(),
                    run_id: d.run.clone(),
                    attempt_id: d.launch.attempt_id.clone(),
                    node_id: d.node.id.clone(),
                    declared_inputs: d.node.inputs.clone(),
                    declared_outputs: d.node.outputs.clone(),
                    max_bytes: d.budget.max_artifact_bytes,
                    processes_stopped: true,
                };
                match candidate_workspace::freeze(&self.candidate_root, &d.workspace, &context)
                    .await
                {
                    Ok(manifest) => {
                        code = "candidate_recorded".into();
                        candidate = Some(manifest);
                    }
                    Err(error) => {
                        code = error.code().into();
                    }
                }
            }
        }
        if fenced && known {
            code = if stopped {
                "stop_requested"
            } else {
                "work_cancelled"
            }
            .into();
        }
        let settlement = if !known {
            ReservationSettlement::Unknown
        } else if no_launch {
            ReservationSettlement::NoLaunch {
                proof: if outcome.code == "launch_failed" {
                    NoLaunchProof::SpawnFailureProvedNoChild
                } else {
                    NoLaunchProof::PreSpawnValidationProvedNoChild
                },
            }
        } else {
            ReservationSettlement::Finished {
                actual_tokens: tokens,
                actual_cost_usd: cost,
            }
        };
        let identity = outcome.identity.map(|i| ProcessIdentity {
            pid: i.pid,
            invocation_token: i.invocation_token,
            start_marker: i.start_marker,
        });
        let archive = ResultArchive::new(
            ArchiveKind::Coding,
            d.launch.attempt_id.clone(),
            d.owner.clone(),
            d.work.clone(),
            identity,
            json!({"code":code,"processStopped":outcome.process_stopped,"effectsKnown":outcome.effects_known,"actualTokens":tokens,"actualCostUsd":cost,"effectiveModel":model,"synthetic":true,"scopeEnforcement":"fixture_only","candidateValidated":candidate.is_some()}),
            ArchivePayload::Coding {
                settlement,
                known,
                no_launch,
                candidate_id: candidate.as_ref().map(|c| c.candidate_id.clone()),
                candidate_digest: candidate.as_ref().map(|c| c.digest.clone()),
            },
        )?;
        self.publish_result_archive(&archive).await?;
        barrier(
            self.barrier_dir().as_deref(),
            "candidate-before-registration",
        )
        .await;
        self.fault("crash-after-candidate-archive");
        self.validate_coding_archive(&archive).await?;
        self.store.finish_coding_archive(&archive).await
    }

    pub(in crate::orchestration) async fn validate_coding_archive(
        &self,
        archive: &ResultArchive,
    ) -> Result<(), StoreError> {
        let ArchivePayload::Coding {
            candidate_id,
            candidate_digest,
            ..
        } = &archive.payload
        else {
            return Err(StoreError::Corrupt("coding archive"));
        };
        if let (Some(id), Some(digest)) = (candidate_id, candidate_digest) {
            let candidate = candidate_workspace::read(&self.candidate_root, id, digest)
                .await
                .map_err(|_| StoreError::Corrupt("candidate manifest"))?;
            let (revision, run, node) = self.store.coding_identity(&archive.invocation_id).await?;
            let c = &candidate.context;
            if c.owner_id != archive.owner_id
                || c.work_id != archive.work_id
                || c.attempt_id != archive.invocation_id
                || c.revision_id != revision
                || c.run_id != run
                || c.node_id != node
                || !c.processes_stopped
            {
                return Err(StoreError::Corrupt("candidate identity"));
            }
        }
        Ok(())
    }
}
