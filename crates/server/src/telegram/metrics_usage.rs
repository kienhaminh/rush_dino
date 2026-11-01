use std::collections::BTreeMap;

use rushdino_common::Result;
use sqlx::{Row, Sqlite, Transaction};

use super::{
    data::{scope_filter, Accumulator, Conversations},
    Bucket, Model, Window,
};
use rushdino_common::pricing::{estimate_cost_micro_usd, is_priced};

pub(super) async fn collect(
    tx: &mut Transaction<'_, Sqlite>,
    window: &Window,
    conversations: &mut Conversations,
    total: &mut Accumulator,
    buckets: &mut BTreeMap<String, Bucket>,
) -> Result<Vec<Model>> {
    let rows = sqlx::query(
        "SELECT u.conversation_id,u.created_at,u.provider,u.model,u.auth_method, \
         u.prompt_tokens,u.completion_tokens,COALESCE(u.cache_read_tokens,0) AS cache_read_tokens, \
         COALESCE(u.cache_write_tokens,0) AS cache_write_tokens \
         FROM usage_metrics u JOIN conversations c ON c.id=u.conversation_id \
         WHERE c.source='telegram' AND (?1 IS NULL OR c.id=?1) \
         AND julianday(u.created_at)>=julianday(?2) AND julianday(u.created_at)<=julianday(?3)",
    )
    .bind(scope_filter(conversations))
    .bind(window.since.to_rfc3339())
    .bind(window.now.to_rfc3339())
    .fetch_all(&mut **tx)
    .await?;
    let mut models: BTreeMap<(String, String), Model> = BTreeMap::new();
    for row in rows {
        let id: String = row.get("conversation_id");
        let Some(conversation) = conversations.get_mut(&id) else {
            continue;
        };
        let created: String = row.get("created_at");
        let provider: String = row.get("provider");
        let model: String = row.get("model");
        let auth: Option<String> = row.get("auth_method");
        let prompt: i64 = row.get("prompt_tokens");
        let completion: i64 = row.get("completion_tokens");
        let cache: i64 = row.get("cache_read_tokens");
        let cache_write: i64 = row.get("cache_write_tokens");
        let subscription = auth.as_deref() == Some("oauth");
        let cost = (!subscription && is_priced(&provider, &model)).then(|| {
            estimate_cost_micro_usd(
                &provider,
                &model,
                prompt.max(0),
                completion.max(0),
                cache.max(0),
                cache_write.max(0),
            ) as f64
                / 1_000_000.0
        });
        let unpriced = !subscription && cost.is_none();
        for metrics in [&mut *total, &mut conversation.metrics] {
            metrics.totals.llm_calls += 1;
            metrics.totals.prompt_tokens += prompt;
            metrics.totals.completion_tokens += completion;
            metrics.totals.cache_read_tokens += cache;
            metrics.totals.subscription_calls += i64::from(subscription);
            metrics.totals.unpriced_calls += i64::from(unpriced);
            if let Some(cost) = cost {
                *metrics.totals.estimated_cost_usd.get_or_insert(0.0) += cost;
                metrics.priced_calls += 1;
            }
        }
        conversation.metrics.totals.active_conversations = 1;
        if let Some(bucket) = window.bucket(buckets, &created) {
            bucket.total_tokens += prompt + completion;
            bucket.unpriced_calls += i64::from(unpriced);
            bucket.subscription_calls += i64::from(subscription);
            if let Some(cost) = cost {
                *bucket.estimated_cost_usd.get_or_insert(0.0) += cost;
                bucket.priced_calls += 1;
            }
        }
        let entry = models
            .entry((provider.clone(), model.clone()))
            .or_insert_with(|| Model {
                provider,
                model,
                ..Default::default()
            });
        entry.calls += 1;
        entry.prompt_tokens += prompt;
        entry.completion_tokens += completion;
        entry.cache_read_tokens += cache;
        entry.subscription_calls += i64::from(subscription);
        entry.unpriced_calls += i64::from(unpriced);
        if let Some(cost) = cost {
            *entry.estimated_cost_usd.get_or_insert(0.0) += cost;
            entry.priced_calls += 1;
        }
    }
    for bucket in buckets.values_mut() {
        if bucket.priced_calls == 0 && bucket.unpriced_calls + bucket.subscription_calls > 0 {
            bucket.estimated_cost_usd = None;
        }
    }
    for model in models.values_mut() {
        if model.priced_calls > 0 {
            model.estimated_cost_usd.get_or_insert(0.0);
        }
    }
    Ok(models.into_values().collect())
}
