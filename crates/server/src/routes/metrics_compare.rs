//! Cohort comparison of token usage: `GET /api/metrics/compare`.
//!
//! Cohort filters are `model`, `provider`, `agentId`, `epochId`, `purpose`
//! (comma-separated), `projectId`, `conversationId`, `from` and `to` (UTC
//! RFC 3339 or `YYYY-MM-DD`, `to` exclusive). Unprefixed filters apply to both
//! cohorts; `a.`/`b.` prefixed ones to one. `groupBy` returns the figures of
//! every value of one dimension under the unprefixed filters instead.
use std::collections::{BTreeMap, HashMap};

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use rushdino_agent::tracing::{
    cohort::{self, CohortDelta, CohortFigures},
    rollup::{self, RollupFilter, RollupRow},
};
use rushdino_common::{AppError, Result};
use serde::Serialize;

use crate::state::AppState;

const FILTER_KEYS: [&str; 9] = [
    "model",
    "provider",
    "agentId",
    "epochId",
    "purpose",
    "projectId",
    "conversationId",
    "from",
    "to",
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
}

impl From<&RollupFilter> for CohortFilterDto {
    fn from(filter: &RollupFilter) -> Self {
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
        }
    }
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
    let value = |key: &str| {
        params
            .get(&format!("{prefix}{key}"))
            .or_else(|| params.get(key))
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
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
            )))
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
        let rows = rollup::rows(pool, &filter_of(&params, "")?).await?;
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
        let filter = filter_of(&params, prefix)?;
        let rows = rollup::rows(pool, &filter).await?;
        cohorts.push(Cohort {
            filter: CohortFilterDto::from(&filter),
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
