//! Needs you: everything waiting for the user across every chat and bot (questions, approvals,
//! paused routine runs), read from the server's one list of waiting requests. Answering in the
//! sheet or in a chat answers the same request, so it leaves both. The drawing is
//! `shell::needs_you`.

use gpui::Context;
use serde_json::Value;

use super::{AppState, NavSection};
use crate::models::InputRequest;

/// What the user does with a waiting request from the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NeedsYouKind {
    Paused,
    Approval,
    /// A question, form or computer request: answered in its chat.
    Question,
}

pub(crate) fn needs_you_kind(request: &InputRequest) -> NeedsYouKind {
    if request.paused.is_some() {
        NeedsYouKind::Paused
    } else if request.approval.is_some() {
        NeedsYouKind::Approval
    } else {
        NeedsYouKind::Question
    }
}

/// The bot a request in `desktop-peer:<bot>` belongs to; other chats are Main's.
pub(crate) fn peer_bot_of(request: &InputRequest) -> Option<&str> {
    request
        .conversation_id
        .as_deref()?
        .strip_prefix("desktop-peer:")
        .filter(|bot| !bot.is_empty())
}

/// Newest first, as the server lists them; a list from an older server is sorted the same way.
pub(crate) fn sorted_needs_you(mut items: Vec<InputRequest>) -> Vec<InputRequest> {
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    items
}

impl AppState {
    /// Re-reads what waits for the user. Runs on the 5-second poll and after each answer.
    pub(crate) fn refresh_needs_you(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.needs_you_request = self.needs_you_request.wrapping_add(1);
        let request = self.needs_you_request;
        let generation = self.connection_generation;
        let bg_api = api.clone();
        self.spawn_tokio(
            cx,
            async move {
                tokio::join!(
                    api.list_input_requests(),
                    bg_api.get_json("/api/background/status")
                )
            },
            move |state, (result, bg_result), cx| {
                if generation != state.connection_generation || request != state.needs_you_request {
                    return;
                }
                let mut changed = false;
                // One failed read keeps the last list instead of emptying it.
                if let Ok(items) = result {
                    let items = sorted_needs_you(items);
                    if state.needs_you != items {
                        state.needs_you = items;
                        if state.needs_you.is_empty() {
                            state.needs_you_open = false;
                        }
                        changed = true;
                    }
                }
                if let Ok(status) = bg_result
                    && let Ok(parsed) = crate::views::settings::background::parse_status(&status)
                {
                    let count = parsed.active_runs.len();
                    if state.active_background_runs != count {
                        state.active_background_runs = count;
                        changed = true;
                    }
                    let subagents: Vec<_> = parsed
                        .active_runs
                        .into_iter()
                        .filter(|run| run.source.starts_with("subagent:"))
                        .collect();
                    if state.active_subagents != subagents {
                        state.active_subagents = subagents;
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            },
        );
    }

    /// Aborts a live child subagent run from the inline chat activity strip.
    pub(crate) fn abort_subagent_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.active_subagents.retain(|run| run.id != run_id);
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.abort_run(&run_id).await },
            |state, _, cx| {
                state.refresh_needs_you(cx);
            },
        );
    }

    pub(crate) fn toggle_needs_you(&mut self, cx: &mut Context<Self>) {
        self.needs_you_open = !self.needs_you_open && !self.needs_you.is_empty();
        if self.needs_you_open {
            self.refresh_needs_you(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_needs_you(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.needs_you_open) {
            cx.notify();
        }
    }

    /// Answers `request_id` from the sheet; the row leaves at once.
    pub(crate) fn answer_needs_you(
        &mut self,
        request_id: String,
        values: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        self.needs_you
            .retain(|request| request.request_id != request_id);
        if self.needs_you.is_empty() {
            self.needs_you_open = false;
        }
        self.resolve_input_request(request_id, values, cx);
        cx.notify();
    }

    /// Opens the chat `request` waits in, where its full card is.
    pub(crate) fn open_needs_you(&mut self, request: &InputRequest, cx: &mut Context<Self>) {
        self.needs_you_open = false;
        if let Some(bot) = peer_bot_of(request) {
            self.open_bot_chat(bot.to_owned(), cx);
            return;
        }
        self.select_bot(Some("main".to_owned()), cx);
        if let Some(conversation) = request.conversation_id.clone() {
            self.select_conversation(conversation, cx);
        }
        self.navigate(NavSection::Chat, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InputRequestPayload, InputRequestSpec};

    fn request(id: &str, conversation: &str, created_at: &str) -> InputRequest {
        InputRequest {
            request_id: id.to_owned(),
            computer: None,
            approval: None,
            paused: None,
            agent_id: None,
            session_id: None,
            conversation_id: Some(conversation.to_owned()),
            run_id: None,
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    kind: "question".to_owned(),
                    version: 1,
                    columns: 1,
                    sections: Vec::new(),
                    title: "Which one?".to_owned(),
                    description: None,
                    submit_label: None,
                    cancel_label: None,
                    fields: Vec::new(),
                },
            },
            created_at: Some(created_at.to_owned()),
        }
    }

    #[test]
    fn requests_sort_newest_first_and_peer_chats_name_their_bot() {
        let items = sorted_needs_you(vec![
            request("old", "desktop", "2026-12-18T07:00:00Z"),
            request("new", "desktop-peer:scout", "2026-12-18T08:00:00Z"),
        ]);
        assert_eq!(items[0].request_id, "new");
        assert_eq!(peer_bot_of(&items[0]), Some("scout"));
        assert_eq!(peer_bot_of(&items[1]), None);
        assert_eq!(needs_you_kind(&items[1]), NeedsYouKind::Question);
    }
}
