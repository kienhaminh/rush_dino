//! Authoritative probe admission followed by one owned detached invocation.
use super::{
    connection_context as context,
    connections::error,
    invocation,
    launch_window::LaunchWindow,
    result_archive::{ProcessIdentity, ResultArchive},
    work_store::ProbeAdmission,
    NoLaunchProof, OrchestrationService, PilotApiError, ReservationSettlement,
};
use rushdino_common::orchestration::{command_digest, ProbeCommand};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
impl OrchestrationService {
    pub(super) async fn submit_probe(
        self: Arc<Self>,
        owner: &str,
        id: &str,
        c: ProbeCommand,
    ) -> Result<Value, PilotApiError> {
        let digest = command_digest(&format!("probe:{id}"), &c)
            .map_err(|_| error("invalid_probe_envelope"))?;
        // Existing setup mapping is looked up before current profile validation, so exact retries survive edits.
        let existing = match &c.work_id {
            Some(w) => Some(w.clone()),
            None => self.store.setup_work(owner, id).await?,
        };
        if let Some(work) = &existing {
            if let Some(v) = self
                .store
                .lookup_replay(owner, work, &c.command_id, &digest)
                .await?
            {
                return Ok(v);
            }
        }
        self.require_work_authority()?;
        if c.schema_version != 1 {
            return Err(error("unsupported_schema_version"));
        }
        let guard = tokio::time::timeout(
            Duration::from_secs(30),
            self.launch_gate.clone().lock_owned(),
        )
        .await
        .map_err(|_| error("invocation_busy"))?;
        // Check replay again after exclusion acquisition, before every new side effect.
        if let Some(work) = &existing {
            if let Some(v) = self
                .store
                .lookup_replay(owner, work, &c.command_id, &digest)
                .await?
            {
                return Ok(v);
            }
        }
        let profile = self.connection(id)?.clone();
        let cfg = context::fixture(&profile)
            .ok_or_else(|| error("adapter_unqualified"))?
            .clone();
        if !cfg.allowed_classes.contains(&c.class) {
            return Err(error("probe_class_not_authorized"));
        }
        let ctx = context::inspect(&profile).await?;
        if ctx.fingerprint != c.context_fingerprint {
            return Err(error("connection_context_changed"));
        }
        if !ctx.installed || !ctx.supported {
            return Err(error("adapter_unqualified"));
        }
        if c.requested_model
            .as_deref()
            .is_some_and(|m| m != "fixture-model")
        {
            return Err(error("model_unsupported"));
        }
        let (work, version) = if let Some(work) = &c.work_id {
            (work.clone(), c.expected_work_version)
        } else {
            if c.expected_work_version != 0 || c.expected_revision_id.is_some() {
                return Err(error("stale_work_version"));
            }
            // Only first setup command may use version zero. Further commands use the returned accounting Work version.
            if existing.is_some() {
                return Err(error("setup_work_version_required"));
            }
            let budget = self
                .pilot
                .as_ref()
                .and_then(|p| p.budgets.iter().find(|b| b.id == cfg.setup_budget_id))
                .ok_or_else(|| error("probe_budget_missing"))?;
            (
                self.store
                    .ensure_setup_work(owner, &profile, budget)
                    .await?,
                1,
            )
        };
        let snapshot = self
            .store
            .get_work(owner, &work)
            .await?
            .ok_or_else(|| error("work_not_found"))?;
        self.probe_policy(&snapshot, id, Some(c.class.as_str()))?;
        let output_limit = cfg.max_output_bytes.min(
            snapshot["budget"]["limits"]["max_output_bytes"]
                .as_u64()
                .unwrap_or(0),
        ) as usize;
        if output_limit == 0 {
            return Err(error("output_budget_exhausted"));
        }
        let response = self
            .store
            .admit_probe(ProbeAdmission {
                owner,
                work_id: &work,
                connection_id: id,
                command: &c,
                digest: &digest,
                expected_version: version,
                timeout_ms: cfg.timeout_ms,
                freshness_seconds: cfg.freshness_seconds,
                tokens: if c.class.as_str() == "inference" {
                    1
                } else {
                    0
                },
            })
            .await?;
        if response["replayed"] == true {
            return Ok(response);
        }
        let invocation_id = response["invocationId"]
            .as_str()
            .ok_or_else(|| error("invocation_missing"))?
            .to_owned();
        let deadline = chrono::DateTime::parse_from_rfc3339(
            response["deadline"]
                .as_str()
                .ok_or_else(|| error("deadline_missing"))?,
        )
        .map_err(|_| error("deadline_invalid"))?;
        let service = self.clone();
        let owner = owner.to_owned();
        let stop = self.register_launch(&invocation_id, &work);
        let window = LaunchWindow::new(guard);
        tokio::spawn(async move {
            // Held until the child's identity or its no-launch/unknown outcome is durable.
            let _window = window.clone();
            let fenced = service
                .store
                .invocation_fenced(&invocation_id)
                .await
                .unwrap_or(true);
            // Recheck binary/context after committed intent; changes cannot be silently launched.
            let unchanged = context::inspect(&profile)
                .await
                .is_ok_and(|current| current.fingerprint == c.context_fingerprint);
            let timeout = (deadline.with_timezone(&chrono::Utc) - chrono::Utc::now())
                .to_std()
                .unwrap_or(Duration::ZERO);
            if fenced || !unchanged || timeout.is_zero() {
                let code = if fenced {
                    "work_cancelled"
                } else {
                    "context_changed_before_spawn"
                };
                let result =
                    json!({"code":code,"reply":null,"processStopped":true,"effectsKnown":true});
                let finished = async {
                    let archive = ResultArchive::probe(
                        invocation_id.clone(),
                        owner.clone(),
                        work.clone(),
                        None,
                        result,
                        ReservationSettlement::NoLaunch {
                            proof: NoLaunchProof::PreSpawnValidationProvedNoChild,
                        },
                        true,
                        true,
                    )?;
                    service.publish_result_archive(&archive).await?;
                    service.store.finish_invocation_archive(&archive).await
                }
                .await;
                if finished.is_err() {
                    tracing::error!(
                        "Probe no-launch result persistence failed; intent remains unresolved"
                    );
                }
                service.release_launch(&invocation_id);
                return;
            }
            let record_id = invocation_id.clone();
            let callback_service = service.clone();
            let recorded = window.clone();
            let outcome = invocation::invoke(
                &cfg,
                c.class,
                c.task,
                c.requested_model.as_deref(),
                timeout,
                output_limit,
                stop,
                move |identity| async move {
                    callback_service
                        .store
                        .record_process(
                            &record_id,
                            identity.pid,
                            &identity.invocation_token,
                            identity.start_marker.as_deref(),
                        )
                        .await?;
                    recorded.close();
                    Ok::<_, super::work_store::StoreError>(())
                },
            )
            .await;
            // A fence stop that reaped the whole tree is resolved; its usage stays unknown and held.
            let stopped = outcome.code == invocation::STOP_REQUESTED && outcome.process_stopped;
            let known = stopped || (outcome.process_stopped && outcome.effects_known);
            let no_launch = known && outcome.identity.is_none();
            let settlement = if !known {
                ReservationSettlement::Unknown
            } else if no_launch {
                ReservationSettlement::NoLaunch {
                    proof: NoLaunchProof::SpawnFailureProvedNoChild,
                }
            } else {
                ReservationSettlement::Finished {
                    actual_tokens: outcome.reply.as_ref().and_then(|r| r.actual_tokens),
                    actual_cost_usd: outcome.reply.as_ref().and_then(|r| r.actual_cost_usd),
                }
            };
            let result = json!({"code":outcome.code,"reply":outcome.reply,"processStopped":outcome.process_stopped,"effectsKnown":outcome.effects_known});
            let identity = outcome.identity.as_ref().map(|identity| ProcessIdentity {
                pid: identity.pid,
                invocation_token: identity.invocation_token.clone(),
                start_marker: identity.start_marker.clone(),
            });
            let _result_window = if window.is_open() {
                window
            } else {
                LaunchWindow::open(&service.launch_gate).await
            };
            let finished = async {
                let archive = ResultArchive::probe(
                    invocation_id.clone(),
                    owner,
                    work,
                    identity,
                    result,
                    settlement,
                    known,
                    no_launch,
                )?;
                service.publish_result_archive(&archive).await?;
                service.store.finish_invocation_archive(&archive).await
            }
            .await;
            if finished.is_err() {
                tracing::error!(
                    "Probe result persistence failed; durable intent remains unresolved"
                );
            }
            service.release_launch(&invocation_id);
        });
        Ok(response)
    }
}
