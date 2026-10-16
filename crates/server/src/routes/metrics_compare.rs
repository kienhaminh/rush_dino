//! Cohort comparison of token usage: `GET /api/metrics/compare`.
//!
//! Cohort filters are `model`, `provider`, `agentId`, `epochId`, `purpose`
//! (comma-separated), `projectId`, `conversationId`, `from` and `to` (UTC
//! RFC 3339 or `YYYY-MM-DD`, `to` exclusive), and `suiteId` with an optional
//! `suiteVersion` for a benchmark suite's scheduled drift runs. Unprefixed filters apply to both
//! cohorts; `a.`/`b.` prefixed ones to one. `groupBy` returns the figures of
//! every value of one dimension under the unprefixed filters instead.
use std::collections::{BTreeMap, HashMap};

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use rushdino_agent::{
    experiments::SuiteStore,
    tracing::{
        cohort::{self, CohortDelta, CohortFigures},
        rollup::{self, RollupFilter, RollupRow},
    },
};
use rushdino_common::{AppError, Result};
use serde::Serialize;

use crate::state::AppState;

const FILTER_KEYS: [&str; 11] = [
    "model",
    "provider",
    "agentId",
    "epochId",
    "purpose",
    "projectId",
    "conversationId",
    "from",
    "to",
    "suiteId",
    "suiteVersion",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CohortFilterDto {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
    pub purposes: Vec<String>,
    pub project_id: Option<String>,
    pub conversation_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub suite_id: Option<String>,
    pub suite_version: Option<i64>,
}

impl CohortFilterDto {
    fn of(filter: &RollupFilter, suite: Option<SuiteScope>) -> Self {
        let (suite_id, suite_version) = suite.unzip();
        Self {
            model: filter.model.clone(),
            provider: filter.provider.clone(),
            agent_id: filter.agent_id.clone(),
            epoch_id: filter.epoch_id.clone(),
            purposes: filter.purposes.clone(),
            project_id: filter.project_id.clone(),
            conversation_id: filter.conversation_id.clone(),
            from: filter.from.clone(),
            to: filter.to.clone(),
            suite_id,
            suite_version: suite_version.flatten(),
        }
    }
}

type SuiteScope = (String, Option<i64>);

fn param<'a>(params: &'a HashMap<String, String>, prefix: &str, key: &str) -> Option<&'a str> {
    params
        .get(&format!("{prefix}{key}"))
        .or_else(|| params.get(key))
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

fn suite_of(params: &HashMap<String, String>, prefix: &str) -> Result<Option<SuiteScope>> {
    let version = param(params, prefix, "suiteVersion")
        .map(|raw| {
            raw.parse::<i64>().map_err(|_| {
                AppError::Validation(format!("suiteVersion must be an integer, got {raw}"))
            })
        })
        .transpose()?;
    match param(params, prefix, "suiteId") {
        Some(suite) => Ok(Some((suite.to_owned(), version))),
        None if version.is_some() => Err(AppError::Validation(
            "suiteVersion needs suiteId".to_owned(),
        )),
        None => Ok(None),
    }
}

