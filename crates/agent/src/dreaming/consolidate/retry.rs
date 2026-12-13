//! Durable, per-operation meaning-check retries. The checkpoint and retry are committed together.
use std::collections::{BTreeMap, HashMap, HashSet};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;

use super::{records, Consolidator, Labels, Plan, Proposed, Stop};
use crate::{observations::ObservationStore, pinned_instructions};

#[derive(Serialize, Deserialize)]
pub(super) struct Retry {
    proposed: Proposed,
    #[serde(default = "main_owner")]
    owner: String,
    observations: BTreeMap<String, String>,
    records: BTreeMap<String, (String, i64)>,
    #[serde(default)]
    predecessors: BTreeMap<String, Vec<String>>,
    pins: BTreeMap<String, (String, String)>,
    requests: BTreeMap<String, String>,
}

fn main_owner() -> String {
    String::new()
}

impl Retry {
    pub(super) fn capture(
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &[records::DerivedRecord],
        owner: &str,
    ) -> Self {
        let mut retry = Self {
            proposed: proposed.clone(),
            owner: owner.to_owned(),
            observations: BTreeMap::new(),
            records: BTreeMap::new(),
            predecessors: BTreeMap::new(),
            pins: BTreeMap::new(),
            requests: BTreeMap::new(),
        };
        for (label, observation) in &labels.observations {
            retry
                .observations
                .insert(label.clone(), observation.id.clone());
        }
        retry.capture_labels(proposed, labels, known);
        retry
    }

    fn capture_labels(
        &mut self,
        p: &Proposed,
        labels: &Labels<'_>,
        known: &[records::DerivedRecord],
    ) {
        for label in &p.evidence {
            if let Some(o) = labels.observations.get(label) {
                self.observations.insert(label.clone(), o.id.clone());
            }
        }
        for label in p.record.iter().chain(&p.records) {
            if let Some(id) = labels.records.get(label) {
                if let Some(record) = known.iter().find(|r| &r.id == id) {
                    self.records
                        .insert(label.clone(), (id.clone(), record.version));
                }
            }
        }
        if let Some(label) = &p.pin {
            if let Some(pin) = labels.pins.get(label) {
                self.pins
                    .insert(label.clone(), (pin.id.clone(), pin.updated_at.clone()));
            }
        }
        if let Some(label) = &p.near_miss {
            if let Some(request) = labels.requests.get(label) {
                self.requests.insert(label.clone(), request.clone());
            }
        }
        for part in &p.parts {
            self.capture_labels(part, labels, known);
        }
    }

    /// A bound-cut item was proposed against versions before earlier changes in the
    /// same batch commit. Follow only those exact changes, never unrelated edits.
    pub(super) fn depend_on_planned_changes(&mut self, plan: &Plan) {
        for (id, version) in self.records.values() {
            for change in &plan.changes {
                if change.record_id.as_ref() == Some(id)
                    && change.base_version == Some(*version)
                    && change.status == "proposed"
                {
                    self.predecessors
                        .entry(id.clone())
                        .or_default()
                        .push(change.id.clone());
                }
            }
        }
    }

    pub(super) fn encode(&self) -> Result<(String, String)> {
        let payload = serde_json::to_string(self).map_err(|e| AppError::Agent(e.to_string()))?;
        Ok((format!("{:x}", Sha256::digest(payload.as_bytes())), payload))
    }
}

