//! Measurement (ADR 0035): one user's volume is too low for before/after comparison, so each
//! dream judges each turn whose recorded memory search returned an active Guidance item: whether
//! its condition applied (an opportunity) and whether the reply took its action (complied). A
//! user correction of that reply found in the day's log is harm, counted against an item only
//! when it was the sole newly admitted item that complied on the turn; otherwise the turn is
//! flagged for review. An item harmed on enough complied opportunities is reverted; one with
//! persistently low compliance, or the weakest while Guidance is over budget, retires. Each
//! turn's judgments and durable retries commit with the measured checkpoint past it.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rushdino_common::{config::DreamingConfig, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use super::{
    gather::{ends_turn, user_speaker},
    messages_of, records, runs,
};

/// Minimum probability for a positive judgment.
const JUDGED: f64 = 0.5;
/// Limit expensive failures per dream while continuing to queue unscored work.
const MAX_FAILED_JUDGMENTS: usize = 4;
const RETRY_PAGE: i64 = 16;

/// One Main turn's judgment of one Guidance item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub id: String,
    pub record_id: String,
    pub dream_id: String,
    pub admission_id: Option<String>,
    pub conversation_id: String,
    pub reply_message_id: String,
    pub epoch_id: Option<String>,
    /// The user's request the reply answered.
    pub request: String,
    pub opportunity: bool,
    pub complied: bool,
    /// The user corrected the reply and the harm counts against this item.
    pub harm: bool,
    /// The user corrected the reply, but another newly admitted item complied too.
    pub flagged: bool,
    /// The Observation of the correction.
    pub correction_id: Option<String>,
    pub labeled_opportunity: Option<bool>,
    pub labeled_complied: Option<bool>,
    pub labeled_at: Option<String>,
    pub created_at: String,
}

/// A Guidance item's measured effect.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub opportunities: i64,
    pub complied: i64,
    pub harmed: i64,
    pub flagged: i64,
    /// `insufficient_data`, `harmful`, `low_compliance` or `measured`.
    pub verdict: String,
}

/// Agreement between the dream's judgments and the operator's hand labels.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Calibration {
    pub labeled: i64,
    /// Share of labeled turns where the opportunity judgment matches the label.
    pub opportunity_agreement: Option<f64>,
    pub compliance_agreement: Option<f64>,
}

const COLUMNS: &str =
    "id,record_id,dream_id,admission_id,conversation_id,reply_message_id,epoch_id,request,\
     opportunity,complied,harm,flagged,correction_id,labeled_opportunity,labeled_complied,\
     labeled_at,created_at";

impl Effect {
    pub(crate) fn verdict(mut self, settings: &DreamingConfig) -> Self {
        self.verdict = if self.harmed >= i64::from(settings.harm_to_revert) {
            "harmful"
        } else if self.opportunities < i64::from(settings.min_opportunities) {
            "insufficient_data"
        } else if self.complied * 100
            < self.opportunities * i64::from(settings.low_compliance_percent)
        {
            "low_compliance"
        } else {
            "measured"
        }
        .to_owned();
        self
    }
}

/// The measured effect of each Guidance item, by record id.
pub async fn effects(
    pool: &SqlitePool,
    settings: &DreamingConfig,
) -> Result<HashMap<String, Effect>> {
    let rows = sqlx::query(&format!(
        "SELECT r.id, COALESCE(SUM(m.opportunity),0) AS opportunities, \
             COALESCE(SUM(m.opportunity AND m.complied),0) AS complied, \
             COALESCE(SUM(m.harm),0) AS harmed, COALESCE(SUM(m.flagged),0) AS flagged \
             FROM derived_records r LEFT JOIN guidance_measurements m ON m.record_id=r.id \
             AND m.admission_id IS COALESCE(({}),({})) \
             WHERE r.kind='guidance' GROUP BY r.id",
        records::admission_subquery("r.id"),
        records::last_admission_subquery("r.id")
    ))
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            let effect = Effect {
                opportunities: row.try_get("opportunities")?,
                complied: row.try_get("complied")?,
                harmed: row.try_get("harmed")?,
                flagged: row.try_get("flagged")?,
                verdict: String::new(),
            };
            Ok((row.try_get("id")?, effect.verdict(settings)))
        })
        .collect()
}

