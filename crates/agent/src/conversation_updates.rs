//! Bounded display reads and invalidations share one SQLite snapshot.
use std::collections::BTreeSet;

use rushdino_common::{models::Message, AppError, RefusalKind, Result};
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool, Transaction};

use crate::{
    runtime::{store::map_run_row, RunSnapshot, RunState},
    InputRequest,
};

pub const MAX_DELTA_CHANGES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayOrder {
    pub created_at_text: String,
    pub stream: u8,
    pub position: String,
}

#[derive(Debug, Serialize)]
pub struct DisplayMessage {
    pub message: Message,
    pub order: DisplayOrder,
}

pub struct DisplayPage {
    pub messages: Vec<DisplayMessage>,
    pub has_older: bool,
}

pub struct DisplayChanges {
    pub upserts: Vec<DisplayMessage>,
    pub removed_message_ids: Vec<String>,
    pub run_upserts: Vec<RunSnapshot>,
    pub removed_run_ids: Vec<String>,
    pub state_changed: bool,
}

pub struct ConversationUpdateState {
    pub pending_input_requests: Vec<InputRequest>,
    pub usage: Option<crate::UsageMetricSnapshot>,
    pub response_time_ms: Option<i64>,
    pub active_run: Option<RunSnapshot>,
    pub epoch_id: Option<String>,
}

pub fn resync_required() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "conversation_resync_required",
        message: "Reload the conversation snapshot.".into(),
    }
}

// Keep the canonical/progress split and rowid tiebreak identical to display_messages.
const CANONICAL: &str = "SELECT m.id,m.role,m.content,m.tool_calls,m.rich_content,m.rich_content_encoding,m.thinking,m.created_at,NULL AS run_trace_id,0 AS stream,m.rowid AS position FROM messages m WHERE m.conversation_id=";
const PROGRESS: &str = "SELECT 'notification:'||n.id AS id,'assistant' AS role,n.text AS content,NULL AS tool_calls,NULL AS rich_content,'markdown' AS rich_content_encoding,NULL AS thinking,n.created_at,r.trace_id AS run_trace_id,1 AS stream,n.rowid AS position FROM user_notifications n LEFT JOIN runtime_runs r ON r.id=n.run_id AND r.conversation_id=n.conversation_id WHERE n.kind='progress' AND n.conversation_id=";
const VISIBLE: &str = " AND NOT EXISTS(SELECT 1 FROM user_notifications n WHERE n.conversation_id=m.conversation_id AND n.kind='progress' AND n.final_message_id=m.id)";

pub struct ConversationUpdateReader<'a> {
    tx: Transaction<'a, Sqlite>,
    id: String,
    pub generation: String,
    pub head: i64,
    pub pruned_through: i64,
}

impl<'a> ConversationUpdateReader<'a> {
    pub async fn begin(pool: &'a SqlitePool, owner: &str, id: &str) -> Result<Self> {
        let mut tx = pool.begin().await?;
        let generation = sqlx::query_scalar("SELECT g.generation FROM conversations c JOIN conversation_feed_generations g ON g.conversation_id=c.id WHERE c.id=? AND c.owner_id=? AND c.kind='user'")
            .bind(id).bind(owner).fetch_optional(&mut *tx).await?
            .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;
        let (head, pruned_through) =
            sqlx::query_as("SELECT head,pruned_through FROM conversation_change_meta WHERE id=1")
                .fetch_one(&mut *tx)
                .await?;
        Ok(Self {
            tx,
            id: id.into(),
            generation,
            head,
            pruned_through,
        })
    }

