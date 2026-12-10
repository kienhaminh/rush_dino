//! Consolidate (ADR 0035): a dream reads its scope's Observations since its checkpoint in
//! batches and asks the runtime model to propose operations from the closed set. Every
//! operation is checked before anything is written: its evidence must resolve, Guidance must
//! rest only on user or system Observations and read "When ‹condition›, ‹action›", a claim
//! already recorded under its key gains evidence instead of new text, claims of another
//! polarity, condition or scope stay apart with a logged near-collision, every stored
//! qualifier must survive an edit, and Jev must find the text faithful to its sources. A
//! failed check drops the operation with its reason in the journal; the records stay as they
//! were. New and rewritten Guidance must also pass the comprehension test; an item with one
//! episode waits for a second before it is tested and proposed. Each batch commits with the checkpoint past it, unless the operation bound cut it
//! short, in which case the next dream proposes it again and skips the edits already pending.
use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use rushdino_common::{AppError, Result};
use rushdino_providers::Provider;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::jev::JevClient;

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

#[cfg(test)]
pub(crate) use add::infer_memory_scope;
pub(super) use guards::kept_qualifiers;
use guards::{cited, cited_ids, contents, edit_key};
use propose::BATCH;

pub(crate) enum Consolidated {
    Done,
    /// The operation bound was reached; the rest waits for the next dream.
    Bounded,
    OverBudget,
    Deferred(String),
}

pub(crate) struct Consolidator<'a> {
    pub pool: &'a Arc<SqlitePool>,
    pub jev: Option<&'a JevClient>,
    pub provider: &'a Provider,
    pub model: &'a str,
    /// Main's base prompt without guidance/pins, for comprehension tests.
    pub base_prompt: &'a str,
    pub dream_id: &'a str,
    pub max_operations: usize,
    /// Tokens the dream may still spend.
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
#[derive(Default)]
pub(super) struct Plan {
    promotions: Vec<DerivedRecord>,
    pub(super) records: Vec<DerivedRecord>,
    pub(super) changes: Vec<DreamChange>,
    pub(super) attached: Vec<(String, Vec<String>)>,
    /// Waiting `add`s that end their wait, with the item's final text; written last.
    pub(super) settled: Vec<(DreamChange, String)>,
    /// Comprehension cases passed: record, change, episode and whether the item applies.
    pub(super) cases: Vec<(String, String, String, bool)>,
    /// Operations written, toward the dream's bound.
    pub(super) operations: usize,
    /// Tokens spent on comprehension tests.
    pub tokens: u64,
}

#[derive(Deserialize, Default)]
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

#[derive(Deserialize, Default)]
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
        let mut after = after;
        let mut operations = 0;
        let mut spent = 0;
        loop {
            let batch = store.list_since(after, BATCH).await?;
            let Some(last) = batch.last().map(|observation| observation.sequence) else {
                return Ok(Consolidated::Done);
            };
            if spent >= self.token_budget {
                return Ok(Consolidated::OverBudget);
            }
            let mut known = records::current(self.pool).await?;
            let mut pending = records::pending_edits(self.pool).await?;
            pending.extend(records::unfinished_edits(self.pool, after).await?);
            let (proposal, labels, mut tokens) = self.propose(&batch, &known).await?;
            let mut plan = Plan::default();
            let mut complete = true;
            for proposed in proposal.operations {
                // A batch the bound cut short is proposed again; what it already wrote is
                // skipped and does not count.
                if edit_key(&proposed, &labels, &known).is_some_and(|key| pending.contains(&key)) {
                    continue;
                }
                if plan.operations + operations >= self.max_operations {
                    complete = false;
                    break;
                }
                let op = proposed.op.clone();
                match self.plan(&proposed, &labels, &mut known, &mut plan).await {
                    Ok(()) => {}
                    Err(Stop::Drop(reason)) => plan
                        .changes
                        .push(self.dropped(&op, &proposed, &labels, reason)),
                    Err(Stop::Block(reason, rejection)) => {
                        let mut dropped = self.dropped(&op, &proposed, &labels, reason);
                        dropped.detail["blockedBy"] = Value::from(rejection);
                        plan.changes.push(dropped);
                    }
                    Err(Stop::Defer(reason)) => {
                        self.commit(Plan::default(), None, tokens + plan.tokens)
                            .await?;
                        return Ok(Consolidated::Deferred(reason));
                    }
                    Err(Stop::Fail(error)) => return Err(error),
                }
            }
            operations += plan.operations;
            tokens += plan.tokens;
            spent += tokens;
            for change in &mut plan.changes {
                if let Some(detail) = change.detail.as_object_mut() {
                    detail.insert("batchThrough".to_owned(), Value::from(last));
                }
            }
            self.commit(plan, complete.then_some(last), tokens).await?;
            if !complete {
                return Ok(Consolidated::Bounded);
            }
            after = last;
        }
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
        DreamChange::new(self.dream_id, operation, status)
    }

    fn dropped(
        &self,
        op: &str,
        proposed: &Proposed,
        labels: &Labels<'_>,
        reason: String,
    ) -> DreamChange {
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
        change.detail = json!({"proposed": op});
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
                let configured: Option<Option<String>> =
                    sqlx::query_scalar("SELECT model FROM bots WHERE id = ?1")
                        .bind(&bot_id)
                        .fetch_optional(&**self.pool)
                        .await?;
                let effective = configured
                    .flatten()
                    .map(|m| m.trim().to_owned())
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| self.model.to_owned());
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
        for (record, change, episode, applies) in &plan.cases {
            records::insert_case(&mut tx, record, change, episode, *applies, self.model, true)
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
                .unwrap_or_else(|| crate::agent_manager::MAIN_BOT_ID.to_owned());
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
                            let target_model = bot_models
                                .get(&bot_id)
                                .map(String::as_str)
                                .unwrap_or(self.model);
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
            return Ok(crate::agent_manager::MAIN_BOT_ID.to_owned());
        };
        if let Some(record) = plan.records.iter().find(|record| record.id == record_id) {
            return Ok(idle_gate::target_bot_id(record.target.as_deref()).to_owned());
        }
        let target: Option<Option<String>> =
            sqlx::query_scalar("SELECT target FROM derived_records WHERE id = ?1")
                .bind(record_id)
                .fetch_optional(&**self.pool)
                .await?;
        Ok(idle_gate::target_bot_id(target.flatten().as_deref()).to_owned())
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
                    .unwrap_or_else(|| crate::agent_manager::MAIN_BOT_ID.to_owned()),
                record.text.clone(),
            )));
        }
        let row = sqlx::query(
            "SELECT kind, COALESCE(issue, attribute) AS issue_key, \
             COALESCE(target, ?2) AS target_scope, text \
             FROM derived_records WHERE id = ?1",
        )
        .bind(record_id)
        .bind(crate::agent_manager::MAIN_BOT_ID)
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
