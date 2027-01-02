use std::sync::Arc;

use gpui::Context;

use super::app::AppState;
use super::types::{
    FEED_METADATA_COOLDOWN, SnapshotMetadataRefresh, classify_snapshot_metadata_refresh,
};
use crate::client::{ConversationFeed, FeedSnapshot};
use crate::models::{ChatMessage, ConversationRun, TeamMessage};
use crate::views::chat::is_human;

pub(super) struct FeedApplyOutcome {
    pub(super) refresh: SnapshotMetadataRefresh,
    pub(super) notify: bool,
}

/// Converts a standard conversation message from `bot:{bot_id}` into the peer chat row format.
pub(super) fn chat_message_to_direct(bot_id: &str, msg: &ChatMessage) -> Option<TeamMessage> {
    let (from_agent, to_agent) = match msg.role {
        crate::models::ChatRole::User => ("operator".to_owned(), bot_id.to_owned()),
        crate::models::ChatRole::Assistant if !msg.content.trim().is_empty() => {
            (bot_id.to_owned(), "operator".to_owned())
        }
        _ => return None,
    };
    Some(TeamMessage {
        id: msg.id.clone(),
        from_agent,
        to_agent,
        content: msg.content.clone(),
        read: true,
        created_at: msg.created_at.clone().unwrap_or_default(),
        state: "delivered".to_owned(),
        reply_to_message_id: None,
        failure_reason: None,
        kind: None,
        mission_id: None,
        loop_id: None,
        rich_content: msg.rich_content.clone(),
    })
}

impl AppState {
    pub(super) fn stop_feed(&mut self) {
        self.stop_peer_feed();
        if let Some(feed) = self.feed.take() {
            let rt = Arc::clone(&self.runtime);
            rt.spawn(async move {
                feed.stop().await;
            });
        }
    }

    pub(super) fn stop_peer_feed(&mut self) {
        self.peer_feed_generation = self.peer_feed_generation.wrapping_add(1);
        if let Some(feed) = self.peer_feed.take() {
            self.runtime.spawn(async move { feed.stop().await });
        }
        if self.peer_conversation_state.take().is_some() {
            self.conv_state_version = self.conv_state_version.wrapping_add(1);
        }
    }

