//! Bot work intervals reconstructed from persisted request traces.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rushdino_security::SecretRedactor;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::tracing::usage::USAGE_SPANS;

mod channel;
pub use channel::{ChannelOutcome, TaskChannel};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTrace {
    pub trace_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<TaskChannel>,
    #[serde(skip)]
    source: Option<channel::Source>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub agent_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<TaskChannel>,
    pub started_at: String,
    pub duration_ms: Option<i64>,
    pub status: String,
    pub total_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub traces: Vec<TaskTrace>,
    pub feedback: String,
    pub signals: Vec<String>,
    pub ended_at: String,
}

struct Interval {
    task: BotTask,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

#[derive(Default)]
struct Usage {
    tokens: Option<i64>,
    cost: Option<i64>,
    unpriced: bool,
}

fn timestamp(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|v| v.with_timezone(&Utc))
}

fn title(excerpt: Option<String>) -> String {
    let text = excerpt.unwrap_or_default();
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return "Bot work".to_owned();
    }
    let mut chars = compact.chars();
    let short: String = chars.by_ref().take(100).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

fn status(run: Option<&str>, span: &str, failure: Option<&str>, ended: bool) -> &'static str {
    match run {
        Some("completed") => "completed",
        Some("failed") => "failed",
        Some("aborted") => "aborted",
        Some("running") => "running",
        Some("queued" | "awaiting_approval" | "awaiting_input") => "waiting",
        Some("blocked") => "blocked",
        Some(_) => "unknown",
        None if ended && matches!(failure, Some("cancelled" | "killed")) => "aborted",
        None if ended && span == "ok" => "completed",
        None if ended && span == "error" => "failed",
        // A root without an end is not proof the process is still alive.
        None => "unknown",
    }
}

fn rank(status: &str) -> u8 {
    match status {
        "running" => 7,
        "blocked" => 6,
        "waiting" => 5,
        "failed" => 4,
        "aborted" => 3,
        "unknown" => 2,
        _ => 1,
    }
}

pub async fn recent(
    pool: &SqlitePool,
    since: &str,
    agent_id: &str,
    redactor: &SecretRedactor,
) -> rushdino_common::Result<Vec<BotTask>> {
    let mut tasks = intervals(pool, since, agent_id, None).await?;
    channel::enrich(pool, agent_id, &mut tasks, redactor).await?;
    Ok(tasks)
}

