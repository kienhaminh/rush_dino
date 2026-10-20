//! Measurement (ADR 0035): one user's volume is too low for before/after comparison, so each
//! dream judges, with Jev, every Main turn whose Epoch carried an active Guidance item: whether
//! its condition applied (an opportunity) and whether the reply took its action (complied). A
//! user correction of that reply found in the day's log is harm, counted against an item only
//! when it was the sole newly admitted item that complied on the turn; otherwise the turn is
//! flagged for review. An item harmed on enough complied opportunities is reverted; one with
//! persistently low compliance, or the weakest while Guidance is over budget, retires; a Project
//! dream measures nothing but holds its Project's Guidance to the budget. Each turn's judgments
//! commit with the measured checkpoint past it, so a deferred dream resumes there.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rushdino_common::{config::DreamingConfig, jev::JevClient, AppError, Result};
use serde::Serialize;
use serde_json::json;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use super::{
    checks,
    gather::{ends_turn, user_speaker},
    records, runs, DreamScope, GLOBAL_CONVERSATIONS,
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

/// The measured effect of each Guidance item of `scope`, by record id.
pub async fn effects(
    pool: &SqlitePool,
    scope: &DreamScope,
    settings: &DreamingConfig,
) -> Result<HashMap<String, Effect>> {
    let rows = sqlx::query(&format!(
        "SELECT r.id, COALESCE(SUM(m.opportunity),0) AS opportunities, \
             COALESCE(SUM(m.opportunity AND m.complied),0) AS complied, \
             COALESCE(SUM(m.harm),0) AS harmed, COALESCE(SUM(m.flagged),0) AS flagged \
             FROM derived_records r LEFT JOIN guidance_measurements m ON m.record_id=r.id \
             AND m.admission_id IS COALESCE(({}),({})) \
             WHERE r.scope=?1 AND r.kind='guidance' GROUP BY r.id",
        records::ADMISSION.replace("?1", "r.id"),
        records::LAST_ADMISSION.replace("?1", "r.id")
    ))
    .bind(scope.as_str())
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

/// How Jev's judgments of `scope`'s Guidance agree with the hand-labeled sample.
pub async fn calibration(pool: &SqlitePool, scope: &DreamScope) -> Result<Calibration> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS labeled, \
         AVG(m.opportunity = m.labeled_opportunity) AS opportunity, \
         AVG(m.complied = m.labeled_complied) AS compliance \
         FROM guidance_measurements m JOIN derived_records r ON r.id=m.record_id \
         WHERE r.scope=?1 AND m.labeled_at IS NOT NULL",
    )
    .bind(scope.as_str())
    .fetch_one(pool)
    .await?;
    Ok(Calibration {
        labeled: row.try_get("labeled")?,
        opportunity_agreement: row.try_get("opportunity")?,
        compliance_agreement: row.try_get("compliance")?,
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
    pub scope: &'a DreamScope,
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
        // Measurement reads Main's global replies and Epochs; Project Guidance is not measured,
        // only held to its budget.
        if self.scope.project().is_some() {
            self.verdicts().await?;
            return Ok(Measured::Done);
        }
        let items = self.items().await?;
        let through = runs::checkpoint(self.pool, self.scope).await?.message_rowid;
        let from = runs::measured_rowid(self.pool, self.scope).await?;
        if items.is_empty() {
            self.advance(through).await?;
            return Ok(Measured::Done);
        }
        let rows = sqlx::query(&format!(
            "SELECT rowid, id, conversation_id, content, tool_calls, created_at FROM messages \
             WHERE role='assistant' AND rowid > ?1 AND rowid <= ?2 \
             AND conversation_id IN ({GLOBAL_CONVERSATIONS}) ORDER BY rowid"
        ))
        .bind(from)
        .bind(through)
        .fetch_all(self.pool)
        .await?;
        // The oldest reply still waiting for the user; the checkpoint stays before it.
        let mut held: Option<i64> = None;
        for row in rows {
            let tool_calls: Option<String> = row.try_get("tool_calls")?;
            let reply = Reply {
                rowid: row.try_get("rowid")?,
                id: row.try_get("id")?,
                conversation_id: row.try_get("conversation_id")?,
                content: row.try_get("content")?,
                created_at: row.try_get("created_at")?,
            };
            let settled = held.map_or(reply.rowid, |held| reply.rowid.min(held - 1));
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
        self.verdicts().await?;
        Ok(Measured::Done)
    }

    /// Judges `reply` for every item its Epoch carried and commits the judgments with the
    /// checkpoint moved to `settled`; `Some` says why Jev could not judge.
    async fn measure(&self, reply: &Reply, items: &[Item], settled: i64) -> Result<Option<String>> {
        let (epoch, layer) = self.epoch_at(reply).await?;
        let present: Vec<&Item> = items
            .iter()
            .filter(|item| {
                item.wordings.iter().any(|wording| {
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
            "SELECT id FROM observations WHERE provenance='user' \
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
        runs::advance_measured(&mut tx, self.scope, settled).await?;
        tx.commit().await?;
        Ok(None)
    }

    /// Acts on each active item's measured effect: a harmful item is reverted, one with
    /// persistently low compliance retires, and while active Guidance is over its budget the
    /// items with the weakest evidence retire first. Retires pass the approval gate.
    async fn verdicts(&self) -> Result<()> {
        let effects = effects(self.pool, self.scope, self.settings).await?;
        for item in records::active_guidance(self.pool, self.scope).await? {
            if effects.get(&item.id).map(|effect| effect.verdict.as_str()) == Some("harmful") {
                records::revert(self.pool, &item.id, &json!(effects[&item.id])).await?;
            }
        }
        let pending = records::pending_edits(self.pool, self.scope).await?;
        let mut active = Vec::new();
        for item in records::active_guidance(self.pool, self.scope).await? {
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
        let mut used: usize = active.iter().map(|item| item.text.chars().count()).sum();
        active.sort_by(|a, b| {
            (a.evidence.len(), &a.created_at, &a.id).cmp(&(b.evidence.len(), &b.created_at, &b.id))
        });
        for item in active {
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
        for (item, reason, effect) in retires {
            self.retire(&item, reason, effect).await?;
        }
        Ok(())
    }

    /// Writes a measured retire of `item`: applied with undo when the gate lets it through,
    /// else proposed. A retire of it the operator turned down is not proposed again.
    async fn retire(
        &self,
        item: &records::DerivedRecord,
        reason: String,
        effect: serde_json::Value,
    ) -> Result<()> {
        if records::turned_down_edit(
            self.pool,
            self.scope,
            "retire",
            std::slice::from_ref(&item.id),
        )
        .await?
        .is_some()
        {
            return Ok(());
        }
        let mut change = records::DreamChange::new(self.dream_id, self.scope, "retire", "proposed");
        change.record_id = Some(item.id.clone());
        change.base_version = Some(item.version);
        change.reason = Some(reason);
        change.detail = json!({"measured": effect});
        change.gated(checks::waits_for_approval(&checks::Reach {
            kind: &item.kind,
            target: item.target.as_deref(),
            claim_scope: &item.claim_scope,
            text: &item.text,
            stated: false,
        }));
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        records::insert_gated(&mut tx, &change, self.dream_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The scope's active Guidance with every wording it had.
    async fn items(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for record in records::active_guidance(self.pool, self.scope).await? {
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

    /// The Epoch `reply`'s conversation was bound to when it was written, and its Guidance.
    async fn epoch_at(&self, reply: &Reply) -> Result<(Option<String>, String)> {
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT e.id, json_extract(e.layers_json,'$.guidance') FROM conversation_epoch_history h \
             JOIN prompt_epochs e ON e.id=h.epoch_id \
             WHERE h.conversation_id=?1 AND h.bound_at <= ?2 \
             ORDER BY h.bound_at DESC, h.rowid DESC LIMIT 1",
        )
        .bind(&reply.conversation_id)
        .bind(&reply.created_at)
        .fetch_optional(self.pool)
        .await?;
        Ok(match row {
            Some((id, guidance)) => (Some(id), guidance.unwrap_or_default()),
            None => (None, String::new()),
        })
    }

    async fn advance(&self, rowid: i64) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        runs::advance_measured(&mut tx, self.scope, rowid).await?;
        tx.commit().await?;
        Ok(())
    }
}

fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}
