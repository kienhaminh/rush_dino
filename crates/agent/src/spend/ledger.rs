use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use chrono::{Duration, Local, NaiveTime, SecondsFormat, TimeZone};
use rushdino_common::time::now_rfc3339_millis;
use rushdino_common::{
    config::{ExperimentsConfig, LimitsConfig},
    Result,
};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};

use crate::safety::KillSwitch;

use super::{Decision, Metering, Origin, Settlement, SpendRequest};

/// USD cost of `(provider, model, prompt_tokens, completion_tokens)`; `None` when unpriced.
pub type Pricer = fn(&str, &str, u64, u64) -> Option<f64>;

pub struct SpendLedger {
    pool: SqlitePool,
    limits: RwLock<LimitsConfig>,
    experiment: RwLock<Caps>,
    price: Pricer,
    kill_switch: Arc<KillSwitch>,
}

#[derive(Default)]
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

    fn from_row(row: &SqliteRow) -> Result<Self> {
        Ok(Self {
            spent: row.try_get("spent")?,
            held: row.try_get("held")?,
            settled: row.try_get("settled")?,
            pending: row.try_get("pending")?,
            released: row.try_get("released")?,
            prompt_tokens: row.try_get("prompt_tokens")?,
            completion_tokens: row.try_get("completion_tokens")?,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Caps {
    usd: Option<i64>,
}

impl Caps {
    fn usd_exceeded(&self, totals: &Totals) -> bool {
        self.usd.is_some_and(|cap| totals.used() >= cap)
    }

    fn exceeded(&self, metering: Metering, totals: &Totals) -> bool {
        metering == Metering::Usd && self.usd_exceeded(totals)
    }
}

const TOTALS: &str = "\
    COALESCE(SUM(CASE WHEN status='completed' AND actual_cost_micro_usd IS NOT NULL THEN actual_cost_micro_usd ELSE 0 END),0) AS spent, \
    COALESCE(SUM(CASE WHEN status='released' OR (status='completed' AND actual_cost_micro_usd IS NOT NULL) THEN 0 ELSE estimated_cost_micro_usd END),0) AS held, \
    COALESCE(SUM(status='completed' AND actual_cost_micro_usd IS NOT NULL),0) AS settled, \
    COALESCE(SUM(status IN ('reserved','unknown') OR (status='completed' AND actual_cost_micro_usd IS NULL)),0) AS pending, \
    COALESCE(SUM(status='released'),0) AS released, \
    COALESCE(SUM(prompt_tokens),0) AS prompt_tokens, \
    COALESCE(SUM(completion_tokens),0) AS completion_tokens";

impl SpendLedger {
    pub fn new(
        pool: SqlitePool,
        limits: LimitsConfig,
        price: Pricer,
        kill_switch: Arc<KillSwitch>,
    ) -> Self {
        Self {
            pool,
            limits: RwLock::new(limits),
            experiment: RwLock::new(Caps::default()),
            price,
            kill_switch,
        }
    }

    pub(super) fn kill_switch(&self) -> &Arc<KillSwitch> {
        &self.kill_switch
    }

    pub fn set_limits(&self, limits: LimitsConfig) {
        *self.limits.write().unwrap_or_else(|e| e.into_inner()) = limits;
    }

    pub fn set_experiment_limits(&self, limits: &ExperimentsConfig) {
        *self.experiment.write().unwrap_or_else(|e| e.into_inner()) = Caps {
            usd: usd_cap(limits.daily_usd),
        };
    }

    fn experiment_caps(&self) -> Caps {
        *self.experiment.read().unwrap_or_else(|e| e.into_inner())
    }

    fn limits(&self) -> LimitsConfig {
        self.limits
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn global_caps(&self) -> Caps {
        let limits = self.limits();
        Caps {
            usd: usd_cap(limits.daily_usd_global),
        }
    }

    fn project_caps(&self, usd: Option<f64>) -> Caps {
        Caps {
            usd: usd_cap(usd.or(self.limits().daily_usd_per_project)),
        }
    }

    pub fn metering(&self, provider: &str, model: &str, subscription: bool) -> Metering {
        if subscription || (self.price)(provider, model, 0, 0).is_none() {
            Metering::Tokens
        } else {
            Metering::Usd
        }
    }

    fn cost_micro(&self, provider: &str, model: &str, prompt: u64, completion: u64) -> i64 {
        to_micros((self.price)(provider, model, prompt, completion).unwrap_or(0.0))
    }

    /// Decision for a call from `origin` against the global caps without
    /// reserving; for dispatchers that skip work before it starts.
    pub async fn check(&self, origin: Origin, metering: Metering) -> Result<Decision> {
        let mut tx = self.pool.begin().await?;
        let totals = totals(&mut tx, None).await?;
        tx.commit().await?;
        Ok(verdict(
            origin,
            self.global_caps().exceeded(metering, &totals),
        ))
    }

    /// Like `check`, also counting `project`'s daily cap.
    pub async fn check_project(
        &self,
        origin: Origin,
        metering: Metering,
        project: &str,
    ) -> Result<Decision> {
        let mut tx = self.pool.begin().await?;
        let mut exceeded = self
            .global_caps()
            .exceeded(metering, &totals(&mut tx, None).await?);
        let usd = project_override(&mut tx, project).await?;
        exceeded |= self
            .project_caps(usd)
            .exceeded(metering, &totals(&mut tx, Some(project)).await?);
        tx.commit().await?;
        Ok(verdict(origin, exceeded))
    }

    /// The cap an `experiment` call on `metering` would hit now, if any:
    /// `experiment_cap` or `global_cap`.
    pub async fn experiment_block(&self, metering: Metering) -> Result<Option<&'static str>> {
        let mut tx = self.pool.begin().await?;
        let global = totals(&mut tx, None).await?;
        let experiment = origin_totals(&mut tx, Origin::Experiment).await?;
        tx.commit().await?;
        Ok(if self.global_caps().exceeded(metering, &global) {
            Some("global_cap")
        } else if self.experiment_caps().exceeded(metering, &experiment) {
            Some("experiment_cap")
        } else {
            None
        })
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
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
        let metering = self.metering(&request.provider, &request.model, request.subscription);
        let project = project_of(tx, request).await?;
        let mut exceeded = self
            .global_caps()
            .exceeded(metering, &totals(tx, None).await?);
        if request.origin == Origin::Experiment {
            exceeded |= self
                .experiment_caps()
                .exceeded(metering, &origin_totals(tx, Origin::Experiment).await?);
        }
        if let Some(project) = &project {
            let usd = project_override(tx, project).await?;
            exceeded |= self
                .project_caps(usd)
                .exceeded(metering, &totals(tx, Some(project)).await?);
        }
        let estimate = match metering {
            Metering::Usd => self.cost_micro(
                &request.provider,
                &request.model,
                request.prompt_tokens,
                request.completion_tokens,
            ),
            Metering::Tokens => 0,
        };
        if metering == Metering::Usd {
            exceeded |= source_budget_exceeded(tx, request, estimate).await?;
        }
        let decision = verdict(request.origin, exceeded);
        if decision == Decision::Deny {
            return Ok(decision);
        }
        sqlx::query(
            "INSERT INTO spend_ledger (reservation_id, day, origin, source_id, project_id, metering, \
             provider, model, decision, estimated_tokens, estimated_cost_micro_usd, status, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'reserved', ?)",
        )
        .bind(&request.reservation_id)
        .bind(today())
        .bind(request.origin.as_str())
        .bind(&request.source_id)
        .bind(&project)
        .bind(metering.as_str())
        .bind(&request.provider)
        .bind(&request.model)
        .bind(if decision == Decision::Warn { "warn" } else { "allow" })
        .bind(to_i64(request.prompt_tokens.saturating_add(request.completion_tokens)))
        .bind(estimate)
        .bind(now_rfc3339_millis())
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
            "SELECT provider, model, metering FROM spend_ledger \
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
                let cost = if row.try_get::<String, _>("metering")? == Metering::Tokens.as_str() {
                    0
                } else {
                    let provider: String = row.try_get("provider")?;
                    let model: String = row.try_get("model")?;
                    self.cost_micro(&provider, &model, prompt, completion)
                };
                ("completed", Some((prompt, completion)), Some(cost))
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
        .bind((status != "unknown").then(now_rfc3339_millis))
        .bind(reservation_id)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Payload of `GET /api/limits/today`, computed from the same totals the
    /// cap checks read.
    pub async fn today_summary(&self) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let totals = totals(&mut tx, None).await?;
        let mut by_project = HashMap::new();
        for row in sqlx::query(&format!(
            "SELECT project_id, {TOTALS} FROM spend_ledger \
             WHERE day = ? AND project_id IS NOT NULL GROUP BY project_id"
        ))
        .bind(today())
        .fetch_all(&mut *tx)
        .await?
        {
            by_project.insert(
                row.try_get::<String, _>("project_id")?,
                Totals::from_row(&row)?,
            );
        }
        let projects = sqlx::query(
            "SELECT p.id, p.name, l.daily_usd FROM projects p \
             LEFT JOIN project_limits l ON l.project_id = p.id ORDER BY p.name, p.id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let experiment = origin_totals(&mut tx, Origin::Experiment).await?;
        tx.commit().await?;

        let mut caps = vec![cap_entry(
            json!({"scope": "global"}),
            &self.global_caps(),
            &totals,
        )];
        for project in projects {
            let id: String = project.try_get("id")?;
            let usd: Option<f64> = project.try_get("daily_usd")?;
            let totals = by_project.remove(&id).unwrap_or_default();
            caps.push(cap_entry(
                json!({
                    "scope": "project",
                    "projectId": id,
                    "projectName": project.try_get::<String, _>("name")?,
                    "override": {"dailyUsdCap": usd},
                }),
                &self.project_caps(usd),
                &totals,
            ));
        }
        caps.push(cap_entry(
            json!({"scope": "experiment"}),
            &self.experiment_caps(),
            &experiment,
        ));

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
            "usedUsd": to_usd(totals.used()),
            "calls": {"settled": totals.settled, "held": totals.pending, "released": totals.released},
            "tokens": {
                "prompt": totals.prompt_tokens,
                "completion": totals.completion_tokens,
            },
            "caps": caps,
        }))
    }
}

fn cap_entry(mut entry: Value, caps: &Caps, totals: &Totals) -> Value {
    let used = totals.used();
    let usd_exceeded = caps.usd_exceeded(totals);
    let fields = json!({
        "spentUsd": to_usd(totals.spent),
        "heldUsd": to_usd(totals.held),
        "capUsd": caps.usd.map(to_usd),
        "usedUsd": to_usd(used),
        "remainingUsd": caps.usd.map(|cap| to_usd((cap - used).max(0))),
        "usdExceeded": usd_exceeded,
        "exceeded": usd_exceeded,
    });
    if let (Some(entry), Value::Object(fields)) = (entry.as_object_mut(), fields) {
        entry.extend(fields);
    }
    entry
}

fn verdict(origin: Origin, exceeded: bool) -> Decision {
    match (exceeded, origin) {
        (false, _) => Decision::Allow,
        (true, Origin::Interactive) => Decision::Warn,
        (true, _) => Decision::Deny,
    }
}

/// The Project a call counts against: a Workflow's linked Project, a command
/// task's Project, or the Project a conversation is bound to.
async fn project_of(
    tx: &mut Transaction<'_, Sqlite>,
    request: &SpendRequest,
) -> Result<Option<String>> {
    let Some(source) = &request.source_id else {
        return Ok(None);
    };
    Ok(match request.origin {
        Origin::WorkflowNode => {
            sqlx::query_scalar(
                "SELECT COALESCE( \
                   (SELECT project_id FROM work_project_context WHERE work_id=?), \
                   (SELECT project_id FROM project_workflows WHERE work_id=? \
                    ORDER BY created_at,project_id LIMIT 1) \
                 )",
            )
            .bind(source)
            .bind(source)
            .fetch_one(&mut **tx)
            .await?
        }
        Origin::Inbox => {
            sqlx::query_scalar(
                "SELECT COALESCE( \
                   (SELECT project_id FROM runtime_run_projects WHERE run_id=?), \
                   (SELECT p.project_id FROM project_requests q \
                    JOIN runtime_run_projects p ON p.run_id=q.run_id WHERE q.message_id=?) \
                 )",
            )
            .bind(source)
            .bind(source)
            .fetch_one(&mut **tx)
            .await?
        }
        Origin::Interactive | Origin::Delegation => {
            sqlx::query_scalar(
                "SELECT COALESCE( \
                   (SELECT project_id FROM runtime_run_projects WHERE run_id=?), \
                   (SELECT project_id FROM conversations WHERE id=? AND project_id IS NOT NULL) \
                 )",
            )
            .bind(source)
            .bind(source)
            .fetch_one(&mut **tx)
            .await?
        }
        Origin::LearningReview => {
            sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
                .bind(source)
                .fetch_optional(&mut **tx)
                .await?
        }
        Origin::Task => {
            sqlx::query_scalar("SELECT project_id FROM command_tasks WHERE id = ? UNION ALL SELECT project_id FROM tasks WHERE task_id = ? LIMIT 1")
                .bind(source)
                .bind(source)
                .fetch_optional(&mut **tx)
                .await?
        }
        _ => None,
    })
}

async fn project_override(tx: &mut Transaction<'_, Sqlite>, project: &str) -> Result<Option<f64>> {
    Ok(
        sqlx::query_scalar("SELECT daily_usd FROM project_limits WHERE project_id = ?")
            .bind(project)
            .fetch_optional(&mut **tx)
            .await?
            .flatten(),
    )
}

async fn totals(tx: &mut Transaction<'_, Sqlite>, project: Option<&str>) -> Result<Totals> {
    let row = match project {
        None => {
            sqlx::query(&format!("SELECT {TOTALS} FROM spend_ledger WHERE day = ?"))
                .bind(today())
                .fetch_one(&mut **tx)
                .await?
        }
        Some(project) => {
            sqlx::query(&format!(
                "SELECT {TOTALS} FROM spend_ledger WHERE day = ? AND project_id = ?"
            ))
            .bind(today())
            .bind(project)
            .fetch_one(&mut **tx)
            .await?
        }
    };
    Totals::from_row(&row)
}

/// Spend and held estimates of priced calls matching `filter`, over all days.
const LIFETIME_USED: &str = "SELECT COALESCE(SUM(CASE WHEN status='released' THEN 0 \
     ELSE COALESCE(actual_cost_micro_usd, estimated_cost_micro_usd) END),0) FROM spend_ledger WHERE ";

/// Whether `request` would take its Workflow or Task past the lifetime USD
/// budget the operator set on it (ADR 0030).
async fn source_budget_exceeded(
    tx: &mut Transaction<'_, Sqlite>,
    request: &SpendRequest,
    estimate: i64,
) -> Result<bool> {
    let Some(source) = &request.source_id else {
        return Ok(false);
    };
    let task: Option<String> = match request.origin {
        Origin::WorkflowNode => {
            let cap: Option<f64> = sqlx::query_scalar(
                "SELECT json_extract(budget_limits_json,'$.max_cost_usd') FROM works WHERE work_id=?",
            )
            .bind(source)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
            if let Some(cap) = usd_cap(cap) {
                let used: i64 = sqlx::query_scalar(&format!(
                    "{LIFETIME_USED} origin='workflow_node' AND source_id=?"
                ))
                .bind(source)
                .fetch_one(&mut **tx)
                .await?;
                if used.saturating_add(estimate) > cap {
                    return Ok(true);
                }
            }
            sqlx::query_scalar(
                "SELECT task_id FROM task_phases WHERE workflow_id=? \
                 UNION SELECT task_id FROM task_script_batches WHERE workflow_id=? LIMIT 1",
            )
            .bind(source)
            .bind(source)
            .fetch_optional(&mut **tx)
            .await?
        }
        Origin::Task => Some(source.clone()),
        _ => None,
    };
    let Some(task) = task else {
        return Ok(false);
    };
    let cap: Option<f64> = sqlx::query_scalar("SELECT budget_usd FROM tasks WHERE task_id=?")
        .bind(&task)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
    let Some(cap) = usd_cap(cap) else {
        return Ok(false);
    };
    let used: i64 = sqlx::query_scalar(&format!(
        "{LIFETIME_USED} (origin='task' AND source_id=?1) OR (origin='workflow_node' AND source_id IN ( \
           SELECT workflow_id FROM task_phases WHERE task_id=?1 AND workflow_id IS NOT NULL \
           UNION SELECT workflow_id FROM task_script_batches WHERE task_id=?1))"
    ))
    .bind(&task)
    .fetch_one(&mut **tx)
    .await?;
    Ok(used.saturating_add(estimate) > cap)
}

async fn origin_totals(tx: &mut Transaction<'_, Sqlite>, origin: Origin) -> Result<Totals> {
    let row = sqlx::query(&format!(
        "SELECT {TOTALS} FROM spend_ledger WHERE day = ? AND origin = ?"
    ))
    .bind(today())
    .bind(origin.as_str())
    .fetch_one(&mut **tx)
    .await?;
    Totals::from_row(&row)
}

fn today() -> String {
    Local::now().date_naive().to_string()
}

fn usd_cap(cap: Option<f64>) -> Option<i64> {
    cap.filter(|cap| cap.is_finite() && *cap >= 0.0)
        .map(to_micros)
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
