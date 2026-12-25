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
), latest AS (SELECT * FROM measurements ORDER BY unixepoch(measured_at, 'subsec') DESC LIMIT 1)";

pub(crate) async fn measurement(
    connection: &mut SqliteConnection,
    id: &str,
) -> Result<Option<ContextMeasurement>> {
    let row = sqlx::query(&format!("{MEASUREMENTS} SELECT provider,model,(SELECT r.fallback_profile_id FROM runtime_runs r WHERE (r.conversation_id=?1 OR r.session_id=?1) AND r.provider=latest.provider AND r.model=latest.model AND unixepoch(r.created_at,'subsec')<=unixepoch(latest.measured_at,'subsec') ORDER BY unixepoch(r.created_at,'subsec') DESC LIMIT 1) AS profile_id FROM latest"))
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
    if !settings.enabled {
        return Ok(false);
    }
    let pending = sqlx::query(
        "SELECT queue_key,to_agent FROM bot_messages WHERE state IN ('pending','processing')",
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
           SELECT unixepoch(created_at,'subsec') AS at FROM messages WHERE conversation_id=?1 \
           UNION ALL SELECT unixepoch(updated_at,'subsec') FROM runtime_runs WHERE conversation_id=?1 OR session_id=?1 \
         ) \
         SELECT EXISTS(SELECT 1 FROM conversations c CROSS JOIN latest u \
         WHERE c.id=?1 AND c.owner_id='local' AND c.archived_at IS NULL AND c.context_model IS NOT NULL \
           AND u.provider=?2 AND u.model=?3 AND u.context_tokens > ?4 * ?6 / 100.0 \
           AND unixepoch(u.measured_at,'subsec')<=unixepoch(?5,'subsec') \
           AND (c.context_compacted_at IS NULL OR unixepoch(u.measured_at,'subsec')>unixepoch(c.context_compacted_at,'subsec')) \
           AND (SELECT MAX(at) FROM activity)<=unixepoch(?5,'subsec') \
           AND NOT EXISTS(SELECT 1 FROM runtime_runs WHERE (conversation_id=?1 OR session_id=?1) AND state NOT IN ('completed','failed','aborted')))",
    ))
    .bind(conversation_id).bind(provider).bind(model).bind(limit as i64)
    .bind((now-Duration::minutes(i64::from(settings.idle_minutes))).to_rfc3339())
    .bind(i64::from(settings.context_threshold_percent)).fetch_one(connection).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn idle_inbox_conversation_is_eligible_only_when_no_messages_are_pending() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let conv = "inbox-peer-1@desktop";
        let old = (Utc::now() - Duration::minutes(90)).to_rfc3339();
        sqlx::query(
            "INSERT INTO conversations (id, title, kind, source, owner_id, context_model, created_at, updated_at) \
             VALUES (?1, 'peer: inbox', 'agent', 'agent', 'local', 'openai/gpt-5', ?2, ?2)",
        )
        .bind(conv)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, created_at) \
             VALUES ('m-old', ?1, 'user', 'Earlier context', ?2)",
        )
        .bind(conv)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO usage_metrics (conversation_id, provider, model, prompt_tokens, completion_tokens, total_tokens, context_tokens, created_at) \
             VALUES (?1, 'openai', 'gpt-5', 50000, 1000, 51000, 50000, ?2)",
        )
        .bind(conv)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();

        let settings = rushdino_common::config::AutoCompactionConfig {
            enabled: true,
            idle_minutes: 30,
            context_threshold_percent: 40,
        };
        let mut conn = pool.acquire().await.unwrap();
        assert!(eligible(
            &mut conn,
            conv,
            "openai",
            "gpt-5",
            100_000,
            Utc::now(),
            &settings
        )
        .await
        .unwrap());

        sqlx::query(
            "INSERT INTO bot_messages (id, from_agent, to_agent, content, state, queue_key, created_at) \
             VALUES ('m-pending', 'operator', 'peer-1', 'hi', 'pending', 'peer-1@desktop', ?1)",
        )
        .bind(&old)
        .execute(&mut *conn)
        .await
        .unwrap();
        assert!(!eligible(
            &mut conn,
            conv,
            "openai",
            "gpt-5",
            100_000,
            Utc::now(),
            &settings
        )
        .await
        .unwrap());
    }
}
