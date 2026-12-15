use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;
use rushdino_providers::types::Usage;

#[derive(Debug, Clone)]
pub struct UsageMetricSnapshot {
    pub compacted_at: Option<String>,
    pub provider: String,
    pub model: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub context_tokens: Option<i64>,
    pub created_at: String,
}

pub struct UsageMetricsStore {
    pool: Arc<SqlitePool>,
    commit_notifier: Option<Arc<crate::conversation_updates::ConversationCommitNotifier>>,
}

impl UsageMetricsStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            commit_notifier: None,
        }
    }

    pub fn with_commit_notifier(
        mut self,
        notifier: Arc<crate::conversation_updates::ConversationCommitNotifier>,
    ) -> Self {
        self.commit_notifier = Some(notifier);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_usage(
        &self,
        conversation_id: &str,
        provider: &str,
        model: &str,
        auth_method: &str,
        usage: &Usage,
        ttft_ms: Option<i64>,
        total_ms: Option<i64>,
    ) -> Result<()> {
        let mut connection =
            rushdino_common::timing::measure("usage_write", "acquire", self.pool.acquire()).await?;
        let execute = rushdino_common::timing::Stage::new("usage_write", "execute");
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO usage_metrics \
             (id, conversation_id, provider, model, auth_method, prompt_tokens, completion_tokens, total_tokens, created_at, ttft_ms, total_ms, \
              cache_read_tokens, cache_write_tokens, context_tokens) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )
        .bind(id)
        .bind(conversation_id)
        .bind(provider)
        .bind(model)
        .bind(auth_method)
        .bind(i64::from(usage.prompt_tokens))
        .bind(i64::from(usage.completion_tokens))
        .bind(i64::from(usage.total_tokens))
        .bind(now)
        .bind(ttft_ms)
        .bind(total_ms)
        .bind(usage.cache_read_tokens.map(i64::from))
        .bind(usage.cache_write_tokens.map(i64::from))
        .bind(usage.context_tokens.map(i64::from))
        .execute(&mut *connection)
        .await?;
        execute.finish();
        if let Some(notifier) = &self.commit_notifier {
            notifier.notify_conversation(conversation_id);
        }
        Ok(())
    }

    pub async fn latest_usage_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<UsageMetricSnapshot>> {
        Self::latest_usage_on(&mut *self.pool.acquire().await?, conversation_id).await
    }

    pub(crate) async fn latest_usage_on(
        connection: &mut sqlx::SqliteConnection,
        conversation_id: &str,
    ) -> Result<Option<UsageMetricSnapshot>> {
        let row = sqlx::query(
            "SELECT provider, model, prompt_tokens, completion_tokens, total_tokens, \
                    cache_read_tokens, cache_write_tokens, context_tokens, created_at, \
                    (SELECT context_compacted_at FROM conversations WHERE id=?1) AS compacted_at \
             FROM usage_metrics \
             WHERE conversation_id = ?1 \
             ORDER BY created_at DESC, id DESC \
             LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(connection)
        .await?;

        Ok(row.map(|row| UsageMetricSnapshot {
            compacted_at: row.get("compacted_at"),
            provider: row.get("provider"),
            model: row.get("model"),
            prompt_tokens: row.get("prompt_tokens"),
            completion_tokens: row.get("completion_tokens"),
            total_tokens: row.get("total_tokens"),
            cache_read_tokens: row.get("cache_read_tokens"),
            cache_write_tokens: row.get("cache_write_tokens"),
            context_tokens: row.get("context_tokens"),
            created_at: row.get("created_at"),
        }))
    }
}

#[cfg(test)]
#[path = "usage_metrics_store_tests.rs"]
mod tests;
