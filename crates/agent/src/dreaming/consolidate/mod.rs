//! Consolidate (ADR 0035): a dream reads its scope's Observations since its checkpoint in
//! batches and asks the runtime model to propose operations from the closed set. Every
//! operation is checked before anything is written: its evidence must resolve, Guidance must
//! rest only on user or system Observations and read "When ‹condition›, ‹action›", a claim
//! already recorded under its key gains evidence instead of new text, claims of another
//! polarity, condition or scope stay apart with a logged near-collision, every stored
//! qualifier must survive an edit, and the judge must find the text faithful to its sources. A
//! failed check drops the operation with its reason in the journal; the records stay as they
//! were. New and rewritten Guidance must also pass the comprehension test; an item with one
//! episode waits for a second before it is tested and proposed. Each batch commits with the checkpoint past it, unless the operation bound cut it
//! short, in which case the next dream proposes it again and skips the edits already pending.
use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

pub(super) use super::checks;
use super::{
    idle_gate,
    records::{self, DerivedRecord, DreamChange},
    runs,
    sim::{self, NewSimEntry},
    Checkpoint,
};
use crate::{
    observations::{Observation, ObservationStore},
    pinned_instructions::PinSnapshot,
};

mod add;
mod edits;
mod guards;
mod merge_split;
mod pins;
mod propose;
mod retry;

#[cfg(test)]
pub(crate) use add::infer_memory_scope;
pub(super) use add::{team_source, TeamSource};
pub(super) use guards::kept_qualifiers;
use guards::{cited, cited_ids, contents, edit_key};
use propose::BATCH;

pub(crate) enum Consolidated {
    Done,
    /// The operation bound was reached; the rest waits for the next dream.
    Bounded,
    OverBudget,
}

pub(crate) struct Consolidator<'a> {
    pub pool: &'a Arc<SqlitePool>,
    pub routes: &'a super::routing::DreamRoutes<'a>,
    /// Owner of the current proposal and its local review.
    pub scope_bot: &'a str,
    /// Main's base prompt without guidance/pins, for comprehension tests.
    pub base_prompt: &'a str,
    pub dream_id: &'a str,
    pub max_operations: usize,
    /// Shared token limit for this dream, across all stages and judges.
    pub token_budget: u64,
    /// The longest a Pinned instruction may be.
    pub pin_max_chars: usize,
    /// Minutes a bot must stay idle before staged changes commit silently.
    pub idle_commit_cooldown_minutes: u32,
    /// When true, judge calibration fell below floor and new Guidance admission is paused.
    pub calibration_tripped: bool,
}

/// Why an operation is not written.
pub(super) enum Stop {
    Drop(String),
    /// An undo or rejection of the claim key, named by its change id, blocks the operation.
    Block(String, String),
    Defer(String),
    Fail(AppError),
}

impl From<AppError> for Stop {
    fn from(error: AppError) -> Self {
        Self::Fail(error)
    }
}

pub(super) type Checked<T> = std::result::Result<T, Stop>;

/// What one batch will write, in order.
#[derive(Clone, Default)]
pub(super) struct Plan {
    pub(super) records: Vec<DerivedRecord>,
    pub(super) changes: Vec<DreamChange>,
    deferred: Vec<DreamChange>,
    pub(super) attached: Vec<(String, Vec<String>)>,
    /// Waiting `add`s that end their wait, with the item's final text; written last.
    pub(super) settled: Vec<(DreamChange, String)>,
    /// Comprehension cases passed: record, change, episode and whether the item applies.
    pub(super) cases: Vec<(String, String, String, bool, String, String)>,
    /// Operations written, toward the dream's bound.
    pub(super) operations: usize,
    promotions: Vec<DerivedRecord>,
    /// Tokens spent on comprehension tests.
    pub tokens: u64,
    retry_upserts: Vec<(String, String)>,
    retry_deletes: Vec<String>,
    batch_upserts: Vec<(String, String)>,
    batch_deletes: Vec<String>,
    team_recheck_deletes: Vec<String>,
    team_recheck_deferrals: Vec<(String, String)>,
}

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub(super) struct Proposed {
    pub(super) op: String,
    pub(super) kind: Option<String>,
    pub(super) subject: Option<String>,
    pub(super) attribute: Option<String>,
    pub(super) scope: Option<String>,
    pub(super) polarity: Option<String>,
    pub(super) conditions: Option<String>,
    pub(super) target: Option<String>,
    pub(super) issue: Option<String>,
    pub(super) text: Option<String>,
    pub(super) qualifiers: Vec<String>,
    pub(super) evidence: Vec<String>,
    pub(super) record: Option<String>,
    pub(super) records: Vec<String>,
    pub(super) parts: Vec<Proposed>,
    pub(super) reason: Option<String>,
    pub(super) tier: Option<String>,
    pub(super) near_miss: Option<String>,
    /// The pinned instruction a `pin_*` operation names.
    pub(super) pin: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub(super) struct Proposal {
    pub(super) operations: Vec<Proposed>,
}

/// The batch's Observations and the records shown, by label.
pub(super) struct Labels<'a> {
    pub(super) observations: HashMap<String, &'a Observation>,
    pub(super) records: HashMap<String, String>,
    /// Active pinned instructions shown.
    pub(super) pins: HashMap<String, PinSnapshot>,
    /// Recent user requests.
    pub(super) requests: HashMap<String, String>,
}

