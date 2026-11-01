//! Benchmark suites: versioned input sets with recorded web fixtures, their
//! runs against an Experiment, and the operator's drift schedules.
use std::{collections::BTreeMap, sync::Arc};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::cli_fixtures::CliFixture;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuiteInput {
    pub input: String,
    pub project_id: Option<String>,
    /// Recorded results for blocked tools, by tool name.
    #[serde(default)]
    pub fixtures: BTreeMap<String, String>,
    /// Answers for the `rushdino` commands the agent runs (ADR 0055).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cli: Vec<CliFixture>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suite {
    pub id: String,
    pub name: String,
    pub description: String,
    pub latest_version: i64,
    /// The bundled skill this suite ships with.
    pub skill: Option<String>,
    pub created_at: String,
    pub archived_at: Option<String>,
}

/// The eval suite of a skill: how many inputs it has and how its latest run ended.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEvals {
    pub suite_id: String,
    pub inputs: usize,
    pub last_run: Option<SkillEvalRun>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEvalRun {
    pub run_id: String,
    pub experiment_id: String,
    /// `running` while a Trial is open, else `passed` when every Trial completed, else `failed`.
    pub status: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteVersion {
    pub suite_id: String,
    pub version: i64,
    pub inputs: Vec<SuiteInput>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebFixture {
    pub position: i64,
    pub tool: String,
    pub request_key: String,
    pub response: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteRun {
    pub id: String,
    pub suite_id: String,
    pub version: i64,
    pub experiment_id: String,
    /// Set for runs a drift schedule started.
    pub schedule_id: Option<String>,
    pub created_at: String,
    /// Experiment input ids, by suite input position.
    pub input_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteSchedule {
    pub id: String,
    pub suite_id: String,
    pub experiment_id: String,
    /// `None` runs the latest version at each firing.
    pub version: Option<i64>,
    pub interval_hours: i64,
    pub repeats: Option<u32>,
    pub enabled: bool,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleUpdate {
    pub enabled: Option<bool>,
    pub interval_hours: Option<i64>,
    pub repeats: Option<u32>,
}

const SUITE_COLUMNS: &str = "s.id, s.name, s.description, s.skill, s.created_at, s.archived_at, (SELECT MAX(version) FROM suite_versions v WHERE v.suite_id = s.id) AS latest_version";
const SCHEDULE_COLUMNS: &str = "id, suite_id, experiment_id, version, interval_hours, repeats, enabled, next_run_at, last_run_at, created_at, updated_at";

pub struct SuiteStore {
    pool: Arc<SqlitePool>,
}

impl SuiteStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn create_suite(
        &self,
        name: &str,
        description: &str,
        inputs: &[SuiteInput],
    ) -> Result<Suite> {
        let id = format!("suite_{}", uuid::Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO benchmark_suites (id, name, description, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&id)
        .bind(name)
        .bind(description)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO suite_versions (suite_id, version, inputs_json, created_at) VALUES (?1, 1, ?2, ?3)",
        )
        .bind(&id)
        .bind(to_json(inputs)?)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.suite(&id).await
    }

    /// Creates the suite of a bundled skill, or adds a version when its
    /// inputs changed. An archived suite stays archived.
    pub async fn ensure_skill_suite(
        &self,
        skill: &str,
        description: &str,
        inputs: &[SuiteInput],
    ) -> Result<()> {
        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM benchmark_suites WHERE skill = ?1")
                .bind(skill)
                .fetch_optional(self.pool.as_ref())
                .await?;
        let Some(id) = existing else {
            let suite = self
                .create_suite(&format!("Skill: {skill}"), description, inputs)
                .await?;
            sqlx::query("UPDATE benchmark_suites SET skill = ?1 WHERE id = ?2")
                .bind(skill)
                .bind(&suite.id)
                .execute(self.pool.as_ref())
                .await?;
            return Ok(());
        };
        if self.version(&id, None).await?.inputs != inputs {
            self.add_version(&id, inputs).await?;
        }
        Ok(())
    }

    pub async fn add_version(&self, suite_id: &str, inputs: &[SuiteInput]) -> Result<SuiteVersion> {
        let suite = self.suite(suite_id).await?;
        let version = suite.latest_version + 1;
        sqlx::query(
            "INSERT INTO suite_versions (suite_id, version, inputs_json, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(suite_id)
        .bind(version)
        .bind(to_json(inputs)?)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.version(suite_id, Some(version)).await
    }

    pub async fn list_suites(&self) -> Result<Vec<Suite>> {
        let rows = sqlx::query(&format!(
            "SELECT {SUITE_COLUMNS} FROM benchmark_suites s ORDER BY s.created_at DESC, s.id"
        ))
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_suite).collect()
    }

    /// The suite of every skill that has one, by skill name.
    pub async fn skill_evals(&self) -> Result<BTreeMap<String, SkillEvals>> {
        let suites = sqlx::query(
            "SELECT s.skill AS skill, s.id AS id, json_array_length(v.inputs_json) AS inputs
             FROM benchmark_suites s
             JOIN suite_versions v ON v.suite_id = s.id
               AND v.version = (SELECT MAX(version) FROM suite_versions WHERE suite_id = s.id)
             WHERE s.skill IS NOT NULL",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let runs = sqlx::query(
            "SELECT r.suite_id AS suite_id, r.id AS run_id, r.experiment_id AS experiment_id,
                    r.created_at AS at,
                    COALESCE(SUM(t.status IN ('queued', 'running')), 0) AS open,
                    COALESCE(SUM(t.status IN ('failed', 'stopped')), 0) AS bad
             FROM suite_runs r
             JOIN suite_run_inputs i ON i.run_id = r.id
             JOIN trials t ON t.input_id = i.input_id
             WHERE r.id = (SELECT id FROM suite_runs WHERE suite_id = r.suite_id
                           ORDER BY created_at DESC, id DESC LIMIT 1)
             GROUP BY r.id",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut last_runs = BTreeMap::new();
        for row in &runs {
            let (open, bad): (i64, i64) = (row.try_get("open")?, row.try_get("bad")?);
            let status = match (open, bad) {
                (0, 0) => "passed",
                (0, _) => "failed",
                _ => "running",
            };
            last_runs.insert(
                row.try_get::<String, _>("suite_id")?,
                SkillEvalRun {
                    run_id: row.try_get("run_id")?,
                    experiment_id: row.try_get("experiment_id")?,
                    status: status.to_owned(),
                    at: row.try_get("at")?,
                },
            );
        }
        suites
            .iter()
            .map(|row| {
                let id: String = row.try_get("id")?;
                let inputs: i64 = row.try_get("inputs")?;
                Ok((
                    row.try_get("skill")?,
                    SkillEvals {
                        last_run: last_runs.remove(&id),
                        suite_id: id,
                        inputs: usize::try_from(inputs).unwrap_or_default(),
                    },
                ))
            })
            .collect()
    }

    pub async fn suite(&self, id: &str) -> Result<Suite> {
        let row = sqlx::query(&format!(
            "SELECT {SUITE_COLUMNS} FROM benchmark_suites s WHERE s.id = ?1"
        ))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("suite {id}")))?;
        map_suite(&row)
    }

    /// Archives the suite and disables its schedules.
    pub async fn archive_suite(&self, id: &str) -> Result<Suite> {
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE benchmark_suites SET archived_at = ?2 WHERE id = ?1 AND archived_at IS NULL",
        )
        .bind(id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE suite_schedules SET enabled = 0, next_run_at = NULL, updated_at = ?2 WHERE suite_id = ?1 AND enabled = 1",
        )
        .bind(id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.suite(id).await
    }

    /// The given version, or the latest.
    pub async fn version(&self, suite_id: &str, version: Option<i64>) -> Result<SuiteVersion> {
        let row = sqlx::query(
            "SELECT suite_id, version, inputs_json, created_at FROM suite_versions
             WHERE suite_id = ?1 AND (?2 IS NULL OR version = ?2) ORDER BY version DESC LIMIT 1",
        )
        .bind(suite_id)
        .bind(version)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| match version {
            Some(v) => AppError::NotFound(format!("version {v} of suite {suite_id}")),
            None => AppError::NotFound(format!("suite {suite_id}")),
        })?;
        map_version(&row)
    }

    pub async fn versions(&self, suite_id: &str) -> Result<Vec<SuiteVersion>> {
        let rows = sqlx::query(
            "SELECT suite_id, version, inputs_json, created_at FROM suite_versions WHERE suite_id = ?1 ORDER BY version",
        )
        .bind(suite_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_version).collect()
    }

    pub async fn web_fixtures(&self, suite_id: &str, version: i64) -> Result<Vec<WebFixture>> {
        let rows = sqlx::query(
            "SELECT position, tool, request_key, response, created_at FROM suite_web_fixtures
             WHERE suite_id = ?1 AND version = ?2 ORDER BY position, tool, request_key",
        )
        .bind(suite_id)
        .bind(version)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter()
            .map(|row| {
                Ok(WebFixture {
                    position: row.try_get("position")?,
                    tool: row.try_get("tool")?,
                    request_key: row.try_get("request_key")?,
                    response: row.try_get("response")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect()
    }

    /// Preloads the input's web cache with the suite input's recorded responses.
    pub async fn seed_web_cache(
        &self,
        run: &SuiteRun,
        position: i64,
        input_id: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO trial_web_cache (input_id, tool, request_key, response, created_at)
             SELECT ?4, tool, request_key, response, created_at FROM suite_web_fixtures
             WHERE suite_id = ?1 AND version = ?2 AND position = ?3",
        )
        .bind(&run.suite_id)
        .bind(run.version)
        .bind(position)
        .bind(input_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Keeps the responses the input's Trials recorded; earlier ones win.
    pub async fn record_web_cache(
        &self,
        run: &SuiteRun,
        position: i64,
        input_id: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO suite_web_fixtures (suite_id, version, position, tool, request_key, response, created_at)
             SELECT ?1, ?2, ?3, tool, request_key, response, created_at FROM trial_web_cache WHERE input_id = ?4",
        )
        .bind(&run.suite_id)
        .bind(run.version)
        .bind(position)
        .bind(input_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn create_run(
        &self,
        version: &SuiteVersion,
        experiment_id: &str,
        schedule_id: Option<&str>,
    ) -> Result<SuiteRun> {
        let id = format!("srun_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO suite_runs (id, suite_id, version, experiment_id, schedule_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&id)
        .bind(&version.suite_id)
        .bind(version.version)
        .bind(experiment_id)
        .bind(schedule_id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.run(&id).await
    }

    pub async fn add_run_input(&self, run_id: &str, position: i64, input_id: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO suite_run_inputs (run_id, position, input_id) VALUES (?1, ?2, ?3)",
        )
        .bind(run_id)
        .bind(position)
        .bind(input_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn run(&self, id: &str) -> Result<SuiteRun> {
        let row = sqlx::query(
            "SELECT id, suite_id, version, experiment_id, schedule_id, created_at FROM suite_runs WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("suite run {id}")))?;
        self.map_run(&row).await
    }

    pub async fn runs(&self, suite_id: &str) -> Result<Vec<SuiteRun>> {
        let rows = sqlx::query(
            "SELECT id, suite_id, version, experiment_id, schedule_id, created_at FROM suite_runs
             WHERE suite_id = ?1 ORDER BY created_at, id",
        )
        .bind(suite_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut runs = Vec::with_capacity(rows.len());
        for row in &rows {
            runs.push(self.map_run(row).await?);
        }
        Ok(runs)
    }

    /// Trial conversations of the suite's scheduled runs, of one version if given.
    pub async fn scheduled_conversations(
        &self,
        suite_id: &str,
        version: Option<i64>,
    ) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT t.conversation_id FROM suite_runs r
             JOIN suite_run_inputs i ON i.run_id = r.id
             JOIN trials t ON t.input_id = i.input_id
             WHERE r.suite_id = ?1 AND (?2 IS NULL OR r.version = ?2) AND r.schedule_id IS NOT NULL",
        )
        .bind(suite_id)
        .bind(version)
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    /// Created disabled; only the operator enables it.
    pub async fn create_schedule(
        &self,
        suite_id: &str,
        experiment_id: &str,
        version: Option<i64>,
        interval_hours: i64,
        repeats: Option<u32>,
    ) -> Result<SuiteSchedule> {
        let id = format!("ssch_{}", uuid::Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO suite_schedules (id, suite_id, experiment_id, version, interval_hours, repeats, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?7)",
        )
        .bind(&id)
        .bind(suite_id)
        .bind(experiment_id)
        .bind(version)
        .bind(interval_hours)
        .bind(repeats.map(i64::from))
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?;
        self.schedule(&id).await
    }

    pub async fn schedule(&self, id: &str) -> Result<SuiteSchedule> {
        let row = sqlx::query(&format!(
            "SELECT {SCHEDULE_COLUMNS} FROM suite_schedules WHERE id = ?1"
        ))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("suite schedule {id}")))?;
        map_schedule(&row)
    }

    pub async fn schedules(&self, suite_id: &str) -> Result<Vec<SuiteSchedule>> {
        let rows = sqlx::query(&format!(
            "SELECT {SCHEDULE_COLUMNS} FROM suite_schedules WHERE suite_id = ?1 ORDER BY created_at, id"
        ))
        .bind(suite_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_schedule).collect()
    }

    /// Enabling schedules the first run one interval after `now`.
    pub async fn update_schedule(
        &self,
        id: &str,
        update: &ScheduleUpdate,
        now: DateTime<Utc>,
    ) -> Result<SuiteSchedule> {
        let current = self.schedule(id).await?;
        let interval = update.interval_hours.unwrap_or(current.interval_hours);
        let enabled = update.enabled.unwrap_or(current.enabled);
        let next_run_at = match (enabled, current.enabled, update.interval_hours) {
            (false, _, _) => None,
            (true, true, None) => current.next_run_at.clone(),
            (true, _, _) => Some((now + Duration::hours(interval)).to_rfc3339()),
        };
        sqlx::query(
            "UPDATE suite_schedules SET enabled = ?2, interval_hours = ?3, repeats = ?4, next_run_at = ?5, updated_at = ?6 WHERE id = ?1",
        )
        .bind(id)
        .bind(enabled)
        .bind(interval)
        .bind(update.repeats.or(current.repeats).map(i64::from))
        .bind(next_run_at)
        .bind(now.to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.schedule(id).await
    }

    /// Enabled schedules due at `now`, each claimed so no other tick runs it.
    pub async fn claim_due(&self, now: DateTime<Utc>) -> Result<Vec<SuiteSchedule>> {
        let due: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT id, next_run_at, interval_hours FROM suite_schedules WHERE enabled = 1 AND next_run_at IS NOT NULL",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut claimed = Vec::new();
        for (id, next_run_at, interval) in due {
            let Ok(next) = DateTime::parse_from_rfc3339(&next_run_at) else {
                continue;
            };
            if next > now {
                continue;
            }
            let done = sqlx::query(
                "UPDATE suite_schedules SET last_run_at = ?3, next_run_at = ?4 WHERE id = ?1 AND enabled = 1 AND next_run_at = ?2",
            )
            .bind(&id)
            .bind(&next_run_at)
            .bind(now.to_rfc3339())
            .bind((now + Duration::hours(interval)).to_rfc3339())
            .execute(self.pool.as_ref())
            .await?;
            if done.rows_affected() == 1 {
                claimed.push(self.schedule(&id).await?);
            }
        }
        Ok(claimed)
    }

    async fn map_run(&self, row: &SqliteRow) -> Result<SuiteRun> {
        let id: String = row.try_get("id")?;
        let input_ids = sqlx::query_scalar(
            "SELECT input_id FROM suite_run_inputs WHERE run_id = ?1 ORDER BY position",
        )
        .bind(&id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(SuiteRun {
            suite_id: row.try_get("suite_id")?,
            version: row.try_get("version")?,
            experiment_id: row.try_get("experiment_id")?,
            schedule_id: row.try_get("schedule_id")?,
            created_at: row.try_get("created_at")?,
            input_ids,
            id,
        })
    }
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(format!("suite encode: {e}")))
}

fn map_suite(row: &SqliteRow) -> Result<Suite> {
    Ok(Suite {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        latest_version: row.try_get("latest_version")?,
        skill: row.try_get("skill")?,
        created_at: row.try_get("created_at")?,
        archived_at: row.try_get("archived_at")?,
    })
}

fn map_version(row: &SqliteRow) -> Result<SuiteVersion> {
    Ok(SuiteVersion {
        suite_id: row.try_get("suite_id")?,
        version: row.try_get("version")?,
        inputs: serde_json::from_str(&row.try_get::<String, _>("inputs_json")?)
            .map_err(|e| AppError::Agent(format!("suite inputs decode: {e}")))?,
        created_at: row.try_get("created_at")?,
    })
}

fn map_schedule(row: &SqliteRow) -> Result<SuiteSchedule> {
    Ok(SuiteSchedule {
        id: row.try_get("id")?,
        suite_id: row.try_get("suite_id")?,
        experiment_id: row.try_get("experiment_id")?,
        version: row.try_get("version")?,
        interval_hours: row.try_get("interval_hours")?,
        repeats: row
            .try_get::<Option<i64>, _>("repeats")?
            .and_then(|r| u32::try_from(r).ok()),
        enabled: row.try_get("enabled")?,
        next_run_at: row.try_get("next_run_at")?,
        last_run_at: row.try_get("last_run_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundledSuite {
    description: String,
    inputs: Vec<SuiteInput>,
}

/// Installs the Suite every bundled skill ships in `evals/suite.json`.
pub async fn seed_skill_suites(store: &SuiteStore) -> Result<()> {
    for skill in rushdino_common::skills::SUITE_SKILLS {
        let json = rushdino_common::skills::embedded_suite(skill)
            .ok_or_else(|| AppError::Agent(format!("skill {skill} ships no suite")))?;
        let suite: BundledSuite = serde_json::from_str(json)
            .map_err(|e| AppError::Agent(format!("skill {skill} suite: {e}")))?;
        store
            .ensure_skill_suite(skill, &suite.description, &suite.inputs)
            .await?;
    }
    Ok(())
}
