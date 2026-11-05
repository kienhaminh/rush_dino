use std::collections::{BTreeMap, HashSet};

use rushdino_common::{AppError, Result};
use sqlx::{Row, Sqlite, Transaction};

use super::{parse_time, Bucket, Conversation, Totals, Window};

#[derive(Default)]
pub(super) struct Accumulator {
    pub totals: Totals,
    pub priced_calls: i64,
    participants: HashSet<(i64, i64)>,
    responses: Vec<f64>,
    queues: Vec<f64>,
    processing: Vec<f64>,
    delivery: Vec<f64>,
}

impl Accumulator {
    pub fn finish(mut self) -> Totals {
        self.totals.active_participants = self.participants.len() as i64;
        self.totals.avg_response_ms = average(&self.responses);
        self.responses.sort_by(f64::total_cmp);
        self.totals.p95_response_ms = (!self.responses.is_empty())
            .then(|| self.responses[(self.responses.len() * 95).div_ceil(100) - 1]);
        self.totals.avg_queue_ms = average(&self.queues);
        self.totals.avg_processing_ms = average(&self.processing);
        self.totals.avg_delivery_ms = average(&self.delivery);
        if self.priced_calls == 0 && self.totals.unpriced_calls + self.totals.subscription_calls > 0
        {
            self.totals.estimated_cost_usd = None;
        } else {
            self.totals.estimated_cost_usd.get_or_insert(0.0);
        }
        self.totals
    }
}

fn average(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

pub(super) struct ConversationData {
    pub row: Conversation,
    pub metrics: Accumulator,
    error_at: Option<String>,
}

pub(super) type Conversations = BTreeMap<String, ConversationData>;

pub(super) async fn conversations(
    tx: &mut Transaction<'_, Sqlite>,
    filter: Option<&str>,
) -> Result<Conversations> {
    let rows = sqlx::query(
        "SELECT c.id, COALESCE(NULLIF(c.title,''), b.title, 'Telegram') AS title, b.kind, \
         (SELECT MAX(u.created_at) FROM telegram_updates u WHERE u.conversation_id=c.id \
          AND u.text IS NOT NULL AND u.state!='ignored') AS last_received_at, \
         (SELECT MAX(COALESCE(o.sent_at,o.updated_at)) FROM telegram_outbox o WHERE \
          o.bot_id=b.bot_id AND o.chat_id=b.chat_id \
          AND COALESCE(o.message_thread_id,0)=b.thread_id AND o.state='sent') AS last_sent_at \
         FROM conversations c JOIN ( \
           SELECT conversation_id,bot_id,chat_id,0 AS thread_id,'private' AS kind,NULL AS title \
           FROM telegram_chat_bindings UNION ALL \
           SELECT conversation_id,bot_id,chat_id,thread_id,CASE WHEN thread_id=0 THEN 'group' ELSE 'topic' END,title \
           FROM telegram_group_bindings) b ON b.conversation_id=c.id \
         WHERE c.source='telegram' AND (?1 IS NULL OR c.id=?1)"
    ).bind(filter).fetch_all(&mut **tx).await?;
    if filter.is_some() && rows.is_empty() {
        return Err(AppError::NotFound("Telegram conversation".into()));
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            let id: String = row.get("id");
            let data = ConversationData {
                row: Conversation {
                    id: id.clone(),
                    title: row.get("title"),
                    kind: row.get("kind"),
                    last_received_at: row.get("last_received_at"),
                    last_sent_at: row.get("last_sent_at"),
                    last_error: None,
                    totals: Totals::default(),
                },
                metrics: Accumulator::default(),
                error_at: None,
            };
            (id, data)
        })
        .collect())
}

pub(super) fn scope_filter(conversations: &Conversations) -> Option<String> {
    (conversations.len() == 1).then(|| conversations.keys().next().unwrap().clone())
}