impl Consolidator<'_> {
    pub async fn run(&self, after: i64) -> Result<Consolidated> {
        let store = ObservationStore::new(self.pool.clone());
        let mut operations = self.retry_pending().await?;
        operations += self.retry_team_candidates(operations).await?;
        operations += self.retry_batches(operations).await?;
        let mut after = after;
        loop {
            if runs::spent(self.pool, self.dream_id).await? >= self.token_budget {
                return Ok(Consolidated::OverBudget);
            }
            if operations >= self.max_operations {
                let pending: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dream_judge_retries WHERE stage IN ('consolidate','consolidate_batch','team_recheck'))")
                    .fetch_one(&**self.pool).await?;
                return Ok(
                    if pending != 0 || !store.list_since(after, 1).await?.is_empty() {
                        Consolidated::Bounded
                    } else {
                        Consolidated::Done
                    },
                );
            }
            let batch = store.list_since(after, BATCH).await?;
            let Some(last) = batch.last().map(|o| o.sequence) else {
                return Ok(Consolidated::Done);
            };
            let ids: Vec<_> = batch.iter().map(|o| o.id.clone()).collect();
            let eligible: std::collections::HashSet<String> = sqlx::query_scalar(
                "SELECT id FROM shareable_observations WHERE id IN (SELECT value FROM json_each(?1)) AND NOT EXISTS (SELECT 1 FROM dream_priority_sources p WHERE p.observation_id=shareable_observations.id)")
                .bind(json!(ids).to_string()).fetch_all(&**self.pool).await?.into_iter().collect();
            let mut groups: std::collections::BTreeMap<String, Vec<String>> = Default::default();
            for observation in &batch {
                if eligible.contains(&observation.id) {
                    let Some(owner) =
                        super::routing::observation_owner(self.pool, observation).await?
                    else {
                        tracing::warn!(observation_id=%observation.id, "skipping untrusted observation ownership");
                        continue;
                    };
                    groups
                        .entry(owner)
                        .or_default()
                        .push(observation.id.clone());
                }
            }
            let mut plan = Plan::default();
            for (owner, ids) in groups {
                let payload = json!({"owner":owner,"ids":ids}).to_string();
                use sha2::{Digest, Sha256};
                plan.batch_upserts
                    .push((format!("{:x}", Sha256::digest(payload.as_bytes())), payload));
            }
            self.commit(plan, Some(last), 0).await?;
            after = last;
            operations += self.retry_batches(operations).await?;
        }
    }

    fn for_owner<'b>(&'b self, owner: &'b str) -> Result<Consolidator<'b>> {
        self.routes.get(owner)?;
        Ok(Consolidator {
            pool: self.pool,
            routes: self.routes,
            scope_bot: owner,
            base_prompt: self.base_prompt,
            dream_id: self.dream_id,
            max_operations: self.max_operations,
            token_budget: self.token_budget,
            pin_max_chars: self.pin_max_chars,
            idle_commit_cooldown_minutes: self.idle_commit_cooldown_minutes,
            calibration_tripped: self.calibration_tripped,
        })
    }

    async fn scoped_records(&self, owner: &str) -> Result<Vec<DerivedRecord>> {
        let restricted: std::collections::HashSet<String> = sqlx::query_scalar(
            "SELECT DISTINCT d.id FROM derived_records d, json_each(d.evidence_json) e JOIN observations o ON o.id=e.value WHERE NOT EXISTS (SELECT 1 FROM shareable_observations s WHERE s.id=o.id)")
            .fetch_all(&**self.pool).await?.into_iter().collect();
        let mut known = records::current(self.pool).await?;
        known.retain(|r| {
            !restricted.contains(&r.id)
                && (r.target.as_deref() == Some("team")
                    || if owner == self.routes.main_id() {
                        !r.memory_scope.starts_with("bot:")
                            && !r.target.as_deref().is_some_and(|t| t.starts_with("agent:"))
                    } else {
                        (r.memory_scope == crate::memory_scope::bot_scope(owner)
                            || r.memory_scope.starts_with("project:"))
                            && (r.kind != "guidance"
                                || r.target.as_deref() == Some(&format!("agent:{owner}")))
                    })
        });
        let store = ObservationStore::new(self.pool.clone());
        let mut scoped = Vec::new();
        for record in known {
            if record.target.as_deref() == Some("team")
                && record.status == "waiting"
                && super::team_nominations::sources(self.pool, &record.evidence)
                    .await?
                    .is_none()
            {
                continue;
            }
            if record.target.as_deref() != Some("team") {
                if owner != self.routes.main_id()
                    && record.memory_scope.starts_with("project:")
                    && record.evidence.is_empty()
                {
                    continue;
                }
                let evidence = store.by_ids(&record.evidence).await?;
                let mut valid = evidence.len() == record.evidence.len();
                for observation in &evidence {
                    if super::routing::observation_owner(self.pool, observation)
                        .await?
                        .as_deref()
                        != Some(owner)
                    {
                        valid = false;
                    }
                }
                if !valid {
                    continue;
                }
            }
            scoped.push(record);
        }
        Ok(scoped)
    }

    async fn retry_batches(&self, already: usize) -> Result<usize> {
        let rows = sqlx::query("SELECT item_key,payload FROM dream_judge_retries WHERE stage='consolidate_batch' AND last_dream<>?1 ORDER BY COALESCE(json_extract(payload,'$.priority'),4),rowid LIMIT 100")
            .bind(self.dream_id).fetch_all(&**self.pool).await?;
        let mut operations = 0;
        for row in rows {
            if already + operations >= self.max_operations
                || runs::spent(self.pool, self.dream_id).await? >= self.token_budget
            {
                break;
            }
            let key: String = row.try_get("item_key")?;
            let payload: String = row.try_get("payload")?;
            let value: Value =
                serde_json::from_str(&payload).map_err(|e| AppError::Agent(e.to_string()))?;
            let owner = value["owner"].as_str().unwrap_or("");
            let ids: Vec<String> = serde_json::from_value(value["ids"].clone())
                .map_err(|e| AppError::Agent(e.to_string()))?;
            let observations = ObservationStore::new(self.pool.clone())
                .by_ids(&ids)
                .await?;
            let eligible: std::collections::HashSet<String> = sqlx::query_scalar(
                "SELECT o.id FROM shareable_observations o LEFT JOIN dream_priority_sources p ON p.observation_id=o.id
                 WHERE o.id IN (SELECT value FROM json_each(?1)) AND p.issue_id IS ?2")
                .bind(json!(ids).to_string()).bind(value["issue"].as_str()).fetch_all(&**self.pool).await?.into_iter().collect();
            let mut batch = Vec::new();
            for o in observations {
                if eligible.contains(&o.id)
                    && super::routing::observation_owner(self.pool, &o)
                        .await?
                        .as_deref()
                        == Some(owner)
                {
                    batch.push(o);
                }
            }
            let scoped = match self.for_owner(owner) {
                Ok(scoped) => scoped,
                Err(_) => {
                    sqlx::query("INSERT OR REPLACE INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate_batch',?1,?2,?3)")
                    .bind(&key).bind(&payload).bind(self.dream_id).execute(&**self.pool).await?;
                    continue;
                }
            };
            let mut known = scoped.scoped_records(owner).await?;
            let mut plan = Plan::default();
            if !batch.is_empty() {
                let proposal = scoped.propose(&batch, &known);
                let response = match value["issue"].as_str() {
                    Some(id) => super::telemetry::with_issue(id, proposal).await,
                    None => proposal.await,
                };
                let (proposal, labels, tokens) = match response {
                    Ok(v) => v,
                    Err(
                        error @ (AppError::Agent(_)
                        | AppError::Provider(_)
                        | AppError::ProviderFailed(_)),
                    ) => {
                        tracing::warn!(%error, owner, "dream proposal deferred");
                        sqlx::query("INSERT OR REPLACE INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate_batch',?1,?2,?3)")
                        .bind(&key).bind(&payload).bind(self.dream_id).execute(&**self.pool).await?;
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let pending = records::pending_edits(self.pool).await?;
                for proposed in proposal.operations {
                    if edit_key(&proposed, &labels, &known)
                        .is_some_and(|key| pending.contains(&key))
                    {
                        continue;
                    }
                    if already + operations + plan.operations >= self.max_operations {
                        let mut retry = retry::Retry::capture(&proposed, &labels, &known, owner);
                        retry.depend_on_planned_changes(&plan);
                        plan.retry_upserts.push(retry.encode()?);
                        continue;
                    }
                    let before_plan = plan.clone();
                    let before_known = known.clone();
                    let attempt = uuid::Uuid::new_v4().to_string();
                    let check = scoped.plan_scoped(&proposed, &labels, &mut known, &mut plan);
                    match super::telemetry::with_proposal(&attempt, Box::pin(check)).await {
                        Ok(()) => {}
                        Err(Stop::Drop(reason)) => plan
                            .changes
                            .push(scoped.dropped(&attempt, &proposed, &labels, reason)),
                        Err(Stop::Block(reason, rejection)) => {
                            let mut change = scoped.dropped(&attempt, &proposed, &labels, reason);
                            change.detail["blockedBy"] = Value::from(rejection);
                            plan.changes.push(change);
                        }
                        Err(Stop::Defer(reason)) => {
                            tracing::debug!(%reason, "deferring consolidation item");
                            let extra = plan.tokens.saturating_sub(before_plan.tokens);
                            plan = before_plan;
                            plan.tokens += extra;
                            known = before_known;
                            plan.deferred
                                .push(scoped.dropped(&attempt, &proposed, &labels, reason));
                            plan.retry_upserts.push(
                                retry::Retry::capture(&proposed, &labels, &known, owner)
                                    .encode()?,
                            );
                        }
                        Err(Stop::Fail(error)) => return Err(error),
                    }
                }
                plan.tokens += tokens;
            }
            plan.batch_deletes.push(key);
            operations += plan.operations;
            let tokens = plan.tokens;
            scoped.commit(plan, None, tokens).await?;
        }
        Ok(operations)
    }

    async fn plan_scoped(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let ids: Vec<_> = proposed
            .evidence
            .iter()
            .filter_map(|label| labels.observations.get(label).map(|o| &o.id))
            .collect();
        let issue: Option<String> = sqlx::query_scalar(
            "SELECT DISTINCT p.issue_id FROM dream_priority_sources p
             JOIN dream_issues i ON i.id=p.issue_id WHERE i.agent_id=?1 AND i.status='investigated'
             AND p.observation_id IN (SELECT value FROM json_each(?2)) ORDER BY i.priority LIMIT 1",
        )
        .bind(self.scope_bot)
        .bind(json!(ids).to_string())
        .fetch_optional(&**self.pool)
        .await
        .map_err(AppError::from)?;
        let review = Box::pin(self.review_scoped(proposed, labels, known, plan));
        match issue {
            Some(id) => super::telemetry::with_issue(&id, review).await,
            None => review.await,
        }
    }

    async fn review_scoped(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let target = proposed.target.as_deref();
        if proposed.op == "add" && proposed.kind.as_deref() == Some("guidance") {
            if let Some(bot) = checks::guidance_agent_id(target) {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1)")
                        .bind(bot)
                        .fetch_one(&**self.pool)
                        .await
                        .map_err(AppError::from)?;
                if !exists {
                    return Err(Stop::Drop(format!("Guidance names unknown bot {bot}")));
                }
            }
            if target == Some("team")
                && proposed
                    .scope
                    .as_deref()
                    .is_some_and(|scope| scope != "global")
            {
                return Err(Stop::Drop(
                    "team Guidance requires global claim scope".into(),
                ));
            }
            let personal_owner = match target {
                Some("main") => Some(self.routes.main_id()),
                _ => checks::guidance_agent_id(target),
            };
            if personal_owner.is_some_and(|owner| owner != self.scope_bot) {
                return Err(Stop::Drop(
                    "personal Guidance must come from the target bot's own work".into(),
                ));
            }
        }
        let team_add = proposed.op == "add" && target == Some("team");
        if team_add && proposed.kind.as_deref() != Some("guidance") {
            return Err(Stop::Drop(
                "only Guidance can be nominated for the team".into(),
            ));
        }
        if self.scope_bot != self.routes.main_id()
            && proposed.op != "add"
            && proposed
                .record
                .iter()
                .chain(&proposed.records)
                .any(|label| {
                    labels
                        .records
                        .get(label)
                        .and_then(|id| known.iter().find(|r| &r.id == id))
                        .is_some_and(|r| r.target.as_deref() == Some("team"))
                })
        {
            return Err(Stop::Drop("only Main may edit team records".into()));
        }
        if team_add {
            let evidence = cited(&proposed.evidence, labels)?;
            guards::supports_guidance(&evidence)?;
            for observation in &evidence {
                match team_source(self.pool, observation).await? {
                    TeamSource::Bot(bot) if bot == self.scope_bot => {}
                    TeamSource::Operational => {}
                    _ => {
                        return Err(Stop::Drop(
                            "team nomination evidence is not attributable to its owner".into(),
                        ))
                    }
                }
            }
            let sources = contents(&evidence);
            let text = proposed.text.as_deref().unwrap_or("");
            let route = self
                .routes
                .get(self.scope_bot)
                .map_err(|e| Stop::Defer(e.to_string()))?;
            let faithful = route
                .judge
                .faithful_chance(text, &sources)
                .await
                .map_err(|e| Stop::Defer(format!("team nomination check unavailable: {e}")))?;
            let nomination = json!({"rule": text, "subject": proposed.subject, "attribute": proposed.attribute,
                "conditions": proposed.conditions, "issue": proposed.issue, "qualifiers": proposed.qualifiers}).to_string();
            let safe = route
                .judge
                .team_nomination_chance(&nomination, &sources)
                .await
                .map_err(|e| Stop::Defer(format!("team nomination review unavailable: {e}")))?;
            if faithful < 0.5 || safe < 0.5 {
                return Err(Stop::Drop(
                    "team nomination did not pass source and privacy review".into(),
                ));
            }
            let ids: Vec<String> = evidence.iter().map(|o| o.id.clone()).collect();
            super::team_nominations::record(self.pool, self.scope_bot, &ids, text).await?;
            if self.scope_bot != self.routes.main_id() {
                return self
                    .for_owner(self.routes.main_id())
                    .map_err(|error| Stop::Defer(error.to_string()))?
                    .add(proposed, labels, known, plan)
                    .await;
            }
        }
        self.plan(proposed, labels, known, plan).await
    }

    async fn plan(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        match proposed.op.as_str() {
            "promote" => self.propose_promotion(proposed, labels, known, plan).await,
            "add" => self.add(proposed, labels, known, plan).await,
            "rephrase" => self.rephrase(proposed, labels, known, plan).await,
            "merge" => self.merge(proposed, labels, known, plan).await,
            "split" => self.split(proposed, labels, known, plan).await,
            "retire" | "reclassify" | "delete" => {
                self.status_change(proposed, labels, known, plan).await
            }
            "pin_rephrase" | "pin_retire" | "pin_delete" => {
                self.pin_change(proposed, labels, plan).await
            }
            "flag_conflict" => self.flag_conflict(proposed, labels, known, plan),
            other => Err(Stop::Drop(format!("{other} is not an operation"))),
        }
    }

    async fn propose_promotion(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &[DerivedRecord],
        plan: &mut Plan,
    ) -> Checked<()> {
        let record = proposed
            .record
            .as_deref()
            .and_then(|label| labels.records.get(label))
            .and_then(|id| known.iter().find(|record| &record.id == id))
            .ok_or_else(|| Stop::Drop("promotion must name a visible Memory".into()))?;
        if record.kind != "memory"
            || record.status != "active"
            || record.version < 1
            || !record
                .memory_scope
                .strip_prefix("project:")
                .is_some_and(|id| !id.is_empty())
            || record.evidence.is_empty()
        {
            return Err(Stop::Drop(
                "promotion requires active evidence-backed Space Memory".into(),
            ));
        }
        if plan.promotions.iter().any(|item| item.id == record.id) {
            return Ok(());
        }
        plan.promotions.push(record.clone());
        plan.operations += 1;
        Ok(())
    }

    pub(super) fn change(&self, operation: &str, status: &str) -> DreamChange {
        let mut change = DreamChange::new(self.dream_id, operation, status);
        // Collisions are secondary log entries, not an additional validation.
        if operation != "near_collision" {
            if let Some(id) = super::telemetry::proposal_id() {
                change.id = id;
            }
        }
        change
    }

    fn dropped(
        &self,
        attempt: &str,
        proposed: &Proposed,
        labels: &Labels<'_>,
        reason: String,
    ) -> DreamChange {
        let op = proposed.op.as_str();
        let operation = if matches!(
            op,
            "add"
                | "merge"
                | "split"
                | "rephrase"
                | "retire"
                | "delete"
                | "flag_conflict"
                | "reclassify"
                | "pin_rephrase"
                | "pin_retire"
                | "pin_delete"
        ) {
            op
        } else {
            "add"
        };
        let mut change = self.change(operation, "dropped");
        change.id = attempt.to_owned();
        change.record_id = proposed
            .record
            .as_deref()
            .and_then(|label| labels.records.get(label))
            .cloned();
        change.pin_id = proposed
            .pin
            .as_deref()
            .and_then(|label| labels.pins.get(label))
            .map(|pin| pin.id.clone());
        change.text = proposed.text.clone();
        change.evidence = proposed
            .evidence
            .iter()
            .filter_map(|label| labels.observations.get(label))
            .map(|observation| observation.id.clone())
            .collect();
        change.detail = json!({"proposed": op,"kind":proposed.kind,"subject":proposed.subject});
        change.reason = Some(reason);
        change
    }

    /// Writes `plan` and, when `through` is set, moves the checkpoint past it, in one
    /// transaction. Changes targeting an active or recently active bot stage until that bot
    /// sleeps past `idle_commit_cooldown_minutes`.
    pub(crate) async fn commit(&self, plan: Plan, through: Option<i64>, tokens: u64) -> Result<()> {
        // Compute idle readiness, bot models, and record metadata before opening `BEGIN IMMEDIATE`
        // so we never query `self.pool` while holding a SQLite write transaction.
        let mut change_bots: HashMap<String, String> = HashMap::new();
        let mut bot_ready: HashMap<String, bool> = HashMap::new();
        let mut bot_models: HashMap<String, String> = HashMap::new();
        let mut record_meta: HashMap<String, (String, String, String, String)> = HashMap::new();
        let cooldown = chrono::Duration::minutes(i64::from(self.idle_commit_cooldown_minutes));
        let now = Utc::now();
        for change in plan
            .changes
            .iter()
            .chain(plan.settled.iter().map(|(change, _)| change))
            .filter(|change| change.status == "proposed")
        {
            let bot_id = self.change_target_bot(change, &plan).await?;
            if !bot_ready.contains_key(&bot_id) {
                let ready =
                    idle_gate::bot_ready_for_silent_commit(self.pool, &bot_id, cooldown, now)
                        .await?;
                bot_ready.insert(bot_id.clone(), ready);
                let effective = self
                    .routes
                    .get(&bot_id)
                    .map(|route| route.choice.model.clone())
                    .unwrap_or_else(|_| "unknown".to_owned());
                bot_models.insert(bot_id.clone(), effective);
            }
            if let Some(record_id) = change.record_id.as_deref() {
                if !record_meta.contains_key(record_id) {
                    if let Some(meta) = self.record_sim_meta(record_id, &plan).await? {
                        record_meta.insert(record_id.to_owned(), meta);
                    }
                }
            }
            change_bots.insert(change.id.clone(), bot_id);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for key in &plan.team_recheck_deletes {
            sqlx::query(
                "DELETE FROM dream_judge_retries WHERE stage='team_recheck' AND item_key=?1",
            )
            .bind(key)
            .execute(&mut *tx)
            .await?;
        }
        for (key, payload) in &plan.team_recheck_deferrals {
            sqlx::query(
                "DELETE FROM dream_judge_retries WHERE stage='team_recheck' AND item_key=?1",
            )
            .bind(key)
            .execute(&mut *tx)
            .await?;
            sqlx::query("INSERT INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('team_recheck',?1,?2,?3)")
                .bind(key).bind(payload).bind(self.dream_id).execute(&mut *tx).await?;
        }
        for (key, payload) in &plan.batch_upserts {
            sqlx::query("INSERT OR IGNORE INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate_batch',?1,?2,'')")
                .bind(key).bind(payload).execute(&mut *tx).await?;
        }
        for key in &plan.batch_deletes {
            sqlx::query(
                "DELETE FROM dream_judge_retries WHERE stage='consolidate_batch' AND item_key=?1",
            )
            .bind(key)
            .execute(&mut *tx)
            .await?;
        }
        for (key, payload) in &plan.retry_upserts {
            // Move a failed retry to the back so persistent failures cannot starve later items.
            sqlx::query(
                "DELETE FROM dream_judge_retries WHERE stage='consolidate' AND item_key=?1",
            )
            .bind(key)
            .execute(&mut *tx)
            .await?;
            sqlx::query("INSERT INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES('consolidate',?1,?2,?3) ON CONFLICT(stage,item_key) DO UPDATE SET payload=excluded.payload,last_dream=excluded.last_dream")
                .bind(key).bind(payload).bind(self.dream_id).execute(&mut *tx).await?;
        }
        for key in &plan.retry_deletes {
            sqlx::query(
                "DELETE FROM dream_judge_retries WHERE stage='consolidate' AND item_key=?1",
            )
            .bind(key)
            .execute(&mut *tx)
            .await?;
        }
        for attempt in &plan.deferred {
            // The executable retry can be replaced or removed. Keep the attempted
            // wording and checks in the same transaction as the retry checkpoint.
            let private = attempt.operation.starts_with("pin_");
            let subject = attempt.detail["subject"]
                .as_str()
                .unwrap_or(&attempt.operation);
            let kind = attempt.detail["kind"].as_str().unwrap_or("memory");
            sqlx::query("INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,evidence_json,created_at,redacted)
                VALUES(?1,?2,?3,?4,(SELECT text FROM derived_records WHERE id=?5),?6,?7,?8,?9)")
                .bind(&attempt.id).bind(self.dream_id).bind(kind).bind(subject)
                .bind(&attempt.record_id).bind(attempt.text.as_deref().filter(|_|!private))
                .bind(json!(attempt.evidence).to_string()).bind(&attempt.created_at).bind(private).execute(&mut *tx).await?;
            super::learning::event(
                &mut tx,
                &attempt.id,
                self.dream_id,
                "inconclusive",
                attempt.reason.as_deref().unwrap_or("Review deferred"),
                &attempt.detail,
            )
            .await?;
        }
        for record in &plan.promotions {
            super::promotion::insert_proposal(&mut tx, self.dream_id, record).await?;
        }
        for record in &plan.records {
            records::insert_record(&mut tx, record).await?;
        }
        for (record, evidence) in &plan.attached {
            records::attach(&mut tx, record, evidence).await?;
        }
        for change in &plan.changes {
            records::insert_change(&mut tx, change).await?;
        }
        for (change, text) in &plan.settled {
            records::settle_waiting(&mut tx, change, text).await?;
        }
        for (record, change, episode, applies, bot, model) in &plan.cases {
            records::insert_case(
                &mut tx,
                records::NewRegressionCase {
                    record_id: record,
                    change_id: change,
                    episode,
                    applies: *applies,
                    model,
                    passed: true,
                    bot_id: bot,
                },
            )
            .await?;
        }
        // Only records with fresh passing comprehension cases can graduate to team delivery.
        // This also covers waiting drafts and all outputs of a split in this transaction.
        if !plan.cases.is_empty() {
            let tested: Vec<_> = plan.cases.iter().map(|(id, _, _, _, _, _)| id).collect();
            sqlx::query(
                "UPDATE derived_records SET team_delivery_eligible=1 \
                 WHERE kind='guidance' AND target='team' AND status='proposed' \
                 AND claim_scope='global' AND memory_scope='general' \
                 AND id IN (SELECT value FROM json_each(?1))",
            )
            .bind(json!(tested).to_string())
            .execute(&mut *tx)
            .await?;
        }
        let applying = plan
            .changes
            .iter()
            .chain(plan.settled.iter().map(|(change, _)| change))
            .filter(|change| change.status == "proposed");
        for change in applying {
            let bot_id = change_bots
                .get(&change.id)
                .cloned()
                .unwrap_or_else(|| self.routes.main_id().to_owned());
            let ready = bot_ready.get(&bot_id).copied().unwrap_or(true);
            let sim_status = if !ready {
                idle_gate::stage_change(&mut tx, &change.id).await?;
                Some("staged")
            } else {
                // An earlier change of this batch moved the record on: this one cannot apply.
                match records::apply_auto(&mut tx, &change.id).await {
                    Ok(()) => Some("applied"),
                    Err(AppError::Conflict(reason)) => {
                        records::drop_change(&mut tx, &change.id, &reason).await?;
                        None
                    }
                    Err(error) => return Err(error),
                }
            };
            if let (Some(status), Some(record_id)) = (sim_status, change.record_id.as_deref()) {
                if matches!(
                    change.operation.as_str(),
                    "add" | "rephrase" | "merge" | "split" | "retire" | "return"
                ) {
                    if let Some((kind, issue_key, target_scope, fallback_text)) =
                        record_meta.get(record_id)
                    {
                        if kind == "guidance" {
                            if matches!(
                                change.operation.as_str(),
                                "add" | "rephrase" | "merge" | "split"
                            ) {
                                sqlx::query(
                                    "UPDATE dream_issues SET change_id=?1 WHERE agent_id=?2
                                     AND status='investigated' AND change_id IS NULL AND id IN (
                                        SELECT issue_id FROM dream_priority_sources
                                        WHERE observation_id IN (SELECT value FROM json_each(?3)))",
                                )
                                .bind(&change.id)
                                .bind(&bot_id)
                                .bind(json!(change.evidence).to_string())
                                .execute(&mut *tx)
                                .await?;
                            }
                            let target_model = bot_models
                                .get(&bot_id)
                                .map(String::as_str)
                                .unwrap_or("unknown");
                            let diff = format!(
                                "{}: {}",
                                change.operation,
                                change.text.as_deref().unwrap_or(fallback_text.as_str())
                            );
                            let rationale = change.reason.as_deref().unwrap_or("");
                            let predicted =
                                format!("apply {} for {}", change.operation, target_scope);
                            sim::record_in(
                                &mut tx,
                                &NewSimEntry {
                                    dream_id: Some(self.dream_id),
                                    change_id: Some(&change.id),
                                    proposal_id: None,
                                    record_id: Some(record_id),
                                    issue_key,
                                    target_scope,
                                    target_model,
                                    edit_diff: &diff,
                                    rationale,
                                    predicted_effect: &predicted,
                                    status,
                                },
                            )
                            .await?;
                        }
                    }
                }
            }
        }
        if let Some(sequence) = through {
            runs::advance(
                &mut tx,
                Checkpoint {
                    observation_sequence: sequence,
                    ..Checkpoint::default()
                },
            )
            .await?;
        }
        runs::count_operations(
            &mut tx,
            self.dream_id,
            i64::try_from(plan.operations).unwrap_or(i64::MAX),
            i64::try_from(tokens).unwrap_or(i64::MAX),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn change_target_bot(&self, change: &DreamChange, plan: &Plan) -> Result<String> {
        let Some(record_id) = change.record_id.as_deref() else {
            return Ok(self.routes.main_id().to_owned());
        };
        if let Some(record) = plan.records.iter().find(|record| record.id == record_id) {
            let target = idle_gate::target_bot_id(record.target.as_deref());
            return Ok(if target == "main" {
                self.routes.main_id()
            } else {
                target
            }
            .to_owned());
        }
        let target: Option<Option<String>> =
            sqlx::query_scalar("SELECT target FROM derived_records WHERE id = ?1")
                .bind(record_id)
                .fetch_optional(&**self.pool)
                .await?;
        let target = target.flatten();
        let bot = idle_gate::target_bot_id(target.as_deref());
        Ok(if bot == "main" {
            self.routes.main_id()
        } else {
            bot
        }
        .to_owned())
    }

    async fn record_sim_meta(
        &self,
        record_id: &str,
        plan: &Plan,
    ) -> Result<Option<(String, String, String, String)>> {
        if let Some(record) = plan.records.iter().find(|record| record.id == record_id) {
            return Ok(Some((
                record.kind.clone(),
                record
                    .issue
                    .clone()
                    .unwrap_or_else(|| record.attribute.clone()),
                record
                    .target
                    .clone()
                    .unwrap_or_else(|| crate::agent_manager::MAIN_BOT_SLUG.to_owned()),
                record.text.clone(),
            )));
        }
        let row = sqlx::query(
            "SELECT kind, COALESCE(issue, attribute) AS issue_key, \
             COALESCE(target, ?2) AS target_scope, text \
             FROM derived_records WHERE id = ?1",
        )
        .bind(record_id)
        .bind(crate::agent_manager::MAIN_BOT_SLUG)
        .fetch_optional(&**self.pool)
        .await?;
        Ok(row.map(|row| {
            (
                row.get("kind"),
                row.get("issue_key"),
                row.get("target_scope"),
                row.get("text"),
            )
        }))
    }
}
