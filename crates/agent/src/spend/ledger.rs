use std::sync::{Arc, RwLock};

use chrono::{Duration, Local, NaiveTime, SecondsFormat, TimeZone, Utc};
use rushdino_common::{config::LimitsConfig, Result};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use crate::safety::KillSwitch;

use super::{Decision, Origin, Settlement, SpendRequest};

/// USD cost of `(provider, model, prompt_tokens, completion_tokens)`; 0 when unpriced.
pub type Pricer = fn(&str, &str, u64, u64) -> f64;

pub struct SpendLedger {
    pool: SqlitePool,
    limits: RwLock<LimitsConfig>,
    price: Pricer,
    kill_switch: Option<Arc<KillSwitch>>,
}

struct Totals {
    spent: i64,
    held: i64,
    settled: i64,
    pending: i64,
    released: i64,
    prompt_tokens: i64,
    completion_tokens: i64,
}

impl Totals {
    fn used(&self) -> i64 {
        self.spent.saturating_add(self.held)
    }
}

const TOTALS: &str = "SELECT \
    COALESCE(SUM(CASE WHEN status='completed' AND actual_cost_micro_usd IS NOT NULL THEN actual_cost_micro_usd ELSE 0 END),0) AS spent, \
    COALESCE(SUM(CASE WHEN status='released' OR (status='completed' AND actual_cost_micro_usd IS NOT NULL) THEN 0 ELSE estimated_cost_micro_usd END),0) AS held, \
    COALESCE(SUM(status='completed' AND actual_cost_micro_usd IS NOT NULL),0) AS settled, \
    COALESCE(SUM(status IN ('reserved','unknown') OR (status='completed' AND actual_cost_micro_usd IS NULL)),0) AS pending, \
    COALESCE(SUM(status='released'),0) AS released, \
    COALESCE(SUM(prompt_tokens),0) AS prompt_tokens, \
    COALESCE(SUM(completion_tokens),0) AS completion_tokens \
    FROM spend_ledger WHERE day = ?";

impl SpendLedger {
    pub fn new(pool: SqlitePool, limits: LimitsConfig, price: Pricer) -> Self {
        Self {
            pool,
            limits: RwLock::new(limits),
            price,
            kill_switch: None,
        }
    }

    pub fn with_kill_switch(mut self, kill_switch: Arc<KillSwitch>) -> Self {
        self.kill_switch = Some(kill_switch);
        self
    }

    pub(super) fn kill_switch(&self) -> Option<&Arc<KillSwitch>> {
        self.kill_switch.as_ref()
    }

    pub fn set_limits(&self, limits: LimitsConfig) {
        *self.limits.write().unwrap_or_else(|e| e.into_inner()) = limits;
    }

    fn cap_micro(&self) -> Option<i64> {
        self.limits
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .daily_usd_global
            .filter(|cap| cap.is_finite() && *cap >= 0.0)
            .map(to_micros)
    }

    fn cost_micro(&self, provider: &str, model: &str, prompt: u64, completion: u64) -> i64 {
        to_micros((self.price)(provider, model, prompt, completion))
    }

    /// Decision for a call from `origin` without reserving; for dispatchers that
    /// skip work before it starts.
    pub async fn check(&self, origin: Origin) -> Result<Decision> {
        let mut tx = self.pool.begin().await?;
        let totals = totals(&mut tx).await?;
        tx.commit().await?;
        Ok(self.decide(origin, &totals))
    }

    fn decide(&self, origin: Origin, totals: &Totals) -> Decision {
        match self.cap_micro() {
            Some(cap) if totals.used() >= cap => {
                if origin == Origin::Interactive {
                    Decision::Warn
                } else {
                    Decision::Deny
                }
            }
            _ => Decision::Allow,
        }
    }