async fn intervals(
    pool: &SqlitePool,
    since: &str,
    agent_id: &str,
    changed: Option<&HashSet<String>>,
) -> rushdino_common::Result<Vec<BotTask>> {
    // Group first, then apply the time window. A task can begin before midnight and
    // continue after it. Older peer runs used an unrelated runtime trace ID.
    let mut tx = pool.begin().await?;
    // Read-time recovery must not change which tasks Dreaming can learn from.
    let (spans, owner) = if changed.is_none() {
        (USAGE_SPANS, "usage_agent_id")
    } else {
        ("SELECT * FROM trace_spans", "agent_id")
    };
    let rows = sqlx::query(&format!(
        "WITH roots AS ( \
            SELECT trace_id, conversation_id, substr(input_excerpt, 1, 300) AS title, started_at, ended_at, status, failure_class, \
              CASE WHEN json_valid(attributes_json) THEN json_extract(attributes_json, '$.messageId') END AS message_id \
            FROM ({spans}) WHERE kind = 'request' AND parent_span_id IS NULL AND {owner} = ?1 \
         ) SELECT s.*, r.id AS run_id, r.state AS run_state, r.completed_at AS run_end, \
            COALESCE(m.created_at, r.created_at, s.started_at) AS arrival \
         FROM roots s LEFT JOIN agent_messages m ON m.id = s.message_id \
         LEFT JOIN runtime_runs r ON r.id = COALESCE( \
           (SELECT x.id FROM runtime_runs x WHERE x.trace_id = s.trace_id ORDER BY x.created_at DESC LIMIT 1), \
           (SELECT p.run_id FROM peer_inbox_runs p WHERE p.message_id = s.message_id)) \
         ORDER BY julianday(arrival), julianday(s.started_at), s.trace_id",
    )).bind(agent_id).fetch_all(&mut *tx).await?;
    let now = Utc::now();
    let mut intervals: Vec<Interval> = Vec::new();
    for row in rows {
        let started_at: String = row.get("started_at");
        let Some(start) = timestamp(&started_at) else {
            continue;
        };
        let arrival = timestamp(row.get("arrival")).unwrap_or(start).min(start);
        let span_end: Option<&str> = row.get("ended_at");
        let state = status(
            row.get("run_state"),
            row.get("status"),
            row.get("failure_class"),
            span_end.is_some(),
        );
        let end = if matches!(state, "running" | "waiting" | "blocked") {
            now
        } else {
            row.get::<Option<&str>, _>("run_end")
                .or(span_end)
                .and_then(timestamp)
                .unwrap_or(start)
        }
        .max(start);
        let trace = TaskTrace {
            trace_id: row.get("trace_id"),
            title: title(row.get("title")),
            channel: None,
            source: if changed.is_none() {
                channel::Source::from_row(&row, state)
            } else {
                None
            },
        };
        // The bot stays awake while a pending request waits for a free execution lane.
        if let Some(current) = intervals.last_mut().filter(|task| arrival <= task.end) {
            current.end = current.end.max(end);
            if start < current.start {
                current.start = start;
                current.task.started_at = started_at;
            }
            if rank(state) > rank(&current.task.status) {
                current.task.status = state.to_owned();
            }
            current.task.traces.push(trace);
        } else {
            intervals.push(Interval {
                start,
                end,
                task: BotTask {
                    agent_id: agent_id.to_owned(),
                    title: trace.title.clone(),
                    channel: None,
                    started_at,
                    duration_ms: None,
                    status: state.to_owned(),
                    total_tokens: None,
                    cost_usd: None,
                    traces: vec![trace],
                    feedback: "unknown".to_owned(),
                    signals: Vec::new(),
                    ended_at: String::new(),
                },
            });
        }
    }
    let since = timestamp(since);
    let mut tasks: Vec<_> = intervals
        .into_iter()
        .rev()
        .filter(|i| since.is_none_or(|cutoff| i.end >= cutoff))
        .filter(|i| {
            changed.is_none_or(|ids| i.task.traces.iter().any(|t| ids.contains(&t.trace_id)))
        })
        .take(if changed.is_some() { usize::MAX } else { 50 })
        .map(|mut i| {
            if i.task.status != "unknown" {
                i.task.duration_ms = Some((i.end - i.start).num_milliseconds());
            }
            i.task.ended_at = i.end.to_rfc3339();
            i.task
        })
        .collect();
    if tasks.is_empty() {
        return Ok(tasks);
    }

    // Only fetch usage for the visible tasks. Each trace can contribute at most once.
    let ids: Vec<_> = tasks
        .iter()
        .flat_map(|t| t.traces.iter().map(|r| &r.trace_id))
        .collect();
    let trace_ids = serde_json::json!(ids).to_string();
    let calls = sqlx::query(&format!(
        "SELECT trace_id, prompt_tokens, completion_tokens, cost_micro_usd, provider, model \
         FROM ({spans}) WHERE trace_id IN (SELECT value FROM json_each(?1)) \
         AND {owner} = ?2 AND kind = 'llm_call'",
    ))
    .bind(&trace_ids)
    .bind(agent_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut usage: HashMap<String, Usage> = HashMap::new();
    for row in calls {
        let entry = usage.entry(row.get("trace_id")).or_default();
        let prompt: Option<i64> = row.get("prompt_tokens");
        let completion: Option<i64> = row.get("completion_tokens");
        let tokens = prompt.unwrap_or(0) + completion.unwrap_or(0);
        if prompt.is_some() || completion.is_some() {
            *entry.tokens.get_or_insert(0) += tokens;
        }
        let cost: Option<i64> = row.get("cost_micro_usd");
        if let Some(cost) = cost.filter(|&c| {
            c != 0
                || tokens == 0
                || rushdino_common::pricing::has_price(
                    row.get::<Option<&str>, _>("provider").unwrap_or_default(),
                    row.get::<Option<&str>, _>("model").unwrap_or_default(),
                )
        }) {
            *entry.cost.get_or_insert(0) += cost;
        } else {
            entry.unpriced = true;
        }
    }
    for task in &mut tasks {
        let mut cost = 0;
        let mut priced = false;
        let mut missing = false;
        for trace in &task.traces {
            if let Some(u) = usage.remove(&trace.trace_id) {
                if let Some(n) = u.tokens {
                    *task.total_tokens.get_or_insert(0) += n;
                }
                if let Some(n) = u.cost {
                    cost += n;
                    priced = true;
                }
                missing |= u.unpriced;
            }
        }
        task.cost_usd = (priced && !missing).then_some(cost as f64 / 1_000_000.0);
    }
    if changed.is_some() {
        return Ok(tasks);
    }
    // Enrich all visible tasks together. An unfinished interval may have grown since collection.
    let diagnostics = sqlx::query(
        "SELECT t.task_id,t.feedback,t.trace_ids,s.detector FROM dream_tasks t
         LEFT JOIN dream_task_signals s ON t.task_id=s.task_id AND s.detector<>'exploration'
         WHERE t.task_id IN (SELECT value FROM json_each(?1)) AND t.agent_id=?2
         GROUP BY t.task_id,s.detector ORDER BY t.task_id,s.detector",
    )
    .bind(&trace_ids)
    .bind(agent_id)
    .fetch_all(pool)
    .await?;
    let mut by_task: HashMap<String, &mut BotTask> = tasks
        .iter_mut()
        .filter_map(|t| Some((t.traces.first()?.trace_id.clone(), t)))
        .collect();
    for row in diagnostics {
        let Some(task) = by_task.get_mut(row.get::<&str, _>("task_id")) else {
            continue;
        };
        let Ok(stored) = serde_json::from_str::<Vec<String>>(row.get("trace_ids")) else {
            continue;
        };
        if !stored.iter().eq(task.traces.iter().map(|r| &r.trace_id)) {
            continue;
        }
        task.feedback = row.get("feedback");
        if let Some(d) = row.get::<Option<String>, _>("detector") {
            task.signals.push(d);
        }
    }
    Ok(tasks)
}

/// An inbox trace must name its original receipt and match the exact target and queue.
/// Local delegation is eligible for operational signals only. User feedback still needs
/// Gatherer's independent operator verification.
async fn inbox_owner(
    pool: &SqlitePool,
    trace: &str,
    lane: &str,
    agent: &str,
) -> rushdino_common::Result<bool> {
    let row = sqlx::query(
        "SELECT a.queue_key,a.root_chat_conversation_id root,a.from_agent,c.source,c.owner_id
         FROM trace_spans s JOIN agent_messages a ON a.id=CASE WHEN json_valid(s.attributes_json)
             THEN json_extract(s.attributes_json,'$.messageId') END
         JOIN trace_message_links l ON l.message_id='inbox-user:'||a.id AND l.trace_id=s.trace_id
             AND l.conversation_id=s.conversation_id
         LEFT JOIN conversations c ON c.id=a.root_chat_conversation_id AND c.kind='user'
         WHERE s.kind='request' AND s.parent_span_id IS NULL AND s.trace_id=?1
           AND s.agent_id=?2 AND s.conversation_id=?3 AND a.to_agent=?2
           AND a.loop_id IS NULL AND a.kind='request' AND a.reply_to_message_id IS NULL
           AND coalesce(a.outside_sources_json,'[]')='[]'
           AND (a.from_agent='operator' OR EXISTS(SELECT 1 FROM bots b WHERE b.id=a.from_agent))",
    )
    .bind(trace)
    .bind(agent)
    .bind(lane)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else { return Ok(false) };
    let root = row.get::<Option<&str>, _>("root");
    if let Some(id) = root {
        let source = row.get::<Option<&str>, _>("source");
        let local = row.get::<Option<&str>, _>("owner_id") == Some("local");
        let direct =
            source == Some("telegram_dm") && rushdino_agent::operator_chat::is_dm(agent, id);
        let delegated = row.get::<&str, _>("from_agent") != "operator"
            && matches!(source, Some("desktop" | "session" | "desktop_peer"));
        if !(local && (direct || delegated)) {
            return Ok(false);
        }
    }
    let expected = rushdino_agent::agent_message_store::inbox_queue_key(agent, root);
    Ok(row.get::<Option<&str>, _>("queue_key") == Some(&expected)
        && rushdino_agent::agent_message_store::inbox_conversation_id(agent, &expected) == lane)
}

#[cfg(test)]
async fn collect(pool: &SqlitePool) -> rushdino_common::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO dream_task_refresh(trace_id) SELECT trace_id FROM trace_spans WHERE kind='request'")
        .execute(pool).await?;
    collect_pending(pool, i64::MAX).await
}