    pub async fn page(
        &mut self,
        before: Option<&DisplayOrder>,
        limit: usize,
    ) -> Result<DisplayPage> {
        let limit = limit.clamp(1, 200);
        let mut messages = Vec::new();
        for (stream, select, alias) in [(0, CANONICAL, "m"), (1, PROGRESS, "n")] {
            // Separate equal-time and earlier-time seeks: SQLite does not seek the
            // implicit rowid suffix for a (created_at,rowid) tuple inequality.
            for same_timestamp in [true, false] {
                if same_timestamp && before.is_none_or(|b| b.stream != stream) {
                    continue;
                }
                let mut query = QueryBuilder::<Sqlite>::new(select);
                query.push_bind(&self.id);
                if stream == 0 {
                    query.push(VISIBLE);
                }
                if let Some(before) = before {
                    let position = before
                        .position
                        .parse::<i64>()
                        .map_err(|_| resync_required())?;
                    if before.stream > 1 {
                        return Err(resync_required());
                    }
                    query
                        .push(format!(
                            " AND {alias}.created_at {} ",
                            if same_timestamp {
                                "="
                            } else if before.stream > stream {
                                "<="
                            } else {
                                "<"
                            }
                        ))
                        .push_bind(&before.created_at_text);
                    if same_timestamp {
                        query
                            .push(format!(" AND {alias}.rowid < "))
                            .push_bind(position);
                    }
                }
                query
                    .push(format!(
                        " ORDER BY {alias}.created_at DESC,{alias}.rowid DESC LIMIT "
                    ))
                    .push_bind((limit + 1) as i64);
                let rows = query.build().fetch_all(&mut *self.tx).await?;
                for row in rows {
                    messages.push(map_display(row)?);
                }
            }
        }
        sort_display(&mut messages);
        let has_older = messages.len() > limit;
        if has_older {
            messages.drain(..messages.len() - limit);
        }
        self.enrich(&mut messages).await?;
        Ok(DisplayPage {
            messages,
            has_older,
        })
    }

    pub async fn changes(&mut self, after: i64) -> Result<DisplayChanges> {
        if after < self.pruned_through || after > self.head || after < 0 {
            return Err(resync_required());
        }
        let changes: Vec<(String,String)> = sqlx::query_as("SELECT kind,entity_id FROM conversation_changes WHERE conversation_id=? AND seq>? AND seq<=? ORDER BY seq LIMIT ?")
            .bind(&self.id).bind(after).bind(self.head).bind((MAX_DELTA_CHANGES+1) as i64)
            .fetch_all(&mut *self.tx).await?;
        if changes.len() > MAX_DELTA_CHANGES {
            return Err(resync_required());
        }
        let state_changed = !changes.is_empty();
        let mut message_ids = BTreeSet::new();
        let mut run_ids = BTreeSet::new();
        for (kind, id) in changes {
            match kind.as_str() {
                "message" => {
                    message_ids.insert(id);
                }
                "run" => {
                    run_ids.insert(id);
                }
                _ => {}
            }
        }
        let mut run_upserts = Vec::new();
        let mut removed_run_ids = Vec::new();
        for run in run_ids {
            let row = sqlx::query("SELECT * FROM runtime_runs WHERE id=? AND conversation_id=?")
                .bind(&run)
                .bind(&self.id)
                .fetch_optional(&mut *self.tx)
                .await?;
            match row {
                Some(row) => run_upserts.push(map_run_row(row)?),
                None => removed_run_ids.push(run.clone()),
            }
            let ids: Vec<String> = sqlx::query_scalar("SELECT 'notification:'||id FROM user_notifications WHERE conversation_id=? AND run_id=? AND kind='progress' LIMIT ?")
                .bind(&self.id).bind(run).bind((MAX_DELTA_CHANGES+1) as i64).fetch_all(&mut *self.tx).await?;
            message_ids.extend(ids);
            if message_ids.len() > MAX_DELTA_CHANGES {
                return Err(resync_required());
            }
        }
        let mut upserts = Vec::new();
        let mut removed_message_ids = Vec::new();
        for id in message_ids {
            let mut found = false;
            for (select, predicate, canonical) in [
                (CANONICAL, " AND m.id=", true),
                (PROGRESS, " AND n.id=", false),
            ] {
                let lookup = if canonical {
                    id.as_str()
                } else if let Some(id) = id.strip_prefix("notification:") {
                    id
                } else {
                    continue;
                };
                let mut query = QueryBuilder::<Sqlite>::new(select);
                query.push_bind(&self.id).push(predicate).push_bind(lookup);
                if canonical {
                    query.push(VISIBLE);
                }
                if let Some(row) = query.build().fetch_optional(&mut *self.tx).await? {
                    upserts.push(map_display(row)?);
                    found = true;
                }
            }
            if !found {
                removed_message_ids.push(id);
            }
        }
        sort_display(&mut upserts);
        self.enrich(&mut upserts).await?;
        Ok(DisplayChanges {
            upserts,
            removed_message_ids,
            run_upserts,
            removed_run_ids,
            state_changed,
        })
    }

