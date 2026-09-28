use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use super::metrics::{MetricsBucket, MetricsTotals};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceMetrics {
    pub service: String,
    pub operation: String,
    pub requests: i64,
    pub unpriced_requests: i64,
    pub cost_usd: f64,
}

pub async fn collect(
    pool: &SqlitePool,
    since: &str,
    format: &str,
    modifier: &str,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Result<Vec<ServiceMetrics>> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, service, operation, \
         COUNT(*) AS requests, SUM(estimated_cost_usd IS NULL) AS unpriced, \
         COALESCE(SUM(estimated_cost_usd), 0.0) AS cost \
         FROM service_usage WHERE julianday(created_at) >= julianday(?3) \
         GROUP BY bucket, service, operation",
    )
    .bind(format)
    .bind(modifier)
    .bind(since)
    .fetch_all(pool)
    .await?;
    let mut services = BTreeMap::new();
    for row in rows {
        let bucket: String = row.get("bucket");
        let service: String = row.get("service");
        let operation: String = row.get("operation");
        let requests: i64 = row.get("requests");
        let unpriced: i64 = row.get("unpriced");
        let cost: f64 = row.get("cost");
        totals.service_cost_usd += cost;
        totals.estimated_cost_usd += cost;
        totals.unpriced_service_requests += unpriced;
        if let Some(bucket) = buckets.get_mut(&bucket) {
            bucket.cost_usd += cost;
        }
        let entry = services
            .entry((service.clone(), operation.clone()))
            .or_insert_with(|| ServiceMetrics {
                service,
                operation,
                ..Default::default()
            });
        entry.requests += requests;
        entry.unpriced_requests += unpriced;
        entry.cost_usd += cost;
    }
    Ok(services.into_values().collect())
}