/// `filter_of` narrowed to the suite's scheduled drift runs, when one is given.
async fn cohort_filter(
    state: &AppState,
    params: &HashMap<String, String>,
    prefix: &str,
) -> Result<(RollupFilter, Option<SuiteScope>)> {
    let mut filter = filter_of(params, prefix)?;
    let suite = suite_of(params, prefix)?;
    if let Some((suite_id, version)) = &suite {
        let store = SuiteStore::new(state.pool());
        store.suite(suite_id).await?;
        filter.conversation_ids = Some(
            store
                .scheduled_conversations(suite_id, *version)
                .await?
                .into_iter()
                .collect(),
        );
    }
    Ok((filter, suite))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cohort {
    pub filter: CohortFilterDto,
    pub figures: CohortFigures,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CohortGroup {
    /// `None` for spans without this dimension, e.g. the main conversation's Agent.
    pub key: Option<String>,
    pub figures: CohortFigures,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareResponse {
    /// Days up to this one are read from rollups, later ones from detailed spans.
    pub rolled_up_through: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a: Option<Cohort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<Cohort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<CohortDelta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<CohortGroup>>,
}

fn normalize_instant(key: &str, value: &str) -> Result<String> {
    if let Ok(day) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Ok(day.to_string());
    }
    DateTime::parse_from_rfc3339(value)
        .map(|instant| {
            instant
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::AutoSi, false)
        })
        .map_err(|_| {
            AppError::Validation(format!("{key} must be RFC 3339 or YYYY-MM-DD, got {value}"))
        })
}

/// The cohort filter from `params`: unprefixed keys, overridden by `prefix` ones.
pub(crate) fn filter_of(params: &HashMap<String, String>, prefix: &str) -> Result<RollupFilter> {
    let value = |key: &str| param(params, prefix, key).map(str::to_owned);
    let instant = |key: &str| {
        value(key)
            .map(|raw| normalize_instant(key, &raw))
            .transpose()
    };
    Ok(RollupFilter {
        from: instant("from")?,
        to: instant("to")?,
        project_id: value("projectId"),
        agent_id: value("agentId"),
        provider: value("provider"),
        model: value("model"),
        epoch_id: value("epochId"),
        conversation_id: value("conversationId"),
        conversation_ids: None,
        purposes: value("purpose")
            .map(|raw| {
                raw.split(',')
                    .map(|purpose| purpose.trim().to_owned())
                    .filter(|purpose| !purpose.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn group_key(dimension: &str) -> Result<fn(&RollupRow) -> &str> {
    Ok(match dimension {
        "model" => |row| &row.dims.model,
        "provider" => |row| &row.dims.provider,
        "agent" => |row| &row.dims.agent_id,
        "epoch" => |row| &row.dims.epoch_id,
        "purpose" => |row| &row.dims.purpose,
        "project" => |row| &row.dims.project_id,
        "conversation" => |row| &row.dims.conversation_id,
        "day" => |row| &row.dims.day,
        other => {
            return Err(AppError::Validation(format!(
                "groupBy must be model, provider, agent, epoch, purpose, project, conversation or day, got {other}"
            )));
        }
    })
}

pub async fn compare(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<CompareResponse>> {
    let pool = state.pool();
    let pool = pool.as_ref();
    let rolled_up_through = rollup::watermark(pool).await?;

    if let Some(dimension) = params.get("groupBy").filter(|value| !value.is_empty()) {
        let key_of = group_key(dimension)?;
        let (filter, _) = cohort_filter(&state, &params, "").await?;
        let rows = rollup::rows(pool, &filter).await?;
        let mut groups: BTreeMap<&str, Vec<&RollupRow>> = BTreeMap::new();
        for row in &rows {
            if dimension == "purpose" && row.dims.kind != "llm_call" {
                continue;
            }
            groups.entry(key_of(row)).or_default().push(row);
        }
        return Ok(Json(CompareResponse {
            rolled_up_through,
            a: None,
            b: None,
            delta: None,
            group_by: Some(dimension.clone()),
            groups: Some(
                groups
                    .into_iter()
                    .map(|(key, rows)| CohortGroup {
                        key: Some(key.to_owned()).filter(|key| !key.is_empty()),
                        figures: cohort::figures(rows),
                    })
                    .collect(),
            ),
        }));
    }

    let prefixed = |prefix: &str| {
        FILTER_KEYS
            .iter()
            .any(|key| params.contains_key(&format!("{prefix}{key}")))
    };
    if !prefixed("a.") && !prefixed("b.") {
        return Err(AppError::Validation(
            "pass a. and b. cohort filters, or groupBy".into(),
        ));
    }
    let mut cohorts = Vec::with_capacity(2);
    for prefix in ["a.", "b."] {
        let (filter, suite) = cohort_filter(&state, &params, prefix).await?;
        let rows = rollup::rows(pool, &filter).await?;
        cohorts.push(Cohort {
            filter: CohortFilterDto::of(&filter, suite),
            figures: cohort::figures(&rows),
        });
    }
    let b = cohorts.pop();
    let a = cohorts.pop();
    let delta = a
        .as_ref()
        .zip(b.as_ref())
        .map(|(a, b)| cohort::delta(&a.figures, &b.figures));
    Ok(Json(CompareResponse {
        rolled_up_through,
        a,
        b,
        delta,
        group_by: None,
        groups: None,
    }))
}