/// The turns measured for Guidance item `record_id`, oldest first.
pub async fn list(pool: &SqlitePool, record_id: &str) -> Result<Vec<Measurement>> {
    sqlx::query(&format!(
        "SELECT {COLUMNS} FROM guidance_measurements WHERE record_id=?1 ORDER BY created_at, rowid"
    ))
    .bind(record_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_measurement)
    .collect()
}

/// Records the operator's hand label of measured turn `id`.
pub async fn label(
    pool: &SqlitePool,
    id: &str,
    opportunity: bool,
    complied: bool,
) -> Result<Measurement> {
    let updated = sqlx::query(
        "UPDATE guidance_measurements SET labeled_opportunity=?2, labeled_complied=?3, \
         labeled_at=?4 WHERE id=?1",
    )
    .bind(id)
    .bind(opportunity)
    .bind(complied)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("measurement {id}")));
    }
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM guidance_measurements WHERE id=?1"
    ))
    .bind(id)
    .fetch_one(pool)
    .await?;
    map_measurement(&row)
}

/// How judgments of Guidance agree with the hand-labeled sample.
pub async fn calibration(pool: &SqlitePool) -> Result<Calibration> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS labeled, \
         AVG(m.opportunity = m.labeled_opportunity) AS opportunity, \
         AVG(m.complied = m.labeled_complied) AS compliance \
         FROM guidance_measurements m WHERE m.labeled_at IS NOT NULL",
    )
    .fetch_one(pool)
    .await?;
    Ok(Calibration {
        labeled: row.try_get("labeled")?,
        opportunity_agreement: row.try_get("opportunity")?,
        compliance_agreement: row.try_get("compliance")?,
    })
}

/// Summary health digest for the Brain UI covering outcomes, stability, calibration, and research.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DreamHealthDigest {
    pub calibration: Calibration,
    pub calibration_circuit_breaker_tripped: bool,
    pub guidance_active: i64,
    pub guidance_staged: i64,
    pub guidance_reverted: i64,
    pub guidance_retired: i64,
    pub operator_undos: i64,
    pub sim_stale_model: i64,
    pub sim_rejected: i64,
    pub tool_errors_7d: i64,
    pub corrections_7d: i64,
    pub pending_skill_proposals: i64,
    pub queued_learning_agenda: i64,
    pub flagged_research_briefs: i64,
}

/// Returns true when enough labeled audit samples exist and judge agreement drops below the
/// configured floor, pausing new Guidance admission.
pub async fn calibration_tripped(pool: &SqlitePool, settings: &DreamingConfig) -> Result<bool> {
    let cal = calibration(pool).await?;
    Ok(is_calibration_tripped(&cal, settings))
}

pub(crate) fn is_calibration_tripped(cal: &Calibration, settings: &DreamingConfig) -> bool {
    if cal.labeled < settings.calibration_min_labeled.max(1) {
        return false;
    }
    let floor = f64::from(settings.calibration_min_agreement_percent.min(100)) / 100.0;
    cal.opportunity_agreement.is_some_and(|v| v < floor)
        || cal.compliance_agreement.is_some_and(|v| v < floor)
}

