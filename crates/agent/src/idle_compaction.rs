use chrono::{DateTime, Duration, Utc};
use rushdino_common::Result;
use sqlx::{Row, SqliteConnection};

#[derive(Debug, Clone)]
pub struct ContextMeasurement {
    pub provider: String,
    pub model: String,
    pub profile_id: Option<String>,
}

const MEASUREMENTS: &str = "WITH measurements AS (
 SELECT provider,model,context_tokens,created_at AS measured_at FROM usage_metrics
 WHERE conversation_id=?1 AND context_tokens IS NOT NULL
 UNION ALL
 SELECT provider,model,prompt_tokens+COALESCE(completion_tokens,0),ended_at FROM trace_spans
 WHERE conversation_id=?1 AND kind='llm_call' AND status='ok' AND ended_at IS NOT NULL
 AND prompt_tokens IS NOT NULL AND provider IS NOT NULL AND model IS NOT NULL
 AND json_extract(attributes_json,'$.purpose') IN ('chat','tool_loop','wrap_up','agent_turn','inbox','delegation','dreaming','drift')
), latest AS (SELECT * FROM measurements ORDER BY julianday(measured_at) DESC LIMIT 1)";

pub(crate) async fn measurement(
    connection: &mut SqliteConnection,
    id: &str,
) -> Result<Option<ContextMeasurement>> {
    let row = sqlx::query(&format!("{MEASUREMENTS} SELECT provider,model,(SELECT r.fallback_profile_id FROM runtime_runs r WHERE (r.conversation_id=?1 OR r.session_id=?1) AND r.provider=latest.provider AND r.model=latest.model AND julianday(r.created_at)<=julianday(latest.measured_at) ORDER BY julianday(r.created_at) DESC LIMIT 1) AS profile_id FROM latest"))
        .bind(id)
        .fetch_optional(connection)
        .await?;
    Ok(row.map(|row| ContextMeasurement {
        provider: row.get("provider"),
        model: row.get("model"),
        profile_id: row.get("profile_id"),
    }))
}

/// Rechecked under the conversation lane and in the transaction publishing its summary.
/// Pending inbox receipts can precede run admission or message observation.
pub(crate) async fn eligible(
    connection: &mut SqliteConnection,
    conversation_id: &str,
    provider: &str,
    model: &str,
    limit: usize,
    now: DateTime<Utc>,
    settings: &rushdino_common::config::AutoCompactionConfig,
) -> Result<bool> {
    if !settings.enabled || crate::agent_message_store::is_inbox_conversation(conversation_id) {
        return Ok(false);
    }
    let pending = sqlx::query(
        "SELECT queue_key,to_agent FROM agent_messages WHERE state IN ('pending','processing')",
    )
    .fetch_all(&mut *connection)
    .await?;
    if pending.into_iter().any(|row| {
        let key: String = row.get("queue_key");
        key == conversation_id
            || crate::agent_message_store::inbox_conversation_id(row.get("to_agent"), &key)
                == conversation_id
    }) {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(&format!(
        "{MEASUREMENTS}, activity AS ( \
           SELECT julianday(created_at) AS at FROM messages WHERE conversation_id=?1 \
           UNION ALL SELECT julianday(updated_at) FROM runtime_runs WHERE conversation_id=?1 OR session_id=?1 \
         ) \
         SELECT EXISTS(SELECT 1 FROM conversations c CROSS JOIN latest u \
         WHERE c.id=?1 AND c.owner_id='local' AND c.archived_at IS NULL AND c.context_model IS NOT NULL \
           AND u.provider=?2 AND u.model=?3 AND u.context_tokens > ?4 * ?6 / 100.0 \
           AND julianday(u.measured_at)<=julianday(?5) \
           AND (c.context_compacted_at IS NULL OR julianday(u.measured_at)>julianday(c.context_compacted_at)) \
           AND (SELECT MAX(at) FROM activity)<=julianday(?5) \
           AND NOT EXISTS(SELECT 1 FROM runtime_runs WHERE (conversation_id=?1 OR session_id=?1) AND state NOT IN ('completed','failed','aborted')))",
    ))
    .bind(conversation_id).bind(provider).bind(model).bind(limit as i64)
    .bind((now-Duration::minutes(i64::from(settings.idle_minutes))).to_rfc3339())
    .bind(i64::from(settings.context_threshold_percent)).fetch_one(connection).await?)
}