    pub(super) fn start_peer_feed(&mut self, cx: &mut Context<Self>) {
        self.stop_peer_feed();
        let (Some(bot_id), Some(api)) = (self.active_peer_bot_id(), self.api.clone()) else {
            return;
        };
        let conversation = format!("bot:{bot_id}");
        let generation = self.peer_feed_generation;
        let (feed, mut rx) = ConversationFeed::start(&self.runtime, api, conversation.clone());
        let refresh = Arc::clone(&feed);
        self.runtime.spawn(async move { refresh.refresh().await });
        self.peer_feed = Some(feed);
        cx.spawn(async move |this, cx| {
            while let Some(snapshot) = rx.recv().await {
                if this
                    .update(cx, |state, cx| {
                        if state.apply_peer_feed_snapshot(snapshot, &bot_id, generation) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_peer_feed_snapshot(
        &mut self,
        snapshot: FeedSnapshot,
        bot_id: &str,
        generation: u64,
    ) -> bool {
        let conversation = format!("bot:{bot_id}");
        if self.peer_feed_generation != generation
            || self.active_peer_bot_id().as_deref() != Some(bot_id)
            || snapshot.conversation_id != conversation
        {
            return false;
        }
        let mut changed = false;
        if snapshot.loaded {
            if self.direct_messages_loaded_for.as_deref() != Some(bot_id) {
                self.direct_messages_loaded_for = Some(bot_id.to_owned());
                self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
                changed = true;
            }
            let items: Vec<TeamMessage> = snapshot
                .messages
                .iter()
                .filter_map(|msg| chat_message_to_direct(bot_id, msg))
                .collect();
            let prev_version = self.direct_messages_version;
            self.store_direct_bot_messages(bot_id, items);
            if self.direct_messages_version != prev_version {
                changed = true;
            }
        }
        if let Some(next) = snapshot.state
            && self.peer_conversation_state.as_ref() != Some(&next)
        {
            self.peer_conversation_state = Some(next);
            self.conv_state_version = self.conv_state_version.wrapping_add(1);
            changed = true;
        }
        changed
    }

    fn refresh_feed_metadata(&mut self, cx: &mut Context<Self>) {
        self.refresh_agents(cx);
        self.refresh_conversations(cx);
        if let Some(bot_id) = self.active_peer_bot_id() {
            self.refresh_direct_bot_messages(bot_id, cx);
        }
    }

    pub(super) fn start_feed(&mut self, cx: &mut Context<Self>) {
        if let Some(feed) = self.feed.take() {
            self.runtime.spawn(async move { feed.stop().await });
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.feed_generation = self.feed_generation.wrapping_add(1);
        let feed_gen = self.feed_generation;
        self.pending_metadata_debounce = false;

        let (feed, mut rx) =
            ConversationFeed::start(&self.runtime, api, self.active_conversation_id.clone());
        let feed_for_refresh = Arc::clone(&feed);
        self.runtime.spawn(async move {
            feed_for_refresh.refresh().await;
        });
        self.feed = Some(feed);

        cx.spawn(async move |this, cx| {
            while let Some(snapshot) = rx.recv().await {
                let updated = this.update(cx, |state, cx| {
                    let outcome = state.apply_feed_snapshot_outcome(snapshot);
                    match outcome.refresh {
                        SnapshotMetadataRefresh::Immediate => {
                            state.pending_metadata_debounce = false;
                            state.last_feed_metadata_refresh = Some(std::time::Instant::now());
                            state.refresh_feed_metadata(cx);
                        }
                        SnapshotMetadataRefresh::Debounced => {
                            let elapsed_ready = state
                                .last_feed_metadata_refresh
                                .is_none_or(|t| t.elapsed() >= FEED_METADATA_COOLDOWN);
                            if elapsed_ready {
                                state.pending_metadata_debounce = false;
                                state.last_feed_metadata_refresh = Some(std::time::Instant::now());
                                state.refresh_feed_metadata(cx);
                            } else if !state.pending_metadata_debounce {
                                state.pending_metadata_debounce = true;
                                let wait_for = state
                                    .last_feed_metadata_refresh
                                    .map(|t| FEED_METADATA_COOLDOWN.saturating_sub(t.elapsed()))
                                    .unwrap_or(FEED_METADATA_COOLDOWN);
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor().timer(wait_for).await;
                                    let _ = this.update(cx, |state, cx| {
                                        if state.feed_generation == feed_gen
                                            && state.pending_metadata_debounce
                                        {
                                            state.pending_metadata_debounce = false;
                                            state.last_feed_metadata_refresh =
                                                Some(std::time::Instant::now());
                                            state.refresh_feed_metadata(cx);
                                        }
                                    });
                                })
                                .detach();
                            }
                        }
                        SnapshotMetadataRefresh::None => {}
                    }
                    if outcome.notify {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn server_message_count(&self) -> usize {
        self.messages
            .iter()
            .filter(|m| !m.id.starts_with("optimistic-"))
            .count()
    }

    pub(super) fn server_direct_message_count(&self) -> usize {
        self.direct_bot_messages
            .iter()
            .filter(|m| !m.id.starts_with("optimistic-"))
            .count()
    }

    fn apply_optimistic_to_snapshot(
        &mut self,
        conversation_id: &str,
        snapshot_messages: Arc<Vec<ChatMessage>>,
    ) -> Arc<Vec<ChatMessage>> {
        let mut matched = vec![false; snapshot_messages.len()];
        let mut kept = Vec::with_capacity(self.pending_optimistic_messages.len());
        let mut min_next_base_len: usize = 0;
        for mut opt in std::mem::take(&mut self.pending_optimistic_messages) {
            if opt.conversation_id != conversation_id {
                kept.push(opt);
                continue;
            }
            let effective_base = opt.base_len.max(min_next_base_len);
            let target = opt.message.content.trim();
            if let Some((idx, _)) = snapshot_messages
                .iter()
                .enumerate()
                .skip(effective_base)
                .find(|(idx, m)| {
                    !matched[*idx]
                        && m.role == crate::models::ChatRole::User
                        && m.content.trim() == target
                })
            {
                matched[idx] = true;
                min_next_base_len = min_next_base_len.max(idx + 1);
            } else {
                opt.base_len = effective_base;
                kept.push(opt);
            }
        }
        self.pending_optimistic_messages = kept;
        let pending: Vec<ChatMessage> = self
            .pending_optimistic_messages
            .iter()
            .filter(|opt| opt.conversation_id == conversation_id)
            .map(|opt| opt.message.clone())
            .collect();
        if pending.is_empty() {
            return snapshot_messages;
        }
        let mut merged = (*snapshot_messages).clone();
        merged.extend(pending);
        Arc::new(merged)
    }

    pub(super) fn apply_optimistic_to_direct_messages(
        &mut self,
        bot_id: &str,
        mut items: Vec<TeamMessage>,
    ) -> Vec<TeamMessage> {
        let mut matched = vec![false; items.len()];
        let mut kept = Vec::with_capacity(self.pending_optimistic_direct_messages.len());
        let mut min_next_base_len: usize = 0;
        for mut opt in std::mem::take(&mut self.pending_optimistic_direct_messages) {
            if opt.bot_id != bot_id {
                kept.push(opt);
                continue;
            }
            let effective_base = opt.base_len.max(min_next_base_len);
            let target = opt.message.content.trim();
            if let Some((idx, _)) =
                items
                    .iter()
                    .enumerate()
                    .skip(effective_base)
                    .find(|(idx, m)| {
                        !matched[*idx]
                            && is_human(&m.from_agent)
                            && m.to_agent == bot_id
                            && m.content.trim() == target
                    })
            {
                matched[idx] = true;
                min_next_base_len = min_next_base_len.max(idx + 1);
            } else {
                opt.base_len = effective_base;
                kept.push(opt);
            }
        }
        self.pending_optimistic_direct_messages = kept;
        items.extend(
            self.pending_optimistic_direct_messages
                .iter()
                .filter(|opt| opt.bot_id == bot_id)
                .map(|opt| opt.message.clone()),
        );
        items
    }

    /// True while holding the bot's working indicator for a short natural reading beat right
    /// after the operator sends a message.
    pub fn main_status_held(&self, now: std::time::Instant) -> bool {
        self.main_status_reveal_at.is_some_and(|at| now < at)
    }

    pub fn hold_main_status_until(&mut self, at: std::time::Instant) {
        self.main_status_reveal_at = Some(at);
    }

    pub fn clear_main_status_hold(&mut self) {
        self.main_status_reveal_at = None;
    }

    pub(crate) fn has_pending_user_send(&self, is_main: bool, bot_id: &str) -> bool {
        if is_main {
            self.pending_optimistic_messages
                .iter()
                .any(|opt| opt.conversation_id == self.active_conversation_id)
        } else {
            self.pending_optimistic_direct_messages
                .iter()
                .any(|opt| opt.bot_id == bot_id)
        }
    }

    pub(super) fn remove_optimistic_message(
        &mut self,
        optimistic_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.pending_optimistic_messages
            .retain(|opt| opt.message.id != optimistic_id);
        if self.messages.iter().any(|m| m.id == optimistic_id) {
            let filtered: Vec<ChatMessage> = self
                .messages
                .iter()
                .filter(|m| m.id != optimistic_id)
                .cloned()
                .collect();
            self.messages = Arc::new(filtered);
            self.messages_version = self.messages_version.wrapping_add(1);
            cx.notify();
        }
    }

    pub(super) fn remove_optimistic_direct_message(
        &mut self,
        optimistic_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.pending_optimistic_direct_messages
            .retain(|opt| opt.message.id != optimistic_id);
        let before = self.direct_bot_messages.len();
        self.direct_bot_messages.retain(|m| m.id != optimistic_id);
        if self.direct_bot_messages.len() != before {
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
            cx.notify();
        }
    }

    pub(super) fn apply_feed_snapshot_outcome(
        &mut self,
        snapshot: FeedSnapshot,
    ) -> FeedApplyOutcome {
        if snapshot.conversation_id != self.active_conversation_id {
            return FeedApplyOutcome {
                refresh: SnapshotMetadataRefresh::None,
                notify: false,
            };
        }
        let prev_len = self.messages.len();
        let loaded_changed = snapshot.loaded && !self.messages_loaded;
        self.messages_loaded |= snapshot.loaded;
        if loaded_changed {
            // The transcript's cache keys on the version: the skeleton gives way.
            self.messages_version = self.messages_version.wrapping_add(1);
        }
        // Keep hydrated cached messages visible while ConversationFeed finishes its initial sync.
        let keep_cached_until_synced = self.messages_loaded && !snapshot.loaded;
        let next_messages = if keep_cached_until_synced {
            Arc::clone(&self.messages)
        } else {
            self.apply_optimistic_to_snapshot(&snapshot.conversation_id, snapshot.messages.clone())
        };
        let messages_changed =
            !Arc::ptr_eq(&self.messages, &next_messages) && *self.messages != *next_messages;
        let prev_run_active = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
        let prev_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));

        if messages_changed {
            self.messages = next_messages;
            self.messages_version = self.messages_version.wrapping_add(1);
        }
        if snapshot.loaded
            && let Some(identity) = self.server_identity()
        {
            let server_msgs: Vec<ChatMessage> = snapshot
                .messages
                .iter()
                .filter(|m| !m.id.starts_with("optimistic-"))
                .cloned()
                .collect();
            let conv_id = snapshot.conversation_id.clone();
            let has_older = snapshot.has_older;
            let rt = self.runtime().clone();
            crate::client::cache::app::update_chats(&identity, rt.handle(), |chats| {
                chats.put_conversation(conv_id, server_msgs, has_older);
            });
        }

        let older_changed = if keep_cached_until_synced {
            false
        } else {
            let changed = self.has_older_messages != snapshot.has_older
                || self.loading_older_messages != snapshot.loading_older;
            self.has_older_messages = snapshot.has_older;
            self.loading_older_messages = snapshot.loading_older;
            changed
        };

        let state_changed = if snapshot.state.is_some() && self.conversation_state != snapshot.state
        {
            self.conversation_state = snapshot.state;
            self.conv_state_version = self.conv_state_version.wrapping_add(1);
            true
        } else {
            false
        };

        let live_draft_changed = self.live_draft != snapshot.live_draft;
        if live_draft_changed {
            self.live_draft = snapshot.live_draft;
            self.live_draft_version = self.live_draft_version.wrapping_add(1);
        }

        let connected_changed = self.feed_connected != snapshot.connected;
        self.feed_connected = snapshot.connected;
        let error_changed = self.feed_error != snapshot.error;
        self.feed_error = snapshot.error;
        let failed_changed = if let Some(failed) = snapshot.failed_runs.into_iter().last() {
            self.last_error = failed
                .error
                .or_else(|| Some(format!("Run {} failed", failed.id)));
            true
        } else {
            false
        };

        let next_run_active = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
        let next_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));
        let len_or_ptr_changed = messages_changed || self.messages.len() != prev_len;
        let run_changed = prev_run != next_run;

        FeedApplyOutcome {
            refresh: classify_snapshot_metadata_refresh(
                prev_run_active,
                next_run_active,
                len_or_ptr_changed,
                run_changed,
            ),
            notify: len_or_ptr_changed
                || loaded_changed
                || state_changed
                || live_draft_changed
                || connected_changed
                || error_changed
                || failed_changed
                || older_changed,
        }
    }

    #[cfg(test)]
    pub(super) fn apply_feed_snapshot(&mut self, snapshot: FeedSnapshot) -> bool {
        self.apply_feed_snapshot_outcome(snapshot).refresh != SnapshotMetadataRefresh::None
    }
}