    async fn enrich(&mut self, messages: &mut [DisplayMessage]) -> Result<()> {
        for chunk in messages.chunks_mut(200) {
            if chunk.is_empty() {
                continue;
            }
            let mut query = QueryBuilder::<Sqlite>::new(
                "SELECT message_id,trace_id FROM trace_message_links WHERE message_id IN (",
            );
            let mut ids = query.separated(",");
            for entry in chunk.iter() {
                ids.push_bind(&entry.message.id);
            }
            ids.push_unseparated(")");
            let links: Vec<(String, String)> =
                query.build_query_as().fetch_all(&mut *self.tx).await?;
            for entry in chunk {
                if let Some((_, trace)) = links.iter().find(|(id, _)| id == &entry.message.id) {
                    entry.message.trace_id = Some(trace.clone());
                }
            }
        }
        Ok(())
    }

    pub async fn state(&mut self, mut live: Vec<InputRequest>) -> Result<ConversationUpdateState> {
        let requests = sqlx::query("SELECT a.request_json,a.checkpoint_json FROM approval_requests a JOIN runtime_runs r ON r.id=a.run_id WHERE r.conversation_id=? AND a.state='pending' AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted')")
            .bind(&self.id).fetch_all(&mut *self.tx).await?;
        for row in requests {
            let checkpoint = serde_json::from_str(row.get::<&str, _>("checkpoint_json")).ok();
            let request = crate::approval_checkpoint::read_request(
                row.get("request_json"),
                checkpoint.as_ref(),
            )?;
            if request.conversation_id == self.id
                && !live.iter().any(|r| r.request_id == request.request_id)
            {
                live.push(request);
            }
        }
        live.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.request_id.cmp(&b.request_id))
        });
        let rows = sqlx::query(
            "SELECT * FROM runtime_runs WHERE conversation_id=? ORDER BY created_at DESC LIMIT 10",
        )
        .bind(&self.id)
        .fetch_all(&mut *self.tx)
        .await?;
        let runs = rows
            .into_iter()
            .map(map_run_row)
            .collect::<Result<Vec<_>>>()?;
        let active_run = runs.into_iter().find(|run| {
            matches!(
                run.state,
                RunState::Running | RunState::AwaitingApproval | RunState::AwaitingInput
            )
        });
        let times: Option<(Option<String>,Option<String>)> = sqlx::query_as("SELECT started_at,completed_at FROM runtime_runs WHERE conversation_id=? AND state='completed' ORDER BY created_at DESC LIMIT 1")
            .bind(&self.id).fetch_optional(&mut *self.tx).await?;
        let response_time_ms = times.and_then(|(start, end)| {
            let start = chrono::DateTime::parse_from_rfc3339(&start?).ok()?;
            let end = chrono::DateTime::parse_from_rfc3339(&end?).ok()?;
            Some((end - start).num_milliseconds())
        });
        let usage = crate::UsageMetricsStore::latest_usage_on(&mut self.tx, &self.id).await?;
        let epoch_id =
            sqlx::query_scalar("SELECT epoch_id FROM conversation_epochs WHERE conversation_id=?")
                .bind(&self.id)
                .fetch_optional(&mut *self.tx)
                .await?;
        Ok(ConversationUpdateState {
            pending_input_requests: live,
            usage,
            response_time_ms,
            active_run,
            epoch_id,
        })
    }
}

fn map_display(row: sqlx::sqlite::SqliteRow) -> Result<DisplayMessage> {
    let order = DisplayOrder {
        created_at_text: row.try_get("created_at")?,
        stream: row.try_get::<i64, _>("stream")? as u8,
        position: row.try_get::<i64, _>("position")?.to_string(),
    };
    let trace = row.try_get("run_trace_id")?;
    let mut message = crate::conversation_mapper::map_message(row)?;
    message.trace_id = trace;
    Ok(DisplayMessage { message, order })
}

fn sort_display(messages: &mut [DisplayMessage]) {
    messages.sort_by(|a, b| {
        a.order
            .created_at_text
            .cmp(&b.order.created_at_text)
            .then(a.order.stream.cmp(&b.order.stream))
            .then_with(|| {
                a.order
                    .position
                    .parse::<i64>()
                    .expect("SQLite rowid")
                    .cmp(&b.order.position.parse::<i64>().expect("SQLite rowid"))
            })
    });
}

#[cfg(test)]
#[path = "conversation_updates_tests.rs"]
mod tests;
