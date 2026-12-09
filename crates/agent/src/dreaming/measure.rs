//! Measurement (ADR 0035): one user's volume is too low for before/after comparison, so each
//! dream judges, with Jev, every Main turn whose Epoch carried an active Guidance item: whether
//! its condition applied (an opportunity) and whether the reply took its action (complied). A
//! user correction of that reply found in the day's log is harm, counted against an item only
//! when it was the sole newly admitted item that complied on the turn; otherwise the turn is
//! flagged for review. An item harmed on enough complied opportunities is reverted; one with
//! persistently low compliance, or the weakest while Guidance is over budget, retires. Each
//! turn's judgments commit with the measured checkpoint past it, so a deferred dream resumes there.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rushdino_common::{config::DreamingConfig, AppError, Result};
use serde::Serialize;
use serde_json::json;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use crate::jev::JevClient;

use super::{
    gather::{ends_turn, user_speaker},
    messages_of, records, runs,
};

/// Jev's chance at or above which a judgment holds.
const JUDGED: f64 = 0.5;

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

/// How Jev's judgments compare with the operator's hand labels.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Calibration {
    pub labeled: i64,
    /// Share of labeled turns where Jev's opportunity judgment matches the label.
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

/// How Jev's judgments of Guidance agree with the hand-labeled sample.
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

pub(crate) enum Measured {
    Done,
    /// Jev could not judge a turn; the measured checkpoint stays before it.
    Deferred(String),
}