pub(super) async fn updates(
    tx: &mut Transaction<'_, Sqlite>,
    window: &Window,
    conversations: &mut Conversations,
    total: &mut Accumulator,
    buckets: &mut BTreeMap<String, Bucket>,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT u.conversation_id,u.bot_id,u.user_id,u.state,u.created_at,u.response_reason, \
         r.state AS runtime_state FROM telegram_updates u \
         LEFT JOIN runtime_runs r ON r.id=u.run_id \
         WHERE u.text IS NOT NULL AND u.state!='ignored' \
         AND (?1 IS NULL OR u.conversation_id=?1) AND \
         ((julianday(u.created_at)>=julianday(?2) AND julianday(u.created_at)<=julianday(?3)) \
          OR u.state IN ('received','dispatching','running','observing'))",
    )
    .bind(scope_filter(conversations))
    .bind(window.since.to_rfc3339())
    .bind(window.now.to_rfc3339())
    .fetch_all(&mut **tx)
    .await?;
    for row in rows {
        let Some(id) = row.get::<Option<String>, _>("conversation_id") else {
            continue;
        };
        let Some(conversation) = conversations.get_mut(&id) else {
            continue;
        };
        let created: String = row.get("created_at");
        let in_window = window.contains(&created);
        let state: String = row.get("state");
        let reason: Option<String> = row.get("response_reason");
        let runtime: Option<String> = row.get("runtime_state");
        let bot_id: i64 = row.get("bot_id");
        let user_id: Option<i64> = row.get("user_id");
        for metrics in [&mut *total, &mut conversation.metrics] {
            if in_window {
                metrics.totals.received_messages += 1;
                if let Some(user) = user_id {
                    metrics.participants.insert((bot_id, user));
                }
                metrics.totals.failed_runs += i64::from(state == "failed");
                match reason.as_deref() {
                    Some("silent") => metrics.totals.silent_turns += 1,
                    Some("cooldown") => metrics.totals.cooldown_skips += 1,
                    Some("mentions_only") => metrics.totals.mentions_only_skips += 1,
                    _ => {}
                }
            }
            if matches!(
                state.as_str(),
                "received" | "dispatching" | "running" | "observing"
            ) {
                match runtime.as_deref() {
                    Some("awaiting_approval") => metrics.totals.awaiting_approval += 1,
                    Some("awaiting_input") => metrics.totals.awaiting_input += 1,
                    _ => metrics.totals.running_runs += 1,
                }
            }
        }
        if in_window {
            conversation.metrics.totals.active_conversations = 1;
            if let Some(bucket) = window.bucket(buckets, &created) {
                bucket.received_messages += 1;
            }
        }
    }
    Ok(())
}

pub(super) fn elapsed(start: Option<&str>, end: Option<&str>) -> Option<f64> {
    let milliseconds = (parse_time(end?)? - parse_time(start?)?).num_milliseconds();
    (milliseconds >= 0).then_some(milliseconds as f64)
}