/// Computes the SQLite-backed operator health digest without invoking any LLM.
pub async fn health_digest(
    pool: &SqlitePool,
    settings: &DreamingConfig,
) -> Result<DreamHealthDigest> {
    let cal = calibration(pool).await?;
    let tripped = is_calibration_tripped(&cal, settings);
    let since_7d = (Utc::now() - chrono::Duration::days(7)).to_rfc3339();

    let guidance_active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM derived_records WHERE kind='guidance' AND status='active'",
    )
    .fetch_one(pool)
    .await?;
    let guidance_staged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM derived_records WHERE kind='guidance' AND status='staged'",
    )
    .fetch_one(pool)
    .await?;
    let guidance_reverted: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_changes \
         WHERE undone_at IS NOT NULL AND json_extract(detail_json, '$.revertedFor') IS NOT NULL",
    )
    .fetch_one(pool)
    .await?;
    let guidance_retired: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM derived_records WHERE kind='guidance' AND status='retired'",
    )
    .fetch_one(pool)
    .await?;
    let operator_undos: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_changes \
         WHERE undone_at IS NOT NULL AND json_extract(detail_json, '$.revertedFor') IS NULL",
    )
    .fetch_one(pool)
    .await?;
    let sim_stale_model: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM dream_sim_entries WHERE status='stale_model'")
            .fetch_one(pool)
            .await?;
    let sim_rejected: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM dream_sim_entries WHERE status='rejected'")
            .fetch_one(pool)
            .await?;
    let tool_errors_7d: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM observations WHERE kind='trace' AND created_at >= ?1",
    )
    .bind(&since_7d)
    .fetch_one(pool)
    .await?;
    let corrections_7d: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM observations WHERE kind='correction' AND created_at >= ?1",
    )
    .bind(&since_7d)
    .fetch_one(pool)
    .await?;
    let pending_skill_proposals: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_skill_proposals WHERE status IN ('proposed','acknowledged')",
    )
    .fetch_one(pool)
    .await?;
    let queued_learning_agenda: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM dream_learning_agenda WHERE status='queued'")
            .fetch_one(pool)
            .await?;
    let flagged_research_briefs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_research_briefs WHERE lint_status='flagged'",
    )
    .fetch_one(pool)
    .await?;

    Ok(DreamHealthDigest {
        calibration: cal,
        calibration_circuit_breaker_tripped: tripped,
        guidance_active,
        guidance_staged,
        guidance_reverted,
        guidance_retired,
        operator_undos,
        sim_stale_model,
        sim_rejected,
        tool_errors_7d,
        corrections_7d,
        pending_skill_proposals,
        queued_learning_agenda,
        flagged_research_briefs,
    })
}