/// Group the full retained wake interval, then process only changed work. The UI's
/// 50-row display limit never truncates collection or late operator feedback.
pub(super) async fn collect_pending(pool: &SqlitePool, ticket: i64) -> rushdino_common::Result<()> {
    // Privacy can change after collection, even after a task leaves the rolling window.
    sqlx::query("DELETE FROM dream_tasks WHERE EXISTS (SELECT 1 FROM json_each(dream_tasks.trace_ids) t JOIN trace_message_links l ON l.trace_id=t.value JOIN messages reply ON reply.id=l.message_id JOIN messages prior ON prior.conversation_id=reply.conversation_id AND prior.role='user' AND prior.rowid=(SELECT MAX(p.rowid) FROM messages p WHERE p.conversation_id=reply.conversation_id AND p.role='user' AND p.rowid<=reply.rowid) JOIN private_instruction_sources p ON p.message_id=CASE WHEN prior.id GLOB 'inbox-user:*' THEN substr(prior.id,12) ELSE prior.id END)")
        .execute(pool).await?;
    sqlx::query("DELETE FROM dream_tasks WHERE EXISTS (SELECT 1 FROM json_each(dream_tasks.observation_ids) o WHERE NOT EXISTS (SELECT 1 FROM shareable_observations s WHERE s.id=o.value))")
        .execute(pool).await?;
    let changed: Vec<(String,String)> = sqlx::query_as(
        "SELECT s.agent_id,s.trace_id FROM dream_task_refresh q JOIN trace_spans s ON s.trace_id=q.trace_id
         WHERE q.ticket<=?1 AND s.kind='request' AND s.parent_span_id IS NULL AND s.agent_id IS NOT NULL")
        .bind(ticket).fetch_all(pool).await?;
    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    let mut agents: HashMap<String, HashSet<String>> = HashMap::new();
    for (bot, trace) in changed {
        agents.entry(bot).or_default().insert(trace);
    }
    for (agent, ids) in agents {
        for task in intervals(pool, "", &agent, Some(&ids))
            .await?
            .into_iter()
            .rev()
        {
            if task.traces.is_empty() {
                continue;
            }
            let ids: Vec<&str> = task.traces.iter().map(|t| t.trace_id.as_str()).collect();
            let ids_json = serde_json::json!(ids).to_string();
            if !matches!(task.status.as_str(), "completed" | "failed" | "aborted") {
                sqlx::query("DELETE FROM dream_tasks WHERE agent_id=?1 AND EXISTS (SELECT 1 FROM json_each(dream_tasks.trace_ids) old JOIN json_each(?2) current ON old.value=current.value)")
                    .bind(&agent).bind(&ids_json).execute(pool).await?;
                continue;
            }
            // Reject a whole interval if any root lacks direct operator ownership or includes
            // an explicitly private instruction. Never derive evidence from outside channels.
            let roots = sqlx::query(
                "SELECT s.trace_id,s.conversation_id,c.kind,c.source,c.owner_id \
                FROM trace_spans s LEFT JOIN conversations c ON c.id=s.conversation_id \
                WHERE s.trace_id IN (SELECT value FROM json_each(?1)) AND s.kind='request' \
                AND s.parent_span_id IS NULL AND s.agent_id=?2",
            )
            .bind(&ids_json)
            .bind(&agent)
            .fetch_all(pool)
            .await?;
            if roots.len() != ids.len() {
                continue;
            }
            let mut allowed = true;
            for root in &roots {
                let conv: Option<&str> = root.get("conversation_id");
                let kind: Option<&str> = root.get("kind");
                let source: Option<&str> = root.get("source");
                let owner: Option<&str> = root.get("owner_id");
                let attributed = match (conv, kind, source, owner) {
                    (Some(_), Some("user"), Some("desktop" | "session"), Some("local")) => {
                        agent == main_id
                    }
                    (Some(id), Some("user"), Some("desktop_peer"), Some("local")) => {
                        id.strip_prefix("desktop-peer:") == Some(agent.as_str())
                    }
                    (Some(id), Some("user"), Some("telegram_dm"), Some("local")) => {
                        rushdino_agent::operator_chat::is_dm(&agent, id)
                    }
                    (Some(id), Some("agent"), Some("agent"), Some("local")) => {
                        inbox_owner(pool, root.get("trace_id"), id, &agent).await?
                    }
                    _ => false,
                };
                let linked_user: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM trace_message_links l JOIN messages m ON m.id=l.message_id AND m.conversation_id=l.conversation_id WHERE l.trace_id=?1 AND l.conversation_id=?2 AND m.role='user')")
                    .bind(root.get::<&str,_>("trace_id")).bind(conv).fetch_one(pool).await?;
                let private: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM trace_message_links l \
                    JOIN messages reply ON reply.id=l.message_id \
                    JOIN messages prior ON prior.conversation_id=reply.conversation_id AND prior.role='user' \
                      AND prior.rowid=(SELECT MAX(p.rowid) FROM messages p WHERE p.conversation_id=reply.conversation_id AND p.role='user' AND p.rowid<=reply.rowid) \
                    JOIN private_instruction_sources p ON p.message_id=CASE WHEN prior.id GLOB 'inbox-user:*' THEN substr(prior.id,12) ELSE prior.id END \
                    WHERE l.trace_id=?1)")
                    .bind(root.get::<&str,_>("trace_id")).fetch_one(pool).await?;
                if !attributed || !linked_user || private {
                    allowed = false;
                    break;
                }
            }
            if !allowed {
                sqlx::query("DELETE FROM dream_tasks WHERE agent_id=?1 AND EXISTS (SELECT 1 FROM json_each(dream_tasks.trace_ids) old JOIN json_each(?2) current ON old.value=current.value)")
                    .bind(&agent).bind(&ids_json).execute(pool).await?;
                continue;
            }
            let observations: Vec<String> = sqlx::query_scalar("SELECT DISTINCT o.id FROM shareable_observations o \
                JOIN trace_message_links l ON l.message_id=json_extract(o.evidence_json,'$.messageId') \
                WHERE l.trace_id IN (SELECT value FROM json_each(?1)) AND json_valid(o.evidence_json) \
                AND json_extract(o.evidence_json,'$.conversationId')=l.conversation_id \
                AND o.provenance IN ('user','system') AND (o.provenance<>'user' OR EXISTS (SELECT 1 FROM messages u \
                    WHERE u.id=json_extract(o.evidence_json,'$.userMessageId') AND u.conversation_id=l.conversation_id AND u.role='user')) \
                ORDER BY o.sequence LIMIT 500")
                .bind(&ids_json).fetch_all(pool).await?;
            let store = rushdino_agent::observations::ObservationStore::new(pool.clone().into());
            let mut observation_ids = Vec::new();
            let mut feedback = "unknown";
            for obs in store.by_ids(&observations).await? {
                if super::routing::observation_owner(pool, &obs)
                    .await?
                    .as_deref()
                    != Some(&agent)
                {
                    continue;
                }
                if obs.provenance == rushdino_agent::observations::Provenance::User {
                    match obs.kind {
                        rushdino_agent::observations::ObservationKind::Correction => {
                            feedback = "correction"
                        }
                        rushdino_agent::observations::ObservationKind::Feedback
                            if feedback == "unknown" =>
                        {
                            feedback = "follow_up"
                        }
                        _ => {}
                    }
                }
                observation_ids.push(obs.id);
            }
            let spans = sqlx::query("SELECT kind,name,status,failure_class,input_excerpt,attributes_json,model \
                FROM trace_spans WHERE trace_id IN (SELECT value FROM json_each(?1)) AND agent_id=?2 \
                AND kind IN ('tool_call','llm_call') ORDER BY julianday(started_at),span_id LIMIT 10000")
                .bind(&ids_json).bind(&agent).fetch_all(pool).await?;
            let mut counts = std::collections::BTreeMap::<(String, String), i64>::new();
            let mut tools = std::collections::BTreeSet::new();
            let mut failed = HashMap::<String, Vec<String>>::new();
            let mut models = HashSet::new();
            for span in spans {
                let kind: &str = span.get("kind");
                if kind == "llm_call" {
                    let attrs = span
                        .get::<Option<&str>, _>("attributes_json")
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
                    let purpose = attrs.as_ref().and_then(|v| v["purpose"].as_str());
                    if matches!(
                        purpose,
                        None | Some("chat" | "tool_loop" | "inbox" | "delegation")
                    ) {
                        models.insert(span.get::<Option<String>, _>("model").unwrap_or_default());
                    }
                    if purpose == Some("compaction") {
                        *counts
                            .entry(("context_compaction".into(), "compaction".into()))
                            .or_default() += 1;
                    }
                    continue;
                }
                let name: &str = span.get("name");
                let name_hash = rushdino_common::digest::sha256_hex(name.as_bytes());
                tools.insert(name_hash);
                let args = span
                    .get::<Option<&str>, _>("input_excerpt")
                    .filter(|a| !a.is_empty());
                let key = args.map(|a| rushdino_common::digest::sha256_null_delimited(&[name, a]));
                if let Some(key) = &key {
                    let detector = if matches!(name, "read" | "memory") {
                        "repeated_read"
                    } else {
                        "repeated_tool_call"
                    };
                    *counts.entry((detector.into(), key.clone())).or_default() += 1;
                }
                let attributes = span
                    .get::<Option<&str>, _>("attributes_json")
                    .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok());
                let status = span.get::<&str, _>("status");
                if status == "error" {
                    let class = attributes
                        .as_ref()
                        .and_then(|v| v["errorKind"].as_str())
                        .or_else(|| span.get::<Option<&str>, _>("failure_class"))
                        .unwrap_or("unknown");
                    let signature = rushdino_common::digest::sha256_null_delimited(&[name, class]);
                    if let Some(key) = key {
                        failed.entry(key).or_default().push(signature);
                    } else {
                        *counts
                            .entry(("tool_failure".into(), signature))
                            .or_default() += 1;
                    }
                } else if status == "ok" {
                    // A successful call on another target cannot resolve a prior failure.
                    for signature in key.and_then(|k| failed.remove(&k)).unwrap_or_default() {
                        *counts
                            .entry(("tool_recovery".into(), signature))
                            .or_default() += 1;
                    }
                }
                if name == "tool_search" {
                    if attributes.is_some_and(|v| v["discoveryOutcome"] == "miss") {
                        *counts
                            .entry(("discovery_miss".into(), "tool_search".into()))
                            .or_default() += 1;
                    }
                    *counts
                        .entry(("discovery".into(), "tool_search".into()))
                        .or_default() += 1;
                }
            }
            for signature in failed.into_values().flatten() {
                *counts
                    .entry(("tool_failure".into(), signature))
                    .or_default() += 1;
            }
            counts.retain(|(detector, _), n| {
                !matches!(
                    detector.as_str(),
                    "repeated_tool_call" | "repeated_read" | "discovery" | "context_compaction"
                ) || *n >= 2
            });
            if task.status == "failed" {
                counts.insert(("task_failure".into(), "failed".into()), 1);
            }
            if feedback == "correction" {
                counts.insert(("correction".into(), "user_correction".into()), 1);
            }
            // The empty tool set is a valid cohort for chat. Mixed or missing models
            // cannot provide a same-model comparison, even if the first call is known.
            let cohort = rushdino_common::digest::sha256_hex(
                tools.into_iter().collect::<Vec<_>>().join(",").as_bytes(),
            );
            let model = if models.len() == 1 {
                models.into_iter().next().unwrap_or_default()
            } else {
                String::new()
            };
            let peers = sqlx::query("SELECT duration_ms,total_tokens,cost_micro_usd FROM dream_tasks WHERE cohort=?1 AND model=?2 AND task_id<>?3 AND agent_id=?4 AND status='completed' AND julianday(ended_at)<julianday(?5) ORDER BY ended_at DESC LIMIT 100")
                .bind(&cohort).bind(&model).bind(ids[0]).bind(&agent).bind(&task.started_at).fetch_all(pool).await?;
            let cost = task.cost_usd.map(|v| (v * 1_000_000.0).round() as i64);
            for (detector, column, value) in [
                ("time_outlier", "duration_ms", task.duration_ms),
                ("token_outlier", "total_tokens", task.total_tokens),
                ("cost_outlier", "cost_micro_usd", cost),
            ] {
                let mut values: Vec<i64> = peers
                    .iter()
                    .filter_map(|r| r.get::<Option<i64>, _>(column))
                    .filter(|v| *v > 0)
                    .collect();
                if !model.is_empty() && !cohort.is_empty() && values.len() >= 5 {
                    values.sort_unstable();
                    let median = values[values.len() / 2];
                    if value.is_some_and(|v| v > median.saturating_mul(3)) {
                        counts.insert((detector.into(), "cohort_median_3x".into()), 1);
                    }
                }
            }
            let mut tx = pool.begin().await?;
            sqlx::query("DELETE FROM dream_tasks WHERE agent_id=?1 AND task_id<>?2 AND EXISTS (SELECT 1 FROM json_each(dream_tasks.trace_ids) old JOIN json_each(?3) current ON old.value=current.value)")
                .bind(&agent).bind(ids[0]).bind(&ids_json).execute(&mut *tx).await?;
            sqlx::query(
                "INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,duration_ms,
                        total_tokens,cost_micro_usd,model,cohort,trace_ids,feedback,observation_ids)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                 ON CONFLICT(task_id) DO UPDATE SET
                    agent_id=excluded.agent_id,started_at=excluded.started_at,ended_at=excluded.ended_at,
                    status=excluded.status,duration_ms=excluded.duration_ms,total_tokens=excluded.total_tokens,
                    cost_micro_usd=excluded.cost_micro_usd,model=excluded.model,cohort=excluded.cohort,
                    trace_ids=excluded.trace_ids,feedback=excluded.feedback,observation_ids=excluded.observation_ids")
                .bind(ids[0]).bind(&agent).bind(&task.started_at).bind(&task.ended_at).bind(&task.status).bind(task.duration_ms).bind(task.total_tokens)
                .bind(cost).bind(model).bind(cohort).bind(&ids_json).bind(feedback).bind(serde_json::json!(observation_ids).to_string())
                .execute(&mut *tx).await?;
            let old = sqlx::query(
                "SELECT detector,signature,occurrences FROM dream_task_signals WHERE task_id=?1",
            )
            .bind(ids[0])
            .fetch_all(&mut *tx)
            .await?;
            let previous: std::collections::BTreeMap<(String, String), i64> = old
                .into_iter()
                .map(|row| {
                    (
                        (row.get("detector"), row.get("signature")),
                        row.get("occurrences"),
                    )
                })
                .collect();
            for (key, value) in &previous {
                if key.0 == "exploration" {
                    counts.insert(key.clone(), *value);
                }
            }
            if previous != counts {
                sqlx::query("DELETE FROM dream_task_signals WHERE task_id=?1")
                    .bind(ids[0])
                    .execute(&mut *tx)
                    .await?;
                for ((detector, signature), occurrences) in counts {
                    sqlx::query("INSERT INTO dream_task_signals(task_id,detector,signature,occurrences) VALUES(?1,?2,?3,?4)")
                        .bind(ids[0]).bind(detector).bind(signature).bind(occurrences).execute(&mut *tx).await?;
                }
            }
            tx.commit().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
