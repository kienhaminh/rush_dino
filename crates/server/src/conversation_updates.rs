//! Operator display synchronization; adapters do not assemble independent snapshots.
use std::{sync::Arc, time::Duration};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures::{stream, Stream};
use rushdino_agent::{
    conversation_updates::{
        resync_required, ConversationUpdateReader, ConversationUpdateState, DisplayMessage,
        DisplayOrder, DisplayPage,
    },
    engine::live_stream::{LiveStreamBus, LiveStreamDelta},
    InputRequest, RunSnapshot,
};
use rushdino_common::{
    models::LOCAL_CONVERSATION_OWNER_ID, pricing::estimate_cost_usd, AppError, RefusalKind, Result,
};
use rushdino_providers::catalog::{context_budget_with, ContextWindowLookup};
use rushdino_security::auth_hmac::compute_hmac;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{broadcast, OwnedSemaphorePermit},
    time,
};

use crate::state::AppState;

struct NotificationWatermark {
    generation: String,
    sequence: i64,
    head: i64,
    pruned_through: i64,
    context_cap: Option<usize>,
}

impl NotificationWatermark {
    async fn read(state: &AppState, id: &str) -> Result<Self> {
        let (generation, sequence, head, pruned_through) = sqlx::query_as::<_, (String, i64, i64, i64)>(
            "SELECT g.generation,COALESCE((SELECT max(seq) FROM conversation_changes WHERE conversation_id=c.id),0),m.head,m.pruned_through FROM conversations c JOIN conversation_feed_generations g ON g.conversation_id=c.id CROSS JOIN conversation_change_meta m WHERE c.id=? AND c.owner_id=? AND c.kind='user' AND m.id=1",
        )
        .bind(id)
        .bind(LOCAL_CONVERSATION_OWNER_ID)
        .fetch_optional(&*state.pool())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;
        Ok(Self {
            generation,
            sequence,
            head,
            pruned_through,
            context_cap: state
                .engine()
                .ok()
                .map(|engine| engine.config().max_context_tokens),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationEventFrame {
    Changed,
    Delta(LiveStreamDelta),
}

struct LiveStreamDropGuard {
    bus: Arc<LiveStreamBus>,
    id: String,
}

impl Drop for LiveStreamDropGuard {
    fn drop(&mut self) {
        self.bus.prune_if_unused(&self.id);
    }
}

struct ConversationNotifications {
    state: AppState,
    id: String,
    watermark: NotificationWatermark,
    live_revision: u64,
    live_requests: Vec<InputRequest>,
    commits: broadcast::Receiver<Option<String>>,
    commits_closed: bool,
    live_stream: Arc<LiveStreamBus>,
    // Declared before `_live_stream_guard` so the receiver drops before pruning.
    deltas: broadcast::Receiver<LiveStreamDelta>,
    deltas_closed: bool,
    initial_delta: Option<LiveStreamDelta>,
    interval: time::Interval,
    initial: bool,
    _permit: OwnedSemaphorePermit,
    _live_stream_guard: LiveStreamDropGuard,
}

fn live_inputs(state: &AppState, id: &str) -> (u64, Vec<InputRequest>) {
    let (revision, mut requests) = state.input_gate.live_snapshot_for_conversation(id);
    requests.sort_unstable_by(|a, b| a.request_id.cmp(&b.request_id));
    (revision, requests)
}

/// Streams post-commit invalidation hints (`changed`) and ephemeral live token deltas (`delta`).
pub async fn owned_events(
    state: AppState,
    id: String,
) -> Result<impl Stream<Item = ConversationEventFrame> + Send + 'static> {
    // Subscribe before reading the baseline watermark so no post-commit hint or delta between
    // the read and the first select can be missed.
    let commits = state.runtime.agent_runtime().commit_notifier().subscribe();
    let live_stream = state.runtime.live_stream_bus();
    let (deltas, initial_delta) = live_stream.subscribe(&id);
    let watermark = match NotificationWatermark::read(&state, &id).await {
        Ok(watermark) => watermark,
        Err(err) => {
            drop(deltas);
            live_stream.prune_if_unused(&id);
            return Err(err);
        }
    };
    let permit = match state
        .conversation_event_slots
        .clone()
        .try_acquire_owned()
    {
        Ok(permit) => permit,
        Err(_) => {
            drop(deltas);
            live_stream.prune_if_unused(&id);
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "conversation_event_capacity",
                message: "Too many conversation notification streams; retry later.".into(),
            });
        }
    };
    let (live_revision, live_requests) = live_inputs(&state, &id);
    let safety_period = Duration::from_millis(1500);
    let mut interval = time::interval_at(time::Instant::now() + safety_period, safety_period);
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let live_stream_guard = LiveStreamDropGuard {
        bus: live_stream.clone(),
        id: id.clone(),
    };
    let notifications = ConversationNotifications {
        state,
        id,
        watermark,
        live_revision,
        live_requests,
        commits,
        commits_closed: false,
        live_stream,
        deltas,
        deltas_closed: false,
        initial_delta,
        interval,
        initial: true,
        _permit: permit,
        _live_stream_guard: live_stream_guard,
    };
    Ok(stream::unfold(notifications, |mut feed| async move {
        if feed.initial {
            feed.initial = false;
            return Some((ConversationEventFrame::Changed, feed));
        }
        if let Some(delta) = feed.initial_delta.take() {
            return Some((ConversationEventFrame::Delta(delta), feed));
        }
        loop {
            loop {
                tokio::select! {
                    biased;
                    delta = feed.deltas.recv(), if !feed.deltas_closed => match delta {
                        Ok(delta) => return Some((ConversationEventFrame::Delta(delta), feed)),
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if let Some(snap) = feed.live_stream.snapshot(&feed.id) {
                                return Some((ConversationEventFrame::Delta(snap), feed));
                            }
                            continue;
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            feed.deltas_closed = true;
                            continue;
                        }
                    },
                    recv = feed.commits.recv(), if !feed.commits_closed => match recv {
                        Ok(Some(cid)) if cid != feed.id => continue,
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                        Err(broadcast::error::RecvError::Closed) => {
                            feed.commits_closed = true;
                            feed.interval.tick().await;
                            break;
                        }
                    },
                    _ = feed.interval.tick() => break,
                }
            }
            // Each metadata read releases its connection before the next wait.
            let current = match NotificationWatermark::read(&feed.state, &feed.id).await {
                Ok(current) => current,
                Err(AppError::NotFound(_)) => return None,
                Err(error) => {
                    tracing::warn!(conversation_id = %feed.id, %error, "Conversation notification stream closed");
                    return None;
                }
            };
            // An entirely missed retention window cannot prove this conversation
            // stayed unchanged. Reconnect's initial hint forces reconciliation.
            if current.pruned_through > feed.watermark.head {
                tracing::warn!(conversation_id = %feed.id, "Conversation notification journal window expired; closing stream");
                return None;
            }
            let mut changed = current.generation != feed.watermark.generation
                || current.sequence > feed.watermark.sequence
                || current.context_cap != feed.watermark.context_cap;
            feed.watermark = NotificationWatermark {
                sequence: if current.generation == feed.watermark.generation {
                    current.sequence.max(feed.watermark.sequence)
                } else {
                    current.sequence
                },
                ..current
            };
            if feed.state.input_gate.live_revision() != feed.live_revision {
                let (revision, requests) = live_inputs(&feed.state, &feed.id);
                changed |= requests != feed.live_requests;
                feed.live_revision = revision;
                feed.live_requests = requests;
            }
            if changed {
                return Some((ConversationEventFrame::Changed, feed));
            }
        }
    }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMetrics {
    pub compacted_at: Option<String>,
    pub provider: String,
    pub model: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub context_tokens: Option<i64>,
    pub limit_tokens: Option<i64>,
    pub input_cost: f64,
    pub output_cost: f64,
    pub total_cost: f64,
    pub response_time_ms: Option<i64>,
    pub measured_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub pending_input_requests: Vec<InputRequest>,
    pub latest_metrics: Option<ConversationMetrics>,
    pub active_run: Option<RunSnapshot>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConversationUpdates {
    #[serde(rename_all = "camelCase")]
    Snapshot {
        id: String,
        cursor: String,
        messages: Vec<DisplayMessage>,
        older_cursor: Option<String>,
        state: Box<UpdateState>,
    },
    #[serde(rename_all = "camelCase")]
    Delta {
        id: String,
        cursor: String,
        upserts: Vec<DisplayMessage>,
        removed_message_ids: Vec<String>,
        run_upserts: Vec<RunSnapshot>,
        removed_run_ids: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<Box<UpdateState>>,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessages {
    pub id: String,
    pub messages: Vec<DisplayMessage>,
    pub older_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    version: u8,
    owner: String,
    conversation: String,
    epoch: uuid::Uuid,
    context_cap: usize,
    generation: String,
    db_sequence: i64,
    live_revision: u64,
    before: Option<DisplayOrder>,
}

impl Cursor {
    fn current(
        state: &AppState,
        reader: &ConversationUpdateReader<'_>,
        id: &str,
        context_cap: usize,
        live_revision: u64,
    ) -> Self {
        Self {
            version: 1,
            owner: LOCAL_CONVERSATION_OWNER_ID.into(),
            conversation: id.into(),
            epoch: state.conversation_feed_epoch,
            context_cap,
            generation: reader.generation.clone(),
            db_sequence: reader.head,
            live_revision,
            before: None,
        }
    }

    fn encode(&self, state: &AppState) -> Result<String> {
        let body = URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(self).map_err(|e| AppError::Agent(e.to_string()))?);
        let signature = compute_hmac(
            state.hmac_auth.secret(),
            &format!("conversation_cursor.{body}"),
        );
        Ok(format!("{body}.{signature}"))
    }

    fn decode(
        state: &AppState,
        token: &str,
        current: &Self,
        reader: &ConversationUpdateReader<'_>,
        history: bool,
    ) -> Result<Self> {
        if token.len() > 4096 {
            return Err(resync_required());
        }
        let (body, signature) = token.rsplit_once('.').ok_or_else(resync_required)?;
        let expected = compute_hmac(
            state.hmac_auth.secret(),
            &format!("conversation_cursor.{body}"),
        );
        let different = signature
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b));
        if signature.len() != expected.len() || different != 0 {
            return Err(resync_required());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| resync_required())?;
        let cursor: Self = serde_json::from_slice(&bytes).map_err(|_| resync_required())?;
        if cursor.version != current.version
            || cursor.owner != current.owner
            || cursor.conversation != current.conversation
            || cursor.epoch != current.epoch
            || cursor.context_cap != current.context_cap
            || cursor.generation != current.generation
            || cursor.before.is_some() != history
            || cursor.db_sequence < reader.pruned_through
            || cursor.db_sequence > reader.head
            || cursor.db_sequence < 0
            || cursor.live_revision > current.live_revision
        {
            return Err(resync_required());
        }
        Ok(cursor)
    }
}

fn older_cursor(
    state: &AppState,
    mut cursor: Cursor,
    page: &DisplayPage,
) -> Result<Option<String>> {
    if !page.has_older {
        return Ok(None);
    }
    cursor.before = page.messages.first().map(|entry| entry.order.clone());
    cursor.encode(state).map(Some)
}

fn configured_context_cap(state: &AppState) -> usize {
    state
        .engine_opt()
        .map(|engine| engine.config().max_context_tokens)
        .unwrap_or_else(|| {
            state
                .config()
                .agent
                .max_context_tokens
                .unwrap_or(rushdino_providers::catalog::DEFAULT_CONTEXT_CAP)
        })
}

pub(crate) async fn read_owned_state(state: &AppState, id: &str) -> Result<UpdateState> {
    let pool = state.pool();
    let cap = configured_context_cap(state);
    let lookup = state.catalogs().context_window_lookup();
    let (_, live) = state.input_gate.live_snapshot_for_conversation(id);
    let mut reader =
        ConversationUpdateReader::begin(&pool, LOCAL_CONVERSATION_OWNER_ID, id).await?;
    let raw = reader.state(live).await?;
    reader.finish().await?;
    Ok(build_state(raw, cap, Some(&lookup)))
}

pub async fn read_owned_updates(
    state: &AppState,
    id: &str,
    token: Option<&str>,
) -> Result<ConversationUpdates> {
    let pool = state.pool();
    let lookup = state.catalogs().context_window_lookup();
    for _ in 0..4 {
        let cap = configured_context_cap(state);
        let (revision, live) = state.input_gate.live_snapshot_for_conversation(id);
        let mut reader =
            ConversationUpdateReader::begin(&pool, LOCAL_CONVERSATION_OWNER_ID, id).await?;
        let current = Cursor::current(state, &reader, id, cap, revision);
        let response = if let Some(token) = token {
            let previous = Cursor::decode(state, token, &current, &reader, false)?;
            let changes = reader.changes(previous.db_sequence).await?;
            let replacement = if changes.state_changed || previous.live_revision != revision {
                Some(Box::new(build_state(
                    reader.state(live).await?,
                    cap,
                    Some(&lookup),
                )))
            } else {
                None
            };
            ConversationUpdates::Delta {
                id: id.into(),
                cursor: current.encode(state)?,
                upserts: changes.upserts,
                removed_message_ids: changes.removed_message_ids,
                run_upserts: changes.run_upserts,
                removed_run_ids: changes.removed_run_ids,
                state: replacement,
            }
        } else {
            let page = reader.page(None, 100).await?;
            let cursor = current.encode(state)?;
            let older_cursor = older_cursor(state, current, &page)?;
            let replacement = build_state(reader.state(live).await?, cap, Some(&lookup));
            ConversationUpdates::Snapshot {
                id: id.into(),
                cursor,
                messages: page.messages,
                older_cursor,
                state: Box::new(replacement),
            }
        };
        reader.finish().await?;
        if state.input_gate.live_revision() == revision && configured_context_cap(state) == cap {
            return Ok(response);
        }
    }
    Err(AppError::Agent(
        "Conversation changed during synchronization; retry the request.".into(),
    ))
}

pub async fn read_owned_messages(
    state: &AppState,
    id: &str,
    token: &str,
    limit: usize,
) -> Result<ConversationMessages> {
    let pool = state.pool();
    let cap = configured_context_cap(state);
    let mut reader =
        ConversationUpdateReader::begin(&pool, LOCAL_CONVERSATION_OWNER_ID, id).await?;
    let current = Cursor::current(state, &reader, id, cap, state.input_gate.live_revision());
    let previous = Cursor::decode(state, token, &current, &reader, true)?;
    let page = reader.page(previous.before.as_ref(), limit).await?;
    reader.finish().await?;
    // Preserve the original paging cut's expiry; history never advances the live cursor.
    let older_cursor = older_cursor(state, previous, &page)?;
    Ok(ConversationMessages {
        id: id.into(),
        messages: page.messages,
        older_cursor,
    })
}

impl ConversationMetrics {
    pub(crate) fn from_usage(
        usage: rushdino_agent::UsageMetricSnapshot,
        response_time_ms: Option<i64>,
        cap: usize,
        lookup: Option<&ContextWindowLookup>,
    ) -> Self {
        let (input_cost, output_cost) = estimate_cost_usd(
            &usage.provider,
            &usage.model,
            usage.prompt_tokens,
            usage.completion_tokens,
        );
        Self {
            limit_tokens: Some(context_budget_with(&usage.model, cap, lookup) as i64),
            compacted_at: usage.compacted_at,
            provider: usage.provider,
            model: usage.model,
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
            total_tokens: usage.total_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            context_tokens: usage.context_tokens,
            input_cost,
            output_cost,
            total_cost: input_cost + output_cost,
            response_time_ms,
            measured_at: usage.created_at,
        }
    }
}

fn build_state(
    raw: ConversationUpdateState,
    cap: usize,
    lookup: Option<&ContextWindowLookup>,
) -> UpdateState {
    let latest_metrics = raw
        .usage
        .map(|usage| ConversationMetrics::from_usage(usage, raw.response_time_ms, cap, lookup));
    UpdateState {
        pending_input_requests: raw.pending_input_requests,
        latest_metrics,
        active_run: raw.active_run,
    }
}