impl Consolidator<'_> {
    /// Reconsider pre-upgrade waiting drafts once, without manufacturing new evidence.
    pub(super) async fn retry_team_candidates(&self, already: usize) -> Result<usize> {
        if self.calibration_tripped {
            return Ok(0);
        }
        let rows = sqlx::query("SELECT item_key,payload FROM dream_judge_retries WHERE stage='team_recheck' AND last_dream<>?1 ORDER BY rowid LIMIT 100")
            .bind(self.dream_id)
            .fetch_all(&**self.pool).await?;
        let mut attempts = 0;
        for row in rows {
            if already + attempts >= self.max_operations
                || super::runs::spent(self.pool, self.dream_id).await? >= self.token_budget
            {
                break;
            }
            let id: String = row.try_get("item_key")?;
            let payload: String = row.try_get("payload")?;
            let snapshot: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
            let mut plan = Plan::default();
            let mut record = self
                .scoped_records(crate::agent_manager::MAIN_BOT_ID)
                .await?
                .into_iter()
                .find(|r| {
                    r.id == id
                        && r.kind == "guidance"
                        && r.target.as_deref() == Some("team")
                        && r.status == "waiting"
                        && snapshot["version"].as_i64() == Some(r.version)
                        && snapshot["text"].as_str() == Some(r.text.as_str())
                        && snapshot["evidence"] == serde_json::json!(r.evidence)
                });
            let eligible = if let Some(record) = &record {
                let approved: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dream_changes c WHERE c.record_id=?1 AND c.operation='add' AND c.status='waiting' AND json_extract(c.detail_json,'$.teamCandidate')=1) AND NOT EXISTS (SELECT 1 FROM json_each(?2) e WHERE NOT EXISTS (SELECT 1 FROM dream_team_nominations n JOIN shareable_observations s ON s.id=n.observation_id WHERE s.id=e.value AND n.wording=?3))")
                    .bind(&record.id).bind(serde_json::json!(record.evidence).to_string()).bind(&record.text)
                    .fetch_one(&**self.pool).await?;
                !record.evidence.is_empty() && approved
            } else {
                false
            };
            if eligible {
                let result = self
                    .test_waiting(record.as_mut().expect("eligible record"), None, &mut plan)
                    .await;
                match result {
                    Ok(()) => {
                        attempts += 1;
                        plan.operations += 1;
                        plan.team_recheck_deletes.push(id)
                    }
                    Err(Stop::Drop(_)) | Err(Stop::Block(_, _)) => {
                        plan.team_recheck_deletes.push(id)
                    }
                    Err(Stop::Defer(reason)) => {
                        tracing::debug!(%reason, "deferring legacy team candidate review");
                        let tokens = plan.tokens;
                        plan = Plan::default();
                        plan.tokens = tokens;
                        plan.team_recheck_deferrals.push((id, payload));
                    }
                    Err(Stop::Fail(error)) => return Err(error),
                }
            } else {
                plan.team_recheck_deletes.push(id);
            }
            let tokens = plan.tokens;
            self.commit(plan, None, tokens).await?;
        }
        Ok(attempts)
    }

    pub(super) async fn retry_pending(&self) -> Result<usize> {
        let rows = sqlx::query("SELECT item_key,payload FROM dream_judge_retries WHERE stage='consolidate' AND last_dream<>?1 ORDER BY rowid LIMIT ?2")
            .bind(self.dream_id).bind(i64::try_from(self.max_operations).unwrap_or(i64::MAX)).fetch_all(&**self.pool).await?;
        let mut operations = 0;
        for row in rows {
            if operations >= self.max_operations
                || super::runs::spent(self.pool, self.dream_id).await? >= self.token_budget
            {
                break;
            }
            let key: String = row.try_get("item_key")?;
            let payload: String = row.try_get("payload")?;
            let mut retry: Retry = match serde_json::from_str(&payload) {
                Ok(retry) => retry,
                Err(error) => {
                    tracing::warn!(%error, "discarding invalid consolidation retry");
                    let mut plan = Plan::default();
                    plan.retry_deletes.push(key);
                    self.commit(plan, None, 0).await?;
                    continue;
                }
            };
            let ids: Vec<String> = retry.observations.values().cloned().collect();
            let observations = ObservationStore::new(self.pool.clone())
                .by_ids(&ids)
                .await?;
            let eligible: HashSet<String> = sqlx::query_scalar("SELECT id FROM shareable_observations WHERE id IN (SELECT value FROM json_each(?1))")
                .bind(serde_json::to_string(&ids).map_err(|e| AppError::Agent(e.to_string()))?).fetch_all(&**self.pool).await?.into_iter().collect();
            // Older retries had no owner. Recover it only when all evidence belongs to one
            // bot; never replay a mixed legacy operation through an arbitrary model.
            if retry.owner.is_empty() {
                let mut owners = HashSet::new();
                for observation in &observations {
                    if let Some(owner) =
                        super::super::routing::observation_owner(self.pool, observation).await?
                    {
                        owners.insert(owner);
                    }
                }
                if owners.len() == 1 {
                    retry.owner = owners.into_iter().next().unwrap_or_default();
                } else if owners.is_empty() {
                    retry.owner = crate::agent_manager::MAIN_BOT_ID.to_owned();
                } else {
                    tracing::info!(%key, "reproposing legacy retry in separate owner scopes");
                    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for observation in &observations {
                        if eligible.contains(&observation.id) {
                            if let Some(owner) =
                                super::super::routing::observation_owner(self.pool, observation)
                                    .await?
                            {
                                groups
                                    .entry(owner)
                                    .or_default()
                                    .push(observation.id.clone());
                            }
                        }
                    }
                    let mut plan = Plan::default();
                    for (owner, ids) in groups {
                        let payload = serde_json::json!({"owner": owner, "ids": ids}).to_string();
                        plan.batch_upserts
                            .push((format!("{:x}", Sha256::digest(payload.as_bytes())), payload));
                    }
                    plan.retry_deletes.push(key);
                    self.commit(plan, None, 0).await?;
                    continue;
                }
            }
            let scoped = match self.for_owner(&retry.owner) {
                Ok(scoped) => scoped,
                Err(_) => {
                    sqlx::query("INSERT OR REPLACE INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate',?1,?2,?3)").bind(&key).bind(&payload).bind(self.dream_id).execute(&**self.pool).await?;
                    continue;
                }
            };
            let mut known = scoped.scoped_records(&retry.owner).await?;
            let pins = if retry.owner == crate::agent_manager::MAIN_BOT_ID {
                pinned_instructions::active_snapshots(self.pool).await?
            } else {
                Vec::new()
            };
            let requests = scoped.recent_requests(&observations).await?;
            let mut owners_valid = true;
            for observation in &observations {
                if super::super::routing::observation_owner(self.pool, observation)
                    .await?
                    .as_deref()
                    != Some(retry.owner.as_str())
                {
                    owners_valid = false;
                }
            }
            let mut expected_versions = HashMap::new();
            let mut waiting_predecessor = false;
            for (id, original) in retry.records.values() {
                let mut expected = *original;
                if let Some(changes) = retry.predecessors.get(id) {
                    for change in changes {
                        let row: Option<(String, Option<i64>)> = sqlx::query_as(
                            "SELECT status,base_version FROM dream_changes WHERE id=?1 AND record_id=?2")
                            .bind(change).bind(id).fetch_optional(&**self.pool).await?;
                        match row {
                            Some((status, _)) if status == "proposed" || status == "waiting" => {
                                waiting_predecessor = true
                            }
                            Some((status, Some(base)))
                                if matches!(status.as_str(), "applied" | "approved")
                                    && base == expected =>
                            {
                                expected += 1
                            }
                            _ => {}
                        }
                    }
                }
                expected_versions.insert(id.clone(), expected);
            }
            if waiting_predecessor {
                sqlx::query("INSERT OR REPLACE INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate',?1,?2,?3)")
                    .bind(&key).bind(&payload).bind(self.dream_id).execute(&**self.pool).await?;
                continue;
            }
            let valid = owners_valid
                && ids
                    .iter()
                    .all(|id| eligible.contains(id) && observations.iter().any(|o| &o.id == id))
                && retry.records.values().all(|(id, version)| {
                    known.iter().any(|r| {
                        &r.id == id && r.version == *expected_versions.get(id).unwrap_or(version)
                    })
                })
                && retry.pins.values().all(|(id, updated)| {
                    pins.iter().any(|p| &p.id == id && &p.updated_at == updated)
                })
                && retry
                    .requests
                    .values()
                    .all(|request| requests.contains(request));
            let mut plan = Plan::default();
            if valid {
                let labels = Labels {
                    observations: retry
                        .observations
                        .iter()
                        .filter_map(|(label, id)| {
                            observations
                                .iter()
                                .find(|o| &o.id == id)
                                .map(|o| (label.clone(), o))
                        })
                        .collect(),
                    records: retry
                        .records
                        .iter()
                        .map(|(label, (id, _))| (label.clone(), id.clone()))
                        .collect(),
                    pins: retry
                        .pins
                        .iter()
                        .filter_map(|(label, (id, _))| {
                            pins.iter()
                                .find(|p| &p.id == id)
                                .map(|p| (label.clone(), p.clone()))
                        })
                        .collect(),
                    requests: retry
                        .requests
                        .iter()
                        .map(|(label, request)| (label.clone(), request.clone()))
                        .collect::<HashMap<_, _>>(),
                };
                let pending = records::pending_edits(self.pool).await?;
                let already_pending = super::edit_key(&retry.proposed, &labels, &known)
                    .is_some_and(|key| pending.contains(&key));
                let attempt = uuid::Uuid::new_v4().to_string();
                let result = if already_pending {
                    Ok(())
                } else {
                    let check = scoped.plan_scoped(&retry.proposed, &labels, &mut known, &mut plan);
                    super::super::telemetry::with_proposal(&attempt, Box::pin(check)).await
                };
                match result {
                    Ok(()) => plan.retry_deletes.push(key),
                    Err(Stop::Drop(reason)) => {
                        let tokens = plan.tokens;
                        plan = Plan::default();
                        plan.tokens = tokens;
                        plan.changes
                            .push(self.dropped(&attempt, &retry.proposed, &labels, reason));
                        plan.retry_deletes.push(key);
                    }
                    Err(Stop::Block(reason, rejection)) => {
                        let tokens = plan.tokens;
                        plan = Plan::default();
                        plan.tokens = tokens;
                        let mut dropped = self.dropped(&attempt, &retry.proposed, &labels, reason);
                        dropped.detail["blockedBy"] = rejection.into();
                        plan.changes.push(dropped);
                        plan.retry_deletes.push(key);
                    }
                    Err(Stop::Defer(reason)) => {
                        tracing::debug!(%reason, "deferring consolidation item");
                        let tokens = plan.tokens;
                        plan = Plan::default();
                        plan.tokens = tokens;
                        plan.deferred.push(self.dropped(
                            &attempt,
                            &retry.proposed,
                            &labels,
                            reason,
                        ));
                        plan.retry_upserts.push((key, payload));
                    }
                    Err(Stop::Fail(error)) => return Err(error),
                }
            } else {
                plan.retry_deletes.push(key);
            }
            operations += plan.operations;
            let tokens = plan.tokens;
            scoped.commit(plan, None, tokens).await?;
        }
        Ok(operations)
    }
}