pub(super) async fn replies(
    tx: &mut Transaction<'_, Sqlite>,
    window: &Window,
    conversations: &mut Conversations,
    total: &mut Accumulator,
    buckets: &mut BTreeMap<String, Bucket>,
) -> Result<()> {
    let mut rows = sqlx::query(
        "SELECT u.conversation_id,u.created_at AS received_at,u.dispatched_at, \
         MIN(o.created_at) AS enqueued_at,MAX(o.sent_at) AS sent_at, \
         MAX(COALESCE(o.sent_at,o.updated_at)) AS finished_at, \
         SUM(o.state IN ('pending','sending')) AS pending,SUM(o.state='cancelled') AS cancelled,SUM(o.state='uncertain') AS unconfirmed, \
         SUM(o.state='sent')=COUNT(*) AS all_sent,MAX(o.is_proactive) AS proactive, \
         MAX(CASE WHEN o.state IN ('pending','sending') THEN o.attempts ELSE 0 END) AS attempts, \
         MAX(o.updated_at) AS error_at, \
         (SELECT e.last_error FROM telegram_outbox e WHERE e.bot_id=o.bot_id \
           AND e.update_id=o.update_id AND e.kind=o.kind AND e.last_error IS NOT NULL \
           ORDER BY julianday(e.updated_at) DESC,e.sequence DESC LIMIT 1) AS last_error, \
         SUM(o.sent_at IS NOT NULL)=COUNT(*) AS measured \
         FROM telegram_outbox o JOIN telegram_updates u ON u.bot_id=o.bot_id AND u.update_id=o.update_id \
         WHERE (o.kind='result' OR (o.state='uncertain' AND o.kind NOT LIKE 'notification:%')) AND (?1 IS NULL OR u.conversation_id=?1) \
         GROUP BY o.bot_id,o.update_id,o.kind \
         HAVING julianday(MAX(COALESCE(o.sent_at,o.updated_at)))>=julianday(?2) OR SUM(o.state IN ('pending','sending','uncertain'))>0"
    ).bind(scope_filter(conversations)).bind(window.since.to_rfc3339()).fetch_all(&mut **tx).await?;
    rows.extend(sqlx::query(
        "SELECT n.conversation_id,n.created_at AS received_at,NULL AS dispatched_at, \
         MIN(o.created_at) AS enqueued_at,MAX(o.sent_at) AS sent_at, \
         MAX(COALESCE(o.sent_at,o.updated_at)) AS finished_at, \
         SUM(o.state IN ('pending','sending')) AS pending,SUM(o.state='cancelled') AS cancelled,SUM(o.state='uncertain') AS unconfirmed, \
         SUM(o.state='sent')=COUNT(*) AS all_sent,1 AS proactive, \
         MAX(CASE WHEN o.state IN ('pending','sending') THEN o.attempts ELSE 0 END) AS attempts,MAX(o.updated_at) AS error_at, \
         (SELECT e.last_error FROM telegram_outbox e WHERE e.bot_id=o.bot_id AND e.kind=o.kind \
          AND e.last_error IS NOT NULL ORDER BY julianday(e.updated_at) DESC,e.sequence DESC LIMIT 1) AS last_error, \
         SUM(o.sent_at IS NOT NULL)=COUNT(*) AS measured \
         FROM telegram_outbox o JOIN user_notifications n ON o.kind='notification:'||n.id \
         WHERE (?1 IS NULL OR n.conversation_id=?1) GROUP BY o.bot_id,n.id \
         HAVING julianday(MAX(COALESCE(o.sent_at,o.updated_at)))>=julianday(?2) OR SUM(o.state IN ('pending','sending','uncertain'))>0"
    ).bind(scope_filter(conversations)).bind(window.since.to_rfc3339()).fetch_all(&mut **tx).await?);
    for row in rows {
        let Some(id) = row.get::<Option<String>, _>("conversation_id") else {
            continue;
        };
        let Some(conversation) = conversations.get_mut(&id) else {
            continue;
        };
        let pending: i64 = row.get("pending");
        let cancelled: i64 = row.get("cancelled");
        let unconfirmed: i64 = row.get("unconfirmed");
        let sent: bool = row.get("all_sent");
        let proactive: bool = row.get("proactive");
        let attempts: i64 = row.get("attempts");
        let finished: String = row.get("finished_at");
        let in_window = window.contains(&finished);
        let last_error: Option<String> = row.get("last_error");
        let error_at: String = row.get("error_at");
        if last_error.is_some()
            && conversation.error_at.as_deref().and_then(parse_time) <= parse_time(&error_at)
        {
            conversation.row.last_error = last_error;
            conversation.error_at = Some(error_at);
        }
        let measured: bool = row.get("measured");
        let received: String = row.get("received_at");
        let dispatched: Option<String> = row.get("dispatched_at");
        let enqueued: String = row.get("enqueued_at");
        let sent_at: Option<String> = row.get("sent_at");
        for metrics in [&mut *total, &mut conversation.metrics] {
            metrics.totals.unconfirmed_replies += i64::from(unconfirmed > 0);
            metrics.totals.pending_replies += i64::from(pending > 0 && unconfirmed == 0);
            metrics.totals.retrying_replies +=
                i64::from(pending > 0 && unconfirmed == 0 && attempts > 0);
            if in_window {
                metrics.totals.cancelled_replies += i64::from(cancelled > 0);
                if sent {
                    metrics.totals.replies += 1;
                    metrics.totals.proactive_replies += i64::from(proactive);
                    metrics.totals.direct_replies += i64::from(!proactive);
                    if measured {
                        if let Some(ms) = elapsed(Some(&received), sent_at.as_deref()) {
                            metrics.responses.push(ms);
                        }
                        if let Some(ms) = elapsed(Some(&received), dispatched.as_deref()) {
                            metrics.queues.push(ms);
                        }
                        if let Some(ms) = elapsed(dispatched.as_deref(), Some(&enqueued)) {
                            metrics.processing.push(ms);
                        }
                        if let Some(ms) = elapsed(Some(&enqueued), sent_at.as_deref()) {
                            metrics.delivery.push(ms);
                        }
                    }
                }
            }
        }
        if in_window && sent {
            conversation.metrics.totals.active_conversations = 1;
            if let Some(bucket) = window.bucket(buckets, &finished) {
                bucket.replies += 1;
            }
        }
    }
    Ok(())
}
