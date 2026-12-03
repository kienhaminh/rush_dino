use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;

use crate::client::api::{ApiClient, ApiError};
use crate::models::{
    ChatMessage, ConversationRun, ConversationState, ConversationUpdates, DisplayMessage,
};

#[derive(Debug, Clone, Default)]
pub struct FeedSnapshot {
    pub conversation_id: String,
    pub messages: Arc<Vec<ChatMessage>>,
    pub state: Option<ConversationState>,
    pub has_older: bool,
    pub loading_older: bool,
    pub connected: bool,
    pub error: Option<String>,
    pub failed_runs: Vec<ConversationRun>,
}

struct FeedInner {
    api: Arc<ApiClient>,
    conversation_id: String,
    entries: HashMap<String, DisplayMessage>,
    messages: Arc<Vec<ChatMessage>>,
    state: Option<ConversationState>,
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
            has_older: self.older_cursor.is_some(),
            loading_older: self.loading_older,
            connected: self.connected,
            error: self.error.clone(),
            failed_runs,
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
                    .watch_conversation_events(&cid, conn_tx.clone(), chg_tx.clone())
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

        let feed_dispatch = Arc::clone(&feed);
        let dispatch_task = runtime.spawn(async move {
            loop {
                tokio::select! {
                    Some(is_connected) = conn_rx.recv() => {
                        let mut g = feed_dispatch.inner.lock().await;
                        if g.stopped {
                            return;
                        }
                        g.connected = is_connected;
                        g.emit(Vec::new());
                    }
                    Some(()) = chg_rx.recv() => {
                        feed_dispatch.refresh().await;
                    }
                    else => return,
                }
            }
        });

        let feed_poll = Arc::clone(&feed);
        let poll_task = runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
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

        let (new_cursor, new_state, mut runs, removed_runs, older_cursor, is_snapshot) =
            match update {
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
            if let Some(active) = &state.active_run {
                g.observed_run_ids.insert(active.id.clone());
            }
            g.state = Some(state);
        }
        g.cursor = Some(new_cursor);
        g.error = None;
        let mut failed_runs = Vec::new();
        for run in &runs {
            if let Some(failed) = g.observe_terminal(run) {
                failed_runs.push(failed);
            }
        }
        for id in extra_removed_runs {
            g.observed_run_ids.remove(&id);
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
            assert_eq!(tasks.len(), 3, "start() must register all tasks synchronously");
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
}
