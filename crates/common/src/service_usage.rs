use std::sync::Arc;

use sqlx::SqlitePool;

#[derive(Clone)]
pub struct ServiceUsageStore {
    pool: Arc<SqlitePool>,
}

impl ServiceUsageStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn record(&self, service: &str, operation: &str, estimated_cost_usd: Option<f64>) {
        let _ = self.insert(service, operation, estimated_cost_usd).await;
    }

    pub async fn record_pending(&self, service: &str, operation: &str) -> Option<i64> {
        self.insert(service, operation, None).await
    }

    pub async fn set_estimated_cost(&self, id: Option<i64>, estimated_cost_usd: Option<f64>) {
        let Some(id) = id else {
            return;
        };
        let cost = valid_cost(estimated_cost_usd);
        if let Err(error) =
            sqlx::query("UPDATE service_usage SET estimated_cost_usd = ?1 WHERE id = ?2")
                .bind(cost)
                .bind(id)
                .execute(self.pool.as_ref())
                .await
        {
            tracing::warn!(error = %error, "failed to update external service usage estimate");
        }
    }

    async fn insert(
        &self,
        service: &str,
        operation: &str,
        estimated_cost_usd: Option<f64>,
    ) -> Option<i64> {
        match sqlx::query(
            "INSERT INTO service_usage (service, operation, estimated_cost_usd) VALUES (?1, ?2, ?3)",
        )
        .bind(service)
        .bind(operation)
        .bind(valid_cost(estimated_cost_usd))
        .execute(self.pool.as_ref())
        .await
        {
            Ok(result) => Some(result.last_insert_rowid()),
            Err(error) => {
                tracing::warn!(service, operation, error = %error, "failed to record external service usage");
                None
            }
        }
    }
}

fn valid_cost(estimated_cost_usd: Option<f64>) -> Option<f64> {
    estimated_cost_usd.filter(|cost| cost.is_finite() && *cost >= 0.0)
}
