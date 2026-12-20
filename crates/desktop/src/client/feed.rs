use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;

use crate::client::api::{ApiClient, ApiError, ConversationSseEvent, LiveStreamDeltaEvent};
use crate::models::{
    ChatMessage, ChatRole, ConversationRun, ConversationState, ConversationUpdates, DisplayMessage,
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveStreamDraft {
    pub run_id: String,
    pub text: String,
    pub thinking: String,
}

#[derive(Debug, Clone, Default)]
pub struct FeedSnapshot {
    pub conversation_id: String,
    pub messages: Arc<Vec<ChatMessage>>,
    pub state: Option<ConversationState>,
    pub live_draft: Option<LiveStreamDraft>,
    pub has_older: bool,
    pub loading_older: bool,
    pub connected: bool,
    pub error: Option<String>,
    pub failed_runs: Vec<ConversationRun>,
    /// The history has been read once, so an empty `messages` is an empty chat.
    pub loaded: bool,
}

struct FeedInner {
    api: Arc<ApiClient>,
    conversation_id: String,
    entries: HashMap<String, DisplayMessage>,
    messages: Arc<Vec<ChatMessage>>,
    state: Option<ConversationState>,
    live_draft: Option<LiveStreamDraft>,
    cursor: Option<String>,
    older_cursor: Option<String>,
    loading_older: bool,
    connected: bool,
    error: Option<String>,
    observed_run_ids: HashSet<String>,
    reported_run_ids: HashSet<String>,
    dirty: bool,
    stopped: bool,
    updates_tx: mpsc::UnboundedSender<FeedSnapshot>,
}

impl FeedInner {
    fn snapshot(&self, failed_runs: Vec<ConversationRun>) -> FeedSnapshot {
        FeedSnapshot {
            conversation_id: self.conversation_id.clone(),
            messages: Arc::clone(&self.messages),
            state: self.state.clone(),
            live_draft: self.live_draft.clone(),
            has_older: self.older_cursor.is_some(),
            loading_older: self.loading_older,
            connected: self.connected,
            error: self.error.clone(),
            failed_runs,
            loaded: self.cursor.is_some(),
        }
    }

    fn apply_live_delta(&mut self, delta: LiveStreamDeltaEvent) -> bool {
        if let Some(active_run) = self.state.as_ref().and_then(|s| s.active_run.as_ref())
            && active_run.id == delta.run_id
            && active_run.is_terminal()
        {
            return false;
        }
        let prev = self.live_draft.clone();
        let mut next = match self.live_draft.take() {
            Some(existing) if existing.run_id == delta.run_id => existing,
            _ => LiveStreamDraft {
                run_id: delta.run_id,
                text: String::new(),
                thinking: String::new(),
            },
        };
        if delta.reset {
            next.text.clear();
            next.thinking.clear();
        }
        next.text.push_str(&delta.text_delta);
        next.thinking.push_str(&delta.thinking_delta);
        self.live_draft = if next.text.is_empty() && next.thinking.is_empty() {
            None
        } else {
            Some(next)
        };
        self.live_draft != prev
    }

    fn clear_stale_live_draft(
        &mut self,
        new_state: Option<&ConversationState>,
        committed_assistant_message: bool,
    ) {
        let Some(draft_run_id) = self.live_draft.as_ref().map(|d| d.run_id.as_str()) else {
            return;
        };
        let state_to_check = new_state.or(self.state.as_ref());
        let run_cleared_or_replaced = match state_to_check.and_then(|s| s.active_run.as_ref()) {
            None => true,
            Some(run) => run.is_terminal() || run.id != draft_run_id,
        };
        if run_cleared_or_replaced || committed_assistant_message {
            self.live_draft = None;
        }
    }

    fn emit(&self, failed_runs: Vec<ConversationRun>) {
        if !self.stopped {
            let _ = self.updates_tx.send(self.snapshot(failed_runs));
        }
    }

    fn observe_terminal(&mut self, run: &ConversationRun) -> Option<ConversationRun> {
        if self.stopped || !run.is_terminal() || !self.observed_run_ids.remove(&run.id) {
            return None;
        }
        if run.is_failed() && self.reported_run_ids.insert(run.id.clone()) {
            Some(run.clone())
        } else {
            None
        }
    }
}

/// Incremental SSE + fallback polling reader for a single selected conversation.
pub struct ConversationFeed {
    inner: Arc<Mutex<FeedInner>>,
    read_lock: Arc<Mutex<()>>,
    tasks: StdMutex<Vec<JoinHandle<()>>>,
}

impl ConversationFeed {
    pub fn start(
        runtime: &tokio::runtime::Runtime,
        api: Arc<ApiClient>,
        conversation_id: impl Into<String>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<FeedSnapshot>) {
        let conversation_id = conversation_id.into();
        let (updates_tx, updates_rx) = mpsc::unbounded_channel();
        let feed = Arc::new(Self {
            inner: Arc::new(Mutex::new(FeedInner {
                api,
                conversation_id,
                entries: HashMap::new(),
                messages: Arc::new(Vec::new()),
                state: None,
                live_draft: None,
                cursor: None,
                older_cursor: None,
                loading_older: false,
                connected: false,
                error: None,
                observed_run_ids: HashSet::new(),
                reported_run_ids: HashSet::new(),
                dirty: false,
                stopped: false,
                updates_tx,
            })),
            read_lock: Arc::new(Mutex::new(())),
            tasks: StdMutex::new(Vec::with_capacity(3)),
        });

        let (conn_tx, mut conn_rx) = mpsc::unbounded_channel::<bool>();
        let (sse_tx, mut sse_rx) = mpsc::unbounded_channel::<ConversationSseEvent>();
        let (chg_tx, mut chg_rx) = mpsc::unbounded_channel::<()>();

        let feed_sse = Arc::clone(&feed);
        let sse_task = runtime.spawn(async move {
            let mut delay_secs = 1u64;
            loop {
                let (api, cid, stopped) = {
                    let g = feed_sse.inner.lock().await;
                    (Arc::clone(&g.api), g.conversation_id.clone(), g.stopped)
                };
                if stopped {
                    return;
                }
                let started = Instant::now();
                let _ = api
                    .watch_conversation_events(&cid, conn_tx.clone(), sse_tx.clone())
                    .await;
                {
                    let mut g = feed_sse.inner.lock().await;
                    if g.stopped {
                        return;
                    }
                    g.connected = false;
                    g.emit(Vec::new());
                }
                if started.elapsed() >= Duration::from_secs(15) {
                    delay_secs = 1;
                }
                tokio::time::sleep(Duration::from_secs(delay_secs)).await;
                delay_secs = (delay_secs * 2).min(30);
            }
        });

        const DELTA_EMIT_COALESCE: Duration = Duration::from_millis(24);
        let feed_dispatch = Arc::clone(&feed);
        let dispatch_task = runtime.spawn(async move {
            let mut pending_delta_emit = false;
            let mut last_delta_emit = Instant::now() - DELTA_EMIT_COALESCE;
            let flush_sleep = tokio::time::sleep(DELTA_EMIT_COALESCE);
            tokio::pin!(flush_sleep);
            loop {
                tokio::select! {
                    biased;
                    Some(is_connected) = conn_rx.recv() => {
                        let mut g = feed_dispatch.inner.lock().await;
                        if g.stopped {
                            return;
                        }
                        g.connected = is_connected;
                        g.emit(Vec::new());
                    }
                    Some(event) = sse_rx.recv() => {
                        match event {
                            ConversationSseEvent::Changed => {
                                let _ = chg_tx.send(());
                            }
                            ConversationSseEvent::Delta(delta) => {
                                let mut g = feed_dispatch.inner.lock().await;
                                if g.stopped {
                                    return;
                                }
                                if g.apply_live_delta(delta) {
                                    if last_delta_emit.elapsed() >= DELTA_EMIT_COALESCE {
                                        pending_delta_emit = false;
                                        last_delta_emit = Instant::now();
                                        g.emit(Vec::new());
                                    } else if !pending_delta_emit {
                                        let wait = DELTA_EMIT_COALESCE
                                            .saturating_sub(last_delta_emit.elapsed());
                                        flush_sleep
                                            .as_mut()
                                            .reset(tokio::time::Instant::now() + wait);
                                        pending_delta_emit = true;
                                    }
                                }
                            }
                        }
                    }
                    () = &mut flush_sleep, if pending_delta_emit => {
                        pending_delta_emit = false;
                        let g = feed_dispatch.inner.lock().await;
                        if g.stopped {
                            return;
                        }
                        last_delta_emit = Instant::now();
                        g.emit(Vec::new());
                    }
                    else => return,
                }
            }
        });

        let feed_poll = Arc::clone(&feed);
        let poll_task = runtime.spawn(async move {
            let mut chg_closed = false;
            let fallback_sleep = tokio::time::sleep(Duration::from_secs(3));
            tokio::pin!(fallback_sleep);
            loop {
                tokio::select! {
                    biased;
                    recv = chg_rx.recv(), if !chg_closed => {
                        match recv {
                            Some(()) => {
                                while chg_rx.try_recv().is_ok() {}
                                feed_poll.refresh().await;
                                fallback_sleep
                                    .as_mut()
                                    .reset(tokio::time::Instant::now() + Duration::from_secs(3));
                            }
                            None => chg_closed = true,
                        }
                    }
                    () = &mut fallback_sleep => {
                        let (stopped, connected) = {
                            let g = feed_poll.inner.lock().await;
                            (g.stopped, g.connected)
                        };
                        if stopped {
                            return;
                        }
                        if !connected {
                            feed_poll.refresh().await;
                        }
                        fallback_sleep
                            .as_mut()
                            .reset(tokio::time::Instant::now() + Duration::from_secs(3));
                    }
                }
            }
        });

        if let Ok(mut tasks) = feed.tasks.lock() {
            tasks.push(sse_task);
            tasks.push(dispatch_task);
            tasks.push(poll_task);
        } else {
            sse_task.abort();
            dispatch_task.abort();
            poll_task.abort();
        }

        (feed, updates_rx)
    }

    pub async fn observe_admission(&self, run: &ConversationRun) {
        let mut g = self.inner.lock().await;
        if g.stopped {
            return;
        }
        g.observed_run_ids.insert(run.id.clone());
        if let Some(failed) = g.observe_terminal(run) {
            g.emit(vec![failed]);
        }
    }

    pub async fn stop(&self) {
        {
            let mut g = self.inner.lock().await;
            g.stopped = true;
            g.connected = false;
        }
        if let Ok(mut tasks) = self.tasks.lock() {
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
    }

    pub async fn refresh(&self) {
        {
            let mut g = self.inner.lock().await;
            if g.stopped {
                return;
            }
            g.dirty = true;
        }

        let Ok(_guard) = self.read_lock.try_lock() else {
            return;
        };

        loop {
            let (api, cid, cursor, stopped) = {
                let mut g = self.inner.lock().await;
                if g.stopped || !g.dirty {
                    return;
                }
                g.dirty = false;
                (
                    Arc::clone(&g.api),
                    g.conversation_id.clone(),
                    g.cursor.clone(),
                    g.stopped,
                )
            };
            if stopped {
                return;
            }

            match Self::read_once(&self.inner, &api, &cid, cursor.as_deref()).await {
                Ok(()) => {}
                Err(err) => {
                    let mut g = self.inner.lock().await;
                    if g.stopped {
                        return;
                    }
                    if err.is_resync_required() {
                        g.cursor = None;
                    }
                    g.error = Some(err.message);
                    g.emit(Vec::new());
                    return;
                }
            }
        }
    }

    /// Lazily loads the next page of older history using the stored `older_cursor`.
    pub async fn load_older(&self) -> Result<bool, ApiError> {
        let (api, cid, token) = {
            let mut g = self.inner.lock().await;
            if g.stopped || g.loading_older {
                return Ok(false);
            }
            let Some(token) = g.older_cursor.clone() else {
                return Ok(false);
            };
            g.loading_older = true;
            g.emit(Vec::new());
            (Arc::clone(&g.api), g.conversation_id.clone(), token)
        };

        let page = match api.conversation_history(&cid, &token).await {
            Ok(page) => page,
            Err(err) => {
                let mut g = self.inner.lock().await;
                g.loading_older = false;
                if !g.stopped {
                    g.error = Some(err.message.clone());
                    g.emit(Vec::new());
                }
                return Err(err);
            }
        };

        let mut g = self.inner.lock().await;
        g.loading_older = false;
        if g.stopped || g.conversation_id != cid {
            return Ok(false);
        }
        for entry in page.messages {
            g.entries.entry(entry.message.id.clone()).or_insert(entry);
        }
        g.older_cursor = page.older_cursor;
        g.messages = sort_entries_to_messages(&g.entries);
        g.error = None;
        g.emit(Vec::new());
        Ok(true)
    }

    async fn read_once(
        inner: &Arc<Mutex<FeedInner>>,
        api: &ApiClient,
        conversation_id: &str,
        cursor: Option<&str>,
    ) -> Result<(), ApiError> {
        let update = match api.conversation_updates(conversation_id, cursor).await {
            Ok(u) => u,
            Err(err) if err.is_resync_required() => {
                api.conversation_updates(conversation_id, None).await?
            }
            Err(err) => return Err(err),
        };

        let messages_changed = match &update {
            ConversationUpdates::Snapshot { .. } => true,
            ConversationUpdates::Delta {
                upserts,
                removed_message_ids,
                ..
            } => !upserts.is_empty() || !removed_message_ids.is_empty(),
        };

        let mut next_entries = if messages_changed {
            let g = inner.lock().await;
            if g.stopped {
                return Ok(());
            }
            match &update {
                ConversationUpdates::Snapshot { .. } => Some(HashMap::new()),
                ConversationUpdates::Delta { .. } => Some(g.entries.clone()),
            }
        } else {
            let g = inner.lock().await;
            if g.stopped {
                return Ok(());
            }
            None
        };

        let (
            new_cursor,
            new_state,
            mut runs,
            removed_runs,
            older_cursor,
            is_snapshot,
            committed_assistant_message,
        ) = match update {
            ConversationUpdates::Snapshot {
                cursor,
                messages,
                older_cursor,
                state,
                ..
            } => {
                if let Some(entries) = next_entries.as_mut() {
                    for entry in messages {
                        entries.insert(entry.message.id.clone(), entry);
                    }
                }
                (
                    cursor,
                    state,
                    Vec::new(),
                    HashSet::new(),
                    older_cursor,
                    true,
                    false,
                )
            }
            ConversationUpdates::Delta {
                cursor,
                upserts,
                removed_message_ids,
                run_upserts,
                removed_run_ids,
                state,
                ..
            } => {
                let has_assistant_upsert = upserts.iter().any(|entry| {
                    entry.message.role == ChatRole::Assistant
                        && !entry.message.content.trim().is_empty()
                });
                if let Some(entries) = next_entries.as_mut() {
                    for id in removed_message_ids {
                        entries.remove(&id);
                    }
                    for entry in upserts {
                        entries.insert(entry.message.id.clone(), entry);
                    }
                }
                (
                    cursor,
                    state,
                    run_upserts,
                    removed_run_ids.into_iter().collect::<HashSet<_>>(),
                    None,
                    false,
                    has_assistant_upsert,
                )
            }
        };

        let (observed_ids, existing_active_id) = {
            let g = inner.lock().await;
            if g.stopped {
                return Ok(());
            }
            let active_id = new_state
                .as_ref()
                .or(g.state.as_ref())
                .and_then(|s| s.active_run.as_ref())
                .map(|r| r.id.clone());
            (g.observed_run_ids.clone(), active_id)
        };

        let terminal_ids: HashSet<String> = runs
            .iter()
            .filter(|r| r.is_terminal())
            .map(|r| r.id.clone())
            .collect();
        let mut extra_removed_runs = removed_runs;
        for id in observed_ids {
            if Some(&id) == existing_active_id.as_ref()
                || terminal_ids.contains(&id)
                || extra_removed_runs.contains(&id)
            {
                continue;
            }
            match api.get_run(&id).await {
                Ok(detail) => runs.push(detail.snapshot),
                Err(err) if err.status_code == Some(404) => {
                    extra_removed_runs.insert(id);
                }
                Err(err) => return Err(err),
            }
        }

        let sorted_messages = next_entries.as_ref().map(sort_entries_to_messages);

        let mut g = inner.lock().await;
        if g.stopped {
            return Ok(());
        }
        if let Some(entries) = next_entries {
            g.entries = entries;
        }
        if let Some(messages) = sorted_messages {
            g.messages = messages;
        }
        if is_snapshot {
            g.older_cursor = older_cursor;
            g.loading_older = false;
        }
        if let Some(state) = new_state {
            g.clear_stale_live_draft(Some(&state), committed_assistant_message);
            if let Some(active) = &state.active_run {
                g.observed_run_ids.insert(active.id.clone());
            }
            g.state = Some(state);
        } else if committed_assistant_message {
            g.clear_stale_live_draft(None, true);
        }
        g.cursor = Some(new_cursor);
        g.error = None;
        let mut failed_runs = Vec::new();
        for run in &runs {
            if run.is_terminal()
                && g.live_draft
                    .as_ref()
                    .is_some_and(|draft| draft.run_id == run.id)
            {
                g.live_draft = None;
            }
            if let Some(failed) = g.observe_terminal(run) {
                failed_runs.push(failed);
            }
        }
        for id in extra_removed_runs {
            g.observed_run_ids.remove(&id);
            if g.live_draft
                .as_ref()
                .is_some_and(|draft| draft.run_id == id)
            {
                g.live_draft = None;
            }
        }
        g.emit(failed_runs);
        Ok(())
    }
}

fn sort_entries_to_messages(entries: &HashMap<String, DisplayMessage>) -> Arc<Vec<ChatMessage>> {
    let mut sorted: Vec<&DisplayMessage> = entries.values().collect();
    sorted.sort_by(|a, b| a.order.cmp_order(&b.order));
    Arc::new(sorted.into_iter().map(|d| d.message.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_immediately_after_start_aborts_all_background_tasks() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let api = Arc::new(
            ApiClient::new(
                "http://127.0.0.1:9",
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            )
            .expect("valid test api client"),
        );

        let (feed, _rx) = ConversationFeed::start(&rt, api, "desktop");
        {
            let tasks = feed.tasks.lock().expect("tasks mutex");
            assert_eq!(
                tasks.len(),
                3,
                "start() must register all tasks synchronously"
            );
        }

        rt.block_on(feed.stop());
        assert_eq!(feed.tasks.lock().expect("tasks mutex").len(), 0);
    }

    #[test]
    fn feed_snapshot_shares_arc_messages_without_cloning_vec() {
        use crate::models::{ChatRole, DisplayOrder};

        let mut entries = HashMap::new();
        entries.insert(
            "m2".to_owned(),
            DisplayMessage {
                message: ChatMessage {
                    id: "m2".to_owned(),
                    role: ChatRole::Assistant,
                    content: "second".to_owned(),
                    tool_calls: None,
                    rich_content: None,
                    thinking: None,
                    created_at: None,
                    trace_id: None,
                },
                order: DisplayOrder {
                    created_at_text: "2026-12-03T10:00:01Z".to_owned(),
                    stream: 0,
                    position: "2".to_owned(),
                },
            },
        );
        entries.insert(
            "m1".to_owned(),
            DisplayMessage {
                message: ChatMessage {
                    id: "m1".to_owned(),
                    role: ChatRole::User,
                    content: "first".to_owned(),
                    tool_calls: None,
                    rich_content: None,
                    thinking: None,
                    created_at: None,
                    trace_id: None,
                },
                order: DisplayOrder {
                    created_at_text: "2026-12-03T10:00:00Z".to_owned(),
                    stream: 0,
                    position: "1".to_owned(),
                },
            },
        );

        let messages = sort_entries_to_messages(&entries);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].id, "m1");
        assert_eq!(messages[1].id, "m2");

        let cloned = Arc::clone(&messages);
        assert!(Arc::ptr_eq(&messages, &cloned));
    }

    #[test]
    fn live_delta_accumulates_resets_and_clears_on_durable_commit() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let api = Arc::new(
            ApiClient::new(
                "http://127.0.0.1:9",
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            )
            .unwrap(),
        );
        let (updates_tx, mut updates_rx) = mpsc::unbounded_channel();
        let mut inner = FeedInner {
            api,
            conversation_id: "desktop".to_owned(),
            entries: HashMap::new(),
            messages: Arc::new(Vec::new()),
            state: None,
            live_draft: None,
            cursor: None,
            older_cursor: None,
            loading_older: false,
            connected: true,
            error: None,
            observed_run_ids: HashSet::new(),
            reported_run_ids: HashSet::new(),
            dirty: false,
            stopped: false,
            updates_tx,
        };

        assert!(inner.apply_live_delta(LiveStreamDeltaEvent {
            run_id: "r1".to_owned(),
            text_delta: "Hello".to_owned(),
            thinking_delta: "plan".to_owned(),
            reset: false,
        }));
        assert!(inner.apply_live_delta(LiveStreamDeltaEvent {
            run_id: "r1".to_owned(),
            text_delta: " world".to_owned(),
            thinking_delta: String::new(),
            reset: false,
        }));
        inner.emit(Vec::new());
        let snap = rt.block_on(updates_rx.recv()).unwrap();
        let draft = snap.live_draft.expect("live draft");
        assert_eq!(draft.run_id, "r1");
        assert_eq!(draft.text, "Hello world");
        assert_eq!(draft.thinking, "plan");

        // Tool start / DraftReset clears the live draft.
        assert!(inner.apply_live_delta(LiveStreamDeltaEvent {
            run_id: "r1".to_owned(),
            text_delta: String::new(),
            thinking_delta: String::new(),
            reset: true,
        }));
        assert!(inner.live_draft.is_none());

        // Subsequent text streams again, then clears when durable assistant message lands.
        assert!(inner.apply_live_delta(LiveStreamDeltaEvent {
            run_id: "r1".to_owned(),
            text_delta: "Final".to_owned(),
            thinking_delta: String::new(),
            reset: false,
        }));
        inner.clear_stale_live_draft(None, true);
        assert!(inner.live_draft.is_none());
    }
}