    pub async fn reserve(&self, request: &SpendRequest) -> Result<Decision> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let decision = self.reserve_tx(&mut tx, request).await?;
        tx.commit().await?;
        Ok(decision)
    }

    /// Reads the day's totals and writes the reservation in the caller's
    /// transaction. `Deny` writes nothing.
    pub async fn reserve_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        request: &SpendRequest,
    ) -> Result<Decision> {
        let totals = totals(tx).await?;
        let decision = self.decide(request.origin, &totals);
        if decision == Decision::Deny {
            return Ok(decision);
        }
        let estimate = self.cost_micro(
            &request.provider,
            &request.model,
            request.prompt_tokens,
            request.completion_tokens,
        );
        sqlx::query(
            "INSERT INTO spend_ledger (reservation_id, day, origin, source_id, provider, model, decision, \
             estimated_tokens, estimated_cost_micro_usd, status, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'reserved', ?)",
        )
        .bind(&request.reservation_id)
        .bind(today())
        .bind(request.origin.as_str())
        .bind(&request.source_id)
        .bind(&request.provider)
        .bind(&request.model)
        .bind(if decision == Decision::Warn { "warn" } else { "allow" })
        .bind(to_i64(request.prompt_tokens.saturating_add(request.completion_tokens)))
        .bind(estimate)
        .bind(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true))
        .execute(&mut **tx)
        .await?;
        Ok(decision)
    }

    pub async fn settle(&self, reservation_id: &str, settlement: Settlement) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        self.settle_tx(&mut tx, reservation_id, settlement).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Only `reserved`/`unknown` rows move; a settled row is final.
    pub async fn settle_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        reservation_id: &str,
        settlement: Settlement,
    ) -> Result<()> {
        let Some(row) = sqlx::query(
            "SELECT provider, model FROM spend_ledger \
             WHERE reservation_id = ? AND status IN ('reserved','unknown')",
        )
        .bind(reservation_id)
        .fetch_optional(&mut **tx)
        .await?
        else {
            return Ok(());
        };
        let (status, usage, cost) = match settlement {
            Settlement::Unknown => ("unknown", None, None),
            Settlement::NoLaunch => ("released", Some((0, 0)), Some(0)),
            Settlement::Finished { usage: None } => ("completed", None, None),
            Settlement::Finished {
                usage: Some((prompt, completion)),
            } => {
                let provider: String = row.try_get("provider")?;
                let model: String = row.try_get("model")?;
                (
                    "completed",
                    Some((prompt, completion)),
                    Some(self.cost_micro(&provider, &model, prompt, completion)),
                )
            }
        };
        sqlx::query(
            "UPDATE spend_ledger SET status = ?, prompt_tokens = ?, completion_tokens = ?, \
             actual_cost_micro_usd = ?, settled_at = ? WHERE reservation_id = ?",
        )
        .bind(status)
        .bind(usage.map(|(prompt, _)| to_i64(prompt)))
        .bind(usage.map(|(_, completion)| to_i64(completion)))
        .bind(cost)
        .bind(
            (status != "unknown").then(|| Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)),
        )
        .bind(reservation_id)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Payload of `GET /api/limits/today`, computed from the same totals the
    /// cap check reads.
    pub async fn today_summary(&self) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let totals = totals(&mut tx).await?;
        tx.commit().await?;
        let cap = self.cap_micro();
        let used = totals.used();
        let now = Local::now();
        let midnight = now
            .date_naive()
            .succ_opt()
            .map(|day| day.and_time(NaiveTime::MIN))
            .and_then(|next| Local.from_local_datetime(&next).earliest())
            .unwrap_or_else(|| now + Duration::days(1));
        Ok(json!({
            "day": today(),
            "resetsAt": midnight.to_rfc3339_opts(SecondsFormat::Secs, false),
            "spentUsd": to_usd(totals.spent),
            "heldUsd": to_usd(totals.held),
            "usedUsd": to_usd(used),
            "calls": {"settled": totals.settled, "held": totals.pending, "released": totals.released},
            "tokens": {"prompt": totals.prompt_tokens, "completion": totals.completion_tokens},
            "caps": [{
                "scope": "global",
                "capUsd": cap.map(to_usd),
                "usedUsd": to_usd(used),
                "remainingUsd": cap.map(|cap| to_usd((cap - used).max(0))),
                "exceeded": cap.is_some_and(|cap| used >= cap),
            }],
        }))
    }
}

async fn totals(tx: &mut Transaction<'_, Sqlite>) -> Result<Totals> {
    let row = sqlx::query(TOTALS)
        .bind(today())
        .fetch_one(&mut **tx)
        .await?;
    Ok(Totals {
        spent: row.try_get("spent")?,
        held: row.try_get("held")?,
        settled: row.try_get("settled")?,
        pending: row.try_get("pending")?,
        released: row.try_get("released")?,
        prompt_tokens: row.try_get("prompt_tokens")?,
        completion_tokens: row.try_get("completion_tokens")?,
    })
}

fn today() -> String {
    Local::now().date_naive().to_string()
}

fn to_micros(usd: f64) -> i64 {
    if usd.is_finite() && usd > 0.0 {
        (usd * 1_000_000.0).round().min(i64::MAX as f64) as i64
    } else {
        0
    }
}

fn to_usd(micros: i64) -> f64 {
    micros as f64 / 1_000_000.0
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