pub(crate) struct Measurer<'a> {
    pub pool: &'a SqlitePool,
    pub jev: Option<&'a JevClient>,
    pub dream_id: &'a str,
    pub settings: &'a DreamingConfig,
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
    pub async fn run(&self) -> Result<Measured> {
        let items = self.items().await?;
        let through = runs::checkpoint(self.pool).await?.message_rowid;
        let mut after = runs::measured_rowid(self.pool).await?;
        if items.is_empty() {
            self.advance(through).await?;
            return Ok(Measured::Done);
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
                if let Some(reason) = self.measure(&reply, &items, settled).await? {
                    return Ok(Measured::Deferred(reason));
                }
            }
        }
        self.verdicts().await?;
        Ok(Measured::Done)
    }

    /// Judges `reply` for every active item and commits the judgments with the
    /// checkpoint moved to `settled`; `Some` says why Jev could not judge.
    async fn measure(&self, reply: &Reply, items: &[Item], settled: i64) -> Result<Option<String>> {
        let (reply_target, layer) =
            if let Some(bot_id) = super::idle_gate::inbox_bot_id(&reply.conversation_id) {
                (
                    format!("agent:{bot_id}"),
                    super::records::agent_guidance_section(self.pool, bot_id, false).await?,
                )
            } else {
                (
                    crate::agent_manager::MAIN_BOT_ID.to_owned(),
                    super::records::global_guidance_section(
                        self.pool,
                        crate::agent_manager::MAIN_BOT_ID,
                    )
                    .await?,
                )
            };
        let epoch: Option<String> = None;
        let present: Vec<&Item> = items
            .iter()
            .filter(|item| {
                item.record.target.as_deref() == Some(reply_target.as_str())
                    && item.wordings.iter().any(|wording| {
                        let line = format!("- {wording}");
                        layer.lines().any(|shown| shown.trim() == line)
                    })
            })
            .collect();
        let request = self.request(reply).await?;
        let (Some(request), false) = (request, present.is_empty()) else {
            self.advance(settled).await?;
            return Ok(None);
        };
        let Some(jev) = self.jev else {
            return Ok(Some(
                "no evaluator is configured to measure Guidance".to_owned(),
            ));
        };
        let replied_at = parse_time(&reply.created_at).unwrap_or_else(Utc::now);
        let window = chrono::Duration::days(i64::from(self.settings.observation_window_days));
        let mut judged = Vec::new();
        for item in present {
            let (opportunity, complied) = match jev
                .guidance_use_chances(&item.record.text, &request, &reply.content)
                .await
            {
                Ok((opportunity, complied)) => (opportunity >= JUDGED, complied >= JUDGED),
                Err(error) => return Ok(Some(format!("evaluation is unavailable: {error}"))),
            };
            let new = item
                .admitted_at
                .is_some_and(|at| at <= replied_at && replied_at - at <= window);
            judged.push((item, opportunity, opportunity && complied, new));
        }
        let correction: Option<String> = sqlx::query_scalar(
            "SELECT id FROM observations WHERE provenance='user' AND kind='correction' \
             AND json_extract(evidence_json,'$.messageId')=?1 ORDER BY sequence LIMIT 1",
        )
        .bind(&reply.id)
        .fetch_optional(self.pool)
        .await?;
        let suspects: Vec<&str> = judged
            .iter()
            .filter(|(_, _, complied, new)| *complied && *new)
            .map(|(item, ..)| item.record.id.as_str())
            .collect();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (item, opportunity, complied, _) in &judged {
            let corrected = correction.is_some() && *complied;
            let harm = corrected && suspects == [item.record.id.as_str()];
            sqlx::query(&format!(
                "INSERT OR IGNORE INTO guidance_measurements ({COLUMNS}) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,NULL,NULL,NULL,?14)"
            ))
            .bind(Uuid::new_v4().to_string())
            .bind(&item.record.id)
            .bind(self.dream_id)
            .bind(&item.admission)
            .bind(&reply.conversation_id)
            .bind(&reply.id)
            .bind(&epoch)
            .bind(&request)
            .bind(opportunity)
            .bind(complied)
            .bind(harm)
            .bind(corrected && !harm)
            .bind(correction.as_ref().filter(|_| corrected))
            .bind(Utc::now().to_rfc3339())
            .execute(&mut *tx)
            .await?;
        }
        runs::advance_measured(&mut tx, settled).await?;
        tx.commit().await?;
        Ok(None)
    }

    /// Acts on each active item's measured effect: a harmful item is reverted, one with
    /// persistently low compliance retires, and while active Guidance is over its budget the
    /// items with the weakest evidence retire first. Each applies with undo.
    pub(super) async fn verdicts(&self) -> Result<()> {
        let effects = effects(self.pool, self.settings).await?;
        for item in records::active_guidance(self.pool).await? {
            if effects.get(&item.id).map(|effect| effect.verdict.as_str()) == Some("harmful") {
                records::revert(self.pool, &item.id, &json!(effects[&item.id])).await?;
            }
        }
        let pending = records::pending_edits(self.pool).await?;
        let mut active = Vec::new();
        for item in records::active_guidance(self.pool).await? {
            let retiring = records::edit_key("retire", vec![(item.id.clone(), Some(item.version))])
                .is_some_and(|key| pending.contains(&key));
            if !retiring {
                active.push(item);
            }
        }
        let mut retires = Vec::new();
        active.retain(|item| {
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
                .unwrap_or(crate::agent_manager::MAIN_BOT_ID)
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
            if matches!(effect.verdict.as_str(), "measured" | "low_compliance") {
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
            "SELECT 1 FROM guidance_measurements \
             WHERE record_id IN (SELECT value FROM json_each(?1)) AND reply_message_id=?2 LIMIT 1",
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
    async fn request(&self, reply: &Reply) -> Result<Option<String>> {
        let content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM messages WHERE conversation_id=?1 AND role='user' \
             AND rowid < ?2 ORDER BY rowid DESC LIMIT 1",
        )
        .bind(&reply.conversation_id)
        .bind(reply.rowid)
        .fetch_optional(self.pool)
        .await?;
        Ok(content
            .map(|content| user_speaker(&content).own.trim().to_owned())
            .filter(|own| !own.is_empty()))
    }

    async fn advance(&self, rowid: i64) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        runs::advance_measured(&mut tx, rowid).await?;
        tx.commit().await?;
        Ok(())
    }
}

fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}
