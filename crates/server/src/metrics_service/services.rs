use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqliteConnection};

use super::{MetricsBucket, MetricsTotals, Window};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceMetrics {
    pub service: String,
    pub operation: String,
    pub requests: i64,
    pub unpriced_requests: i64,
    pub cost_usd: f64,
}

pub struct ServiceUsageRow {
    pub bucket: String,
    pub service: String,
    pub operation: String,
    pub requests: i64,
    pub unpriced: i64,
    pub cost: f64,
}

pub(crate) async fn fetch(
    conn: &mut SqliteConnection,
    window: &Window,
) -> Result<Vec<ServiceUsageRow>> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, service, operation, \
         COUNT(*) AS requests, SUM(estimated_cost_usd IS NULL) AS unpriced, \
         COALESCE(SUM(estimated_cost_usd), 0.0) AS cost \
         FROM service_usage WHERE created_at >= ?3 \
         GROUP BY bucket, service, operation",
    )
    .bind(window.unit.sql_format())
    .bind(&window.modifier)
    .bind(&window.since)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ServiceUsageRow {
            bucket: row.get("bucket"),
            service: row.get("service"),
            operation: row.get("operation"),
            requests: row.get("requests"),
            unpriced: row.get("unpriced"),
            cost: row.get("cost"),
        })
        .collect())
}

pub fn apply(
    rows: Vec<ServiceUsageRow>,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Vec<ServiceMetrics> {
    let mut services = BTreeMap::new();
    for row in rows {
        totals.service_cost_usd += row.cost;
        totals.estimated_cost_usd += row.cost;
        totals.unpriced_service_requests += row.unpriced;
        if let Some(bucket) = buckets.get_mut(&row.bucket) {
            bucket.cost_usd += row.cost;
        }
        let entry = services
            .entry((row.service.clone(), row.operation.clone()))
            .or_insert_with(|| ServiceMetrics {
                service: row.service,
                operation: row.operation,
                ..Default::default()
            });
        entry.requests += row.requests;
        entry.unpriced_requests += row.unpriced;
        entry.cost_usd += row.cost;
    }
    services.into_values().collect()
}