fn map_measurement(row: &SqliteRow) -> Result<Measurement> {
    Ok(Measurement {
        id: row.try_get("id")?,
        record_id: row.try_get("record_id")?,
        dream_id: row.try_get("dream_id")?,
        admission_id: row.try_get("admission_id")?,
        conversation_id: row.try_get("conversation_id")?,
        reply_message_id: row.try_get("reply_message_id")?,
        epoch_id: row.try_get("epoch_id")?,
        request: row.try_get("request")?,
        opportunity: row.try_get("opportunity")?,
        complied: row.try_get("complied")?,
        harm: row.try_get("harm")?,
        flagged: row.try_get("flagged")?,
        correction_id: row.try_get("correction_id")?,
        labeled_opportunity: row.try_get("labeled_opportunity")?,
        labeled_complied: row.try_get("labeled_complied")?,
        labeled_at: row.try_get("labeled_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub(crate) struct Measurer<'a> {
    pub pool: &'a SqlitePool,
    pub routes: &'a super::routing::DreamRoutes<'a>,
    pub dream_id: &'a str,
    pub settings: &'a DreamingConfig,
}

#[derive(Serialize, Deserialize)]
struct PendingMeasurement {
    reply_id: String,
    conversation_id: String,
    reply: String,
    request: String,
    items: Vec<PendingItem>,
}

#[derive(Serialize, Deserialize)]
struct PendingItem {
    record_id: String,
    text: String,
    admission: Option<String>,
    new: bool,
    judgment: Option<(bool, bool)>,
}

/// An active item and every wording it had, as the Epochs that carried it show them.
struct Item {
    record: records::DerivedRecord,
    wordings: Vec<String>,
    /// The change that admitted its current wording, and when.
    admission: Option<String>,
    admitted_at: Option<DateTime<Utc>>,
}

/// A Main reply to measure.
struct Reply {
    rowid: i64,
    id: String,
    conversation_id: String,
    content: String,
    created_at: String,
}

impl Measurer<'_> {
    pub async fn run(&self) -> Result<()> {
        let mut failures = HashMap::new();
        self.retry_pending(&mut failures).await?;
        let items = self.items().await?;
        let through = runs::checkpoint(self.pool).await?.message_rowid;
        let mut after = runs::measured_rowid(self.pool).await?;
        if items.is_empty() {
            self.advance(through).await?;
            return Ok(());
        }
        let page = format!(
            "SELECT rowid, id, conversation_id, content, tool_calls, created_at FROM messages NOT INDEXED \
             WHERE role='assistant' AND rowid > ?1 AND rowid <= ?2 \
             AND {} ORDER BY rowid LIMIT ?3",
            messages_of()
        );
        // The oldest reply still waiting for the user; the checkpoint stays before it.
        let mut held: Option<i64> = None;
        while after < through {
            let rows = sqlx::query(&page)
                .bind(after)
                .bind(through)
                .bind(super::gather::HISTORY_PAGE_ROWS)
                .fetch_all(self.pool)
                .await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let tool_calls: Option<String> = row.try_get("tool_calls")?;
                let reply = Reply {
                    rowid: row.try_get("rowid")?,
                    id: row.try_get("id")?,
                    conversation_id: row.try_get("conversation_id")?,
                    content: row.try_get("content")?,
                    created_at: row.try_get("created_at")?,
                };
                after = reply.rowid;
                let settled = held.map_or(reply.rowid, |held| held - 1);
                if !ends_turn(&reply.content, tool_calls.as_deref())
                    || self.judged(&reply, &items).await?
                {
                    self.advance(settled).await?;
                    continue;
                }
                // A correction can only be found once the user's next message was read.
                if !self.followed(&reply, through).await? {
                    held.get_or_insert(reply.rowid);
                    continue;
                }
                self.measure(&reply, &items, settled, &mut failures).await?;
            }
        }
        self.verdicts().await?;
        Ok(())
    }

    /// Snapshot the original wording and admission so a later retry measures the same turn.
    async fn measure(
        &self,
        reply: &Reply,
        items: &[Item],
        settled: i64,
        failures: &mut HashMap<String, usize>,
    ) -> Result<()> {
        let reply_target = super::idle_gate::inbox_bot_id(&reply.conversation_id)
            .map(|bot| format!("agent:{bot}"))
            .unwrap_or_else(|| rushdino_agent::agent_manager::MAIN_BOT_SLUG.to_owned());
        let retrieved = retrieved_guidance(self.pool, reply).await?;
        if retrieved.is_empty() {
            return self.advance(settled).await;
        }
        let Some((request, request_time)) = self.request(reply).await? else {
            return self.advance(settled).await;
        };
        let reply_time = parse_time(&reply.created_at);
        let replied_at = reply_time.unwrap_or_else(Utc::now);
        let window = chrono::Duration::days(i64::from(self.settings.observation_window_days));
        let items = items
            .iter()
            .filter(|item| {
                applies_to_reply(
                    item.record.target.as_deref(),
                    &reply_target,
                    request_time,
                    reply_time,
                    item.admitted_at,
                ) && item
                    .wordings
                    .iter()
                    .any(|wording| retrieved.contains(&(item.record.id.clone(), wording.clone())))
            })
            .map(|item| PendingItem {
                record_id: item.record.id.clone(),
                text: item.record.text.clone(),
                admission: item.admission.clone(),
                new: item
                    .admitted_at
                    .is_some_and(|at| at <= replied_at && replied_at - at <= window),
                judgment: None,
            })
            .collect();
        let mut pending = PendingMeasurement {
            reply_id: reply.id.clone(),
            conversation_id: reply.conversation_id.clone(),
            reply: reply.content.clone(),
            request,
            items,
        };
        self.judge_pending(&mut pending, Some(settled), failures)
            .await
    }

    async fn retry_pending(&self, failures: &mut HashMap<String, usize>) -> Result<()> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT item_key,payload FROM dream_judge_retries WHERE stage='measure' AND last_dream != ?1 ORDER BY rowid LIMIT ?2",
        ).bind(self.dream_id).bind(RETRY_PAGE).fetch_all(self.pool).await?;
        for (key, payload) in rows {
            let mut pending = match serde_json::from_str::<PendingMeasurement>(&payload) {
                Ok(pending) if pending.reply_id == key => pending,
                _ => {
                    tracing::warn!(reply = %key, "discarding an invalid measurement retry");
                    sqlx::query(
                        "DELETE FROM dream_judge_retries WHERE stage='measure' AND item_key=?1",
                    )
                    .bind(&key)
                    .execute(self.pool)
                    .await?;
                    continue;
                }
            };
            self.judge_pending(&mut pending, None, failures).await?;
        }
        Ok(())
    }

    async fn judge_pending(
        &self,
        pending: &mut PendingMeasurement,
        settled: Option<i64>,
        failures: &mut HashMap<String, usize>,
    ) -> Result<()> {
        let mut attempted = false;
        let owner = super::idle_gate::inbox_bot_id(&pending.conversation_id)
            .unwrap_or(self.routes.main_id());
        let failures = failures.entry(owner.to_owned()).or_default();
        let route = self.routes.get(owner);
        if let Err(error) = &route {
            tracing::warn!(%error, "Guidance measurement route unavailable");
        }
        for item in &mut pending.items {
            if item.judgment.is_some() {
                continue;
            }
            if *failures >= MAX_FAILED_JUDGMENTS {
                break;
            }
            let Ok(route) = &route else {
                break;
            };
            attempted = true;
            match route
                .judge
                .guidance_use_chances(&item.text, &pending.request, &pending.reply)
                .await
            {
                Ok((opportunity, complied)) => {
                    let opportunity = opportunity >= JUDGED;
                    item.judgment = Some((opportunity, opportunity && complied >= JUDGED));
                }
                Err(error) => {
                    *failures += 1;
                    tracing::warn!(record = %item.record_id, %error, "Guidance measurement deferred")
                }
            }
        }
        if attempted && *failures >= MAX_FAILED_JUDGMENTS && pending.items.len() > 1 {
            pending.items.rotate_left(1);
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Gather judges a user message only when it directly follows the final reply.
        // Its retry is keyed by that message, and can still produce a correction.
        let follow_up_pending: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dream_judge_retries WHERE stage='gather' AND item_key = ( \
             SELECT next.id FROM messages reply JOIN messages next \
             ON next.conversation_id=reply.conversation_id AND next.rowid > reply.rowid \
             WHERE reply.id=?1 ORDER BY next.rowid LIMIT 1))",
        )
        .bind(&pending.reply_id)
        .fetch_one(&mut *tx)
        .await?;
        let complete = pending.items.iter().all(|item| item.judgment.is_some())
            && (!follow_up_pending || pending.items.is_empty());
        let correction: Option<String> = sqlx::query_scalar(
            "SELECT id FROM observations WHERE provenance='user' AND kind='correction' \
             AND json_extract(evidence_json,'$.messageId')=?1 ORDER BY sequence LIMIT 1",
        )
        .bind(&pending.reply_id)
        .fetch_optional(&mut *tx)
        .await?;
        let suspects: Vec<&str> = pending
            .items
            .iter()
            .filter(|item| item.new && item.judgment.is_some_and(|(_, complied)| complied))
            .map(|item| item.record_id.as_str())
            .collect();
        for item in &pending.items {
            let Some((opportunity, complied)) = item.judgment else {
                continue;
            };
            let corrected = correction.is_some() && complied;
            // Until judgments and follow-up evidence settle, attribution is provisional.
            let harm = complete && corrected && suspects == [item.record_id.as_str()];
            sqlx::query(&format!(
                "INSERT OR IGNORE INTO guidance_measurements ({COLUMNS}) \
                 VALUES (?1,?2,?3,?4,?5,?6,NULL,?7,?8,?9,?10,?11,?12,NULL,NULL,NULL,?13)"
            ))
            .bind(Uuid::new_v4().to_string())
            .bind(&item.record_id)
            .bind(self.dream_id)
            .bind(&item.admission)
            .bind(&pending.conversation_id)
            .bind(&pending.reply_id)
            .bind(&pending.request)
            .bind(opportunity)
            .bind(complied)
            .bind(harm)
            .bind(corrected && !harm)
            .bind(correction.as_ref().filter(|_| corrected))
            .bind(Utc::now().to_rfc3339())
            .execute(&mut *tx)
            .await?;
            if complete {
                sqlx::query(
                    "UPDATE guidance_measurements SET harm=?3, flagged=?4, correction_id=?5 \
                    WHERE record_id=?1 AND reply_message_id=?2 AND admission_id IS ?6",
                )
                .bind(&item.record_id)
                .bind(&pending.reply_id)
                .bind(harm)
                .bind(corrected && !harm)
                .bind(correction.as_ref().filter(|_| corrected))
                .bind(&item.admission)
                .execute(&mut *tx)
                .await?;
            }
        }
        if complete {
            sqlx::query("DELETE FROM dream_judge_retries WHERE stage='measure' AND item_key=?1")
                .bind(&pending.reply_id)
                .execute(&mut *tx)
                .await?;
        } else {
            let payload =
                serde_json::to_string(&*pending).map_err(|e| AppError::Agent(e.to_string()))?;
            // Reinsert at the tail so repeatedly failing replies cannot starve later ones.
            sqlx::query("DELETE FROM dream_judge_retries WHERE stage='measure' AND item_key=?1")
                .bind(&pending.reply_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO dream_judge_retries(stage,item_key,payload,last_dream) VALUES ('measure',?1,?2,?3)")
                .bind(&pending.reply_id).bind(payload).bind(self.dream_id).execute(&mut *tx).await?;
        }
        if let Some(settled) = settled {
            runs::advance_measured(&mut tx, settled).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Acts on each active item's measured effect: a harmful item is reverted, one with
    /// persistently low compliance retires, and while active Guidance is over its budget the
    /// items with the weakest evidence retire first. Each applies with undo.
    pub(super) async fn verdicts(&self) -> Result<()> {
        let pending: HashSet<String> = sqlx::query_scalar(
            "SELECT DISTINCT item.value ->> '$.record_id' FROM dream_judge_retries r, \
             json_each(CASE WHEN json_valid(r.payload) THEN r.payload END, '$.items') item \
             WHERE r.stage='measure' AND item.type='object' AND item.value ->> '$.record_id' IS NOT NULL",
        ).fetch_all(self.pool).await?.into_iter().collect();
        let effects = effects(self.pool, self.settings).await?;
        for item in records::active_guidance(self.pool).await? {
            if !pending.contains(&item.id)
                && effects.get(&item.id).map(|effect| effect.verdict.as_str()) == Some("harmful")
            {
                records::revert(self.pool, &item.id, &json!(effects[&item.id])).await?;
            }
        }
        let pending_edits = records::pending_edits(self.pool).await?;
        let mut active = Vec::new();
        for item in records::active_guidance(self.pool).await? {
            let retiring = records::edit_key("retire", vec![(item.id.clone(), Some(item.version))])
                .is_some_and(|key| pending_edits.contains(&key));
            if !retiring {
                active.push(item);
            }
        }
        let mut retires = Vec::new();
        active.retain(|item| {
            if pending.contains(&item.id) {
                return true;
            }
            let Some(effect) = effects
                .get(&item.id)
                .filter(|e| e.verdict == "low_compliance")
            else {
                return true;
            };
            let reason = format!(
                "low compliance: complied on {} of {} opportunities",
                effect.complied, effect.opportunities
            );
            retires.push((item.clone(), reason, json!(effect)));
            false
        });
        let mut by_target: std::collections::BTreeMap<String, Vec<records::DerivedRecord>> =
            std::collections::BTreeMap::new();
        for item in active {
            let key = item
                .target
                .as_deref()
                .unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG)
                .to_owned();
            by_target.entry(key).or_default().push(item);
        }
        for (_, mut group) in by_target {
            let mut used: usize = group.iter().map(|item| item.text.chars().count()).sum();
            group.sort_by(|a, b| {
                (a.evidence.len(), &a.created_at, &a.id).cmp(&(
                    b.evidence.len(),
                    &b.created_at,
                    &b.id,
                ))
            });
            for item in group {
                if used <= self.settings.guidance_budget_chars {
                    break;
                }
                // Do not retire a stronger item in place of an unresolved weaker one.
                if pending.contains(&item.id) {
                    break;
                }
                used -= item.text.chars().count();
                let reason = format!(
                    "Guidance is over its budget of {} characters; this item has the weakest \
                     evidence ({} Observations)",
                    self.settings.guidance_budget_chars,
                    item.evidence.len()
                );
                let effect = json!(effects.get(&item.id));
                retires.push((item, reason, effect));
            }
        }
        for (item, reason, effect) in retires {
            self.retire(&item, reason, effect).await?;
        }
        for (record_id, effect) in &effects {
            if !pending.contains(record_id)
                && matches!(effect.verdict.as_str(), "measured" | "low_compliance")
            {
                super::sim::update_observed_for_record(
                    self.pool,
                    record_id,
                    &json!(effect).to_string(),
                    None,
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Writes and applies a measured retire of `item`, with undo. A retire of it the operator
    /// undid is not written again.
    async fn retire(
        &self,
        item: &records::DerivedRecord,
        reason: String,
        effect: serde_json::Value,
    ) -> Result<()> {
        if records::turned_down_edit(self.pool, "retire", std::slice::from_ref(&item.id))
            .await?
            .is_some()
        {
            return Ok(());
        }
        let mut change = records::DreamChange::new(self.dream_id, "retire", "proposed");
        change.record_id = Some(item.id.clone());
        change.base_version = Some(item.version);
        change.reason = Some(reason);
        change.detail = json!({"measured": effect});
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        records::insert_applied(&mut tx, &change).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The scope's active Guidance with every wording it had.
    async fn items(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for record in records::active_guidance(self.pool).await? {
            let mut wordings: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT text FROM derived_record_versions WHERE record_id=?1",
            )
            .bind(&record.id)
            .fetch_all(self.pool)
            .await?;
            if !wordings.contains(&record.text) {
                wordings.push(record.text.clone());
            }
            let (admission, admitted_at) = records::admission(self.pool, &record.id).await?.unzip();
            items.push(Item {
                record,
                wordings,
                admission,
                admitted_at,
            });
        }
        Ok(items)
    }

    /// Whether an earlier dream already judged `reply` for any of `items`.
    async fn judged(&self, reply: &Reply, items: &[Item]) -> Result<bool> {
        let ids: Vec<&str> = items.iter().map(|item| item.record.id.as_str()).collect();
        let judged: Option<i64> = sqlx::query_scalar(
            "SELECT 1 WHERE EXISTS (SELECT 1 FROM guidance_measurements \
             WHERE record_id IN (SELECT value FROM json_each(?1)) AND reply_message_id=?2) \
             OR EXISTS (SELECT 1 FROM dream_judge_retries WHERE stage='measure' AND item_key=?2)",
        )
        .bind(json!(ids).to_string())
        .bind(&reply.id)
        .fetch_optional(self.pool)
        .await?;
        Ok(judged.is_some())
    }

    /// Whether the user wrote again in `reply`'s conversation by `through`.
    async fn followed(&self, reply: &Reply, through: i64) -> Result<bool> {
        let next: Option<i64> = sqlx::query_scalar(
            "SELECT rowid FROM messages WHERE conversation_id=?1 AND role='user' \
             AND rowid > ?2 AND rowid <= ?3 LIMIT 1",
        )
        .bind(&reply.conversation_id)
        .bind(reply.rowid)
        .bind(through)
        .fetch_optional(self.pool)
        .await?;
        Ok(next.is_some())
    }

    /// The user's own words in the request `reply` answers.
    async fn request(&self, reply: &Reply) -> Result<Option<(String, Option<DateTime<Utc>>)>> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT content, created_at FROM messages WHERE conversation_id=?1 AND role='user' \
             AND rowid < ?2 ORDER BY rowid DESC LIMIT 1",
        )
        .bind(&reply.conversation_id)
        .bind(reply.rowid)
        .fetch_optional(self.pool)
        .await?;
        Ok(row.and_then(|(content, at)| {
            let own = user_speaker(&content).own.trim().to_owned();
            (!own.is_empty()).then(|| (own, parse_time(&at)))
        }))
    }

    async fn advance(&self, rowid: i64) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        runs::advance_measured(&mut tx, rowid).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Only count guidance returned by a verified memory search in this request.
/// Missing or compacted tool history provides no evidence of retrieval.
async fn retrieved_guidance(pool: &SqlitePool, reply: &Reply) -> Result<HashSet<(String, String)>> {
    let rows = sqlx::query(
        "SELECT role, id, content, tool_calls FROM messages WHERE conversation_id=?1 \
         AND rowid > COALESCE((SELECT MAX(rowid) FROM messages WHERE conversation_id=?1 \
         AND role='user' AND rowid < ?2), ?2) AND rowid < ?2 ORDER BY rowid",
    )
    .bind(&reply.conversation_id)
    .bind(reply.rowid)
    .fetch_all(pool)
    .await?;
    let mut calls = HashSet::new();
    let mut retrieved = HashSet::new();
    for row in rows {
        let role: String = row.try_get("role")?;
        if role == "assistant" {
            let raw: Option<String> = row.try_get("tool_calls")?;
            if let Some(parsed) = raw.and_then(|raw| {
                serde_json::from_str::<Vec<rushdino_common::models::ToolCall>>(&raw).ok()
            }) {
                for call in parsed {
                    if call.name == "memory"
                        && call.arguments.get("action").and_then(|v| v.as_str())
                            == Some("search_memory")
                    {
                        calls.insert(call.id);
                    }
                }
            }
        } else if role == "tool" {
            let id: String = row.try_get("id")?;
            if !calls.remove(&id) {
                continue;
            }
            let content: String = row.try_get("content")?;
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(items) = value.get("guidance").and_then(|v| v.as_array()) {
                    for item in items {
                        if item.get("kind").and_then(|v| v.as_str()) != Some("guidance") {
                            continue;
                        }
                        if let (Some(id), Some(text)) = (
                            item.get("id").and_then(|v| v.as_str()),
                            item.get("text").and_then(|v| v.as_str()),
                        ) {
                            retrieved.insert((id.to_owned(), text.to_owned()));
                        }
                    }
                }
            }
        }
    }
    Ok(retrieved)
}

// Team guidance only applies to a turn that started after this wording was admitted.
fn applies_to_reply(
    target: Option<&str>,
    reply_target: &str,
    request: Option<DateTime<Utc>>,
    reply: Option<DateTime<Utc>>,
    admitted: Option<DateTime<Utc>>,
) -> bool {
    target == Some(reply_target)
        || (target == Some("team")
            && request
                .zip(reply)
                .zip(admitted)
                .is_some_and(|((request, reply), admitted)| {
                    request >= admitted && reply >= admitted
                }))
}

fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

#[cfg(test)]
mod team_measurement_tests {
    use super::{applies_to_reply, parse_time};

    #[test]
    fn shared_rule_requires_admission_before_the_peer_turn() {
        let before = parse_time("2026-12-10T10:00:00Z");
        let admitted = parse_time("2026-12-10T10:01:00Z");
        let after = parse_time("2026-12-10T10:02:00Z");
        assert!(!applies_to_reply(
            Some("team"),
            "agent:writer",
            before,
            after,
            admitted
        ));
        assert!(!applies_to_reply(
            Some("team"),
            "agent:writer",
            after,
            after,
            None
        ));
        assert!(applies_to_reply(
            Some("team"),
            "agent:writer",
            after,
            after,
            admitted
        ));
        assert!(!applies_to_reply(
            Some("agent:reviewer"),
            "agent:writer",
            after,
            after,
            admitted
        ));
    }
}

#[cfg(test)]
mod retrieval_tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn counts_only_matching_memory_search_results_in_current_turn() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('test','test','desktop','now','now')").execute(&pool).await.unwrap();
        let calls = json!([
            {"id":"good","name":"memory","arguments":{"action":"search_memory","query":"cite"}},
            {"id":"wrong","name":"bash","arguments":{"action":"search_memory"}},
            {"id":"other-action","name":"memory","arguments":{"action":"search_history"}}
        ])
        .to_string();
        let result =
            json!({"guidance":[{"id":"g1","kind":"guidance","text":"Cite sources"}]}).to_string();
        for (id, role, content, tool_calls) in [
            ("old-user", "user", "old", None),
            ("old-result", "tool", result.as_str(), None),
            ("user", "user", "new", None),
            ("assistant-call", "assistant", "", Some(calls.as_str())),
            ("wrong", "tool", result.as_str(), None),
            ("other-action", "tool", result.as_str(), None),
            ("good", "tool", result.as_str(), None),
            ("reply", "assistant", "done", None),
        ] {
            sqlx::query("INSERT INTO messages(id,conversation_id,role,content,tool_calls,created_at) VALUES (?1,'test',?2,?3,?4,'now')")
                .bind(id).bind(role).bind(content).bind(tool_calls).execute(&pool).await.unwrap();
        }
        let rowid: i64 = sqlx::query_scalar("SELECT rowid FROM messages WHERE id='reply'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let reply = Reply {
            rowid,
            id: "reply".into(),
            conversation_id: "test".into(),
            content: "done".into(),
            created_at: "now".into(),
        };
        assert_eq!(
            retrieved_guidance(&pool, &reply).await.unwrap(),
            HashSet::from([("g1".into(), "Cite sources".into())])
        );
        sqlx::query("DELETE FROM messages WHERE id='good'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(retrieved_guidance(&pool, &reply).await.unwrap().is_empty());
    }
}
