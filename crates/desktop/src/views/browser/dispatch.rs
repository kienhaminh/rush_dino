//! Async dispatch and reply polling for Built-in Browser feedback pins.
//!
//! Routes feedback directly into real RushDino conversations (Group via `parentId`, Peer Bot via
//! `assign_agent_work_with_id`, Main via `submit_chat_with_id`) and polls replies so native GPUI
//! mini-thread popovers stay live without injecting chat text into WebKit.

use std::path::PathBuf;

use gpui::Context;
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use super::BrowserPane;
use crate::browser::pins::{
    BrowserPin, PinReply, PinStatus, PinTarget, PinThreadRef, format_feedback_message,
    format_followup_message,
};
use crate::models::{ChatRole, TeamMessage};
use crate::views::composer::attached_source_text;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupSummary {
    pub id: String,
    pub title: String,
}

#[derive(Deserialize)]
struct GroupListResponse {
    items: Vec<GroupSummary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupMessageDto {
    id: String,
    seq: i64,
    author: String,
    body: String,
    parent_id: Option<String>,
    created_at: String,
    #[serde(default)]
    silent: bool,
}

#[derive(Deserialize)]
struct GroupDetailResponse {
    messages: Vec<GroupMessageDto>,
}

impl BrowserPane {
    /// Refreshes the list of Groups available in the pin target picker / `@` autocomplete.
    pub(super) fn refresh_groups(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let runtime = self.app_state.read(cx).runtime().handle().clone();
        cx.spawn(async move |this, cx| {
            let task =
                runtime.spawn(async move { api.get::<GroupListResponse>("/api/groups").await });
            let Ok(Ok(resp)) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.groups = resp.items;
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends one pin or a batch of draft pins to `target` and links them to the resulting chat
    /// message/thread so mini-thread replies sync back live.
    pub(super) fn send_pins(
        &mut self,
        pin_ids: Vec<String>,
        target: PinTarget,
        note_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if pin_ids.is_empty() {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.set_notice("Reconnect to send feedback.", cx);
            return;
        };

        let snapshot: Vec<BrowserPin> = pin_ids
            .iter()
            .filter_map(|id| self.pins.get(id).cloned())
            .collect();
        if snapshot.is_empty() {
            return;
        }

        let batch_id = (snapshot.len() > 1).then(|| uuid::Uuid::new_v4().to_string());
        let request_id = uuid::Uuid::new_v4().to_string();
        let conversation_id = self.app_state.read(cx).active_conversation_id.clone();

        let refs: Vec<&BrowserPin> = snapshot.iter().collect();
        let base_body = format_feedback_message(&refs, note_override.as_deref());
        let shot_paths: Vec<PathBuf> = snapshot
            .iter()
            .filter(|p| p.attach_screenshot)
            .filter_map(|p| p.screenshot_path.clone())
            .filter(|p| p.is_file())
            .collect();

        for id in &pin_ids {
            self.sending_pin_ids.insert(id.clone());
            if let Some(pin) = self.pins.get_mut(id) {
                if let Some(note) = &note_override
                    && snapshot.len() == 1
                {
                    pin.note = note.trim().to_owned();
                }
                pin.target = Some(target.clone());
                pin.batch_id = batch_id.clone();
                pin.status = PinStatus::Waiting;
                pin.unread = false;
            }
        }
        let _ = self.pins.save();
        self.last_target = Some(target.clone());
        self.sync_overlay_pins();
        cx.notify();

        let runtime = self.app_state.read(cx).runtime().handle().clone();
        let sent_at = chrono::Utc::now().to_rfc3339();
        let target_clone = target.clone();
        let req_id_clone = request_id.clone();
        let conv_id_clone = conversation_id.clone();

        cx.spawn(async move |this, cx| {
            let outcome = runtime
                .spawn(async move {
                    let uploaded = if shot_paths.is_empty() {
                        Vec::new()
                    } else {
                        api.upload_chat_attachments(shot_paths).await?
                    };
                    let body = attached_source_text(&base_body, &uploaded);
                    match target_clone {
                        PinTarget::Group { group_id, .. } => {
                            let path = format!("/api/groups/{group_id}/messages");
                            let payload = json!({
                                "body": body,
                                "parentId": serde_json::Value::Null,
                                "silent": false,
                                "requestId": req_id_clone,
                            });
                            let msg: GroupMessageDto =
                                api.send_json(Method::POST, &path, Some(&payload)).await?;
                            Ok::<_, crate::client::ApiError>(PinThreadRef::Group {
                                group_id,
                                root_message_id: msg.id,
                            })
                        }
                        PinTarget::Peer { bot_id, .. } => {
                            api.assign_agent_work_with_id(&bot_id, &body, &req_id_clone)
                                .await?;
                            Ok(PinThreadRef::Peer {
                                bot_id,
                                root_request_id: req_id_clone,
                                sent_at,
                                seen_message_ids: Vec::new(),
                            })
                        }
                        PinTarget::Main => {
                            let run = api
                                .submit_chat_with_id(&body, &conv_id_clone, None, &req_id_clone)
                                .await?;
                            Ok(PinThreadRef::Main {
                                conversation_id: conv_id_clone,
                                root_request_id: req_id_clone,
                                run_id: (!run.id.is_empty()).then_some(run.id),
                                sent_at,
                                seen_message_ids: Vec::new(),
                            })
                        }
                    }
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                for id in &pin_ids {
                    this.sending_pin_ids.remove(id);
                }
                match outcome {
                    Ok(Ok(thread)) => {
                        for id in &pin_ids {
                            if let Some(pin) = this.pins.get_mut(id) {
                                pin.thread = Some(thread.clone());
                                pin.status = PinStatus::Waiting;
                            }
                        }
                        let _ = this.pins.save();
                        let label = if pin_ids.len() > 1 {
                            format!(
                                "Sent {} comments to {}",
                                pin_ids.len(),
                                target.display_name()
                            )
                        } else {
                            format!("Sent to {}", target.display_name())
                        };
                        this.set_notice(label, cx);
                        if matches!(target, PinTarget::Peer { .. }) {
                            let bot_id = match &target {
                                PinTarget::Peer { bot_id, .. } => bot_id.clone(),
                                _ => unreachable!(),
                            };
                            this.app_state
                                .update(cx, |s, cx| s.refresh_direct_bot_messages(bot_id, cx));
                        }
                    }
                    Ok(Err(err)) => {
                        for id in &pin_ids {
                            if let Some(pin) = this.pins.get_mut(id) {
                                pin.status = PinStatus::Draft;
                            }
                        }
                        let _ = this.pins.save();
                        this.set_notice(format!("Could not send feedback: {}", err.message), cx);
                    }
                    Err(err) => {
                        for id in &pin_ids {
                            if let Some(pin) = this.pins.get_mut(id) {
                                pin.status = PinStatus::Draft;
                            }
                        }
                        let _ = this.pins.save();
                        this.set_notice(format!("Could not send feedback: {err}"), cx);
                    }
                }
                this.sync_overlay_pins();
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends a follow-up reply inside an existing pin mini-thread.
    pub(super) fn send_pin_followup(
        &mut self,
        pin_id: String,
        reply_text: String,
        fresh_screenshot: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let trimmed = reply_text.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let Some(pin) = self.pins.get(&pin_id).cloned() else {
            return;
        };
        let Some(thread) = pin.thread.clone() else {
            return;
        };
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.set_notice("Reconnect to reply.", cx);
            return;
        };

        let request_id = uuid::Uuid::new_v4().to_string();
        let has_shot = fresh_screenshot.is_some();
        let body_text = format_followup_message(&pin, &trimmed, has_shot);
        let now = chrono::Utc::now().to_rfc3339();
        let optimistic_id = format!("local-reply-{request_id}");

        self.sending_pin_ids.insert(pin_id.clone());
        self.reloaded_pins.remove(&pin_id);
        if let Some(p) = self.pins.get_mut(&pin_id) {
            p.replies.push(PinReply {
                id: optimistic_id.clone(),
                author_id: "operator".to_owned(),
                author_name: "You".to_owned(),
                is_operator: true,
                body: trimmed,
                created_at: now.clone(),
            });
            p.status = PinStatus::Waiting;
            p.unread = false;
        }
        let _ = self.pins.save();
        self.sync_overlay_pins();
        cx.notify();

        let runtime = self.app_state.read(cx).runtime().handle().clone();
        let shot_id = format!("{pin_id}-followup-{}", uuid::Uuid::new_v4());
        cx.spawn(async move |this, cx| {
            let outcome = runtime
                .spawn(async move {
                    let uploaded = if let Some(png) = fresh_screenshot {
                        let path = crate::browser::pins::PinStore::save_screenshot(&shot_id, &png)
                            .map_err(|e| crate::client::ApiError::new(e, None, None))?;
                        api.upload_chat_attachments(vec![path]).await?
                    } else {
                        Vec::new()
                    };
                    let body = attached_source_text(&body_text, &uploaded);
                    match thread {
                        PinThreadRef::Group {
                            group_id,
                            root_message_id,
                        } => {
                            let path = format!("/api/groups/{group_id}/messages");
                            let payload = json!({
                                "body": body,
                                "parentId": root_message_id,
                                "silent": false,
                                "requestId": request_id,
                            });
                            let msg: GroupMessageDto =
                                api.send_json(Method::POST, &path, Some(&payload)).await?;
                            Ok::<_, crate::client::ApiError>(Some(msg.id))
                        }
                        PinThreadRef::Peer { bot_id, .. } => {
                            api.assign_agent_work_with_id(&bot_id, &body, &request_id)
                                .await?;
                            Ok(None)
                        }
                        PinThreadRef::Main {
                            conversation_id, ..
                        } => {
                            api.submit_chat_with_id(&body, &conversation_id, None, &request_id)
                                .await?;
                            Ok(None)
                        }
                    }
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.sending_pin_ids.remove(&pin_id);
                match outcome {
                    Ok(Ok(server_msg_id)) => {
                        if let Some(p) = this.pins.get_mut(&pin_id) {
                            if let Some(server_id) = server_msg_id
                                && let Some(reply) =
                                    p.replies.iter_mut().find(|r| r.id == optimistic_id)
                            {
                                reply.id = server_id;
                            }
                            if let Some(PinThreadRef::Peer { sent_at, .. })
                            | Some(PinThreadRef::Main { sent_at, .. }) = &mut p.thread
                            {
                                *sent_at = now;
                            }
                        }
                        let _ = this.pins.save();
                    }
                    Ok(Err(err)) => {
                        if let Some(p) = this.pins.get_mut(&pin_id) {
                            p.replies.retain(|r| r.id != optimistic_id);
                            p.status = PinStatus::Replied;
                        }
                        let _ = this.pins.save();
                        this.set_notice(format!("Could not send reply: {}", err.message), cx);
                    }
                    Err(err) => {
                        if let Some(p) = this.pins.get_mut(&pin_id) {
                            p.replies.retain(|r| r.id != optimistic_id);
                            p.status = PinStatus::Replied;
                        }
                        let _ = this.pins.save();
                        this.set_notice(format!("Could not send reply: {err}"), cx);
                    }
                }
                this.sync_overlay_pins();
                cx.notify();
            });
        })
        .detach();
    }

    /// Polls active or waiting pin mini-threads for new bot replies.
    pub(super) fn poll_pin_threads(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let mut to_poll: Vec<String> = self.pins.waiting_pin_ids();
        if let Some(open) = &self.open_pin
            && !to_poll.contains(&open.pin_id)
            && self
                .pins
                .get(&open.pin_id)
                .is_some_and(|p| p.thread.is_some())
        {
            to_poll.push(open.pin_id.clone());
        }
        if to_poll.is_empty() {
            return;
        }
        let pins: Vec<(String, PinThreadRef)> = to_poll
            .into_iter()
            .filter_map(|id| {
                self.pins
                    .get(&id)
                    .and_then(|p| p.thread.clone().map(|t| (id, t)))
            })
            .collect();
        let agents: Vec<(String, String)> = self
            .app_state
            .read(cx)
            .agents
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let runtime = self.app_state.read(cx).runtime().handle().clone();

        cx.spawn(async move |this, cx| {
            let mut updates: Vec<(String, Vec<PinReply>)> = Vec::new();
            for (pin_id, thread) in pins {
                let api_c = api.clone();
                let agents_c = agents.clone();
                let fetched = runtime
                    .spawn(async move { fetch_thread_replies(&api_c, &thread, &agents_c).await })
                    .await;
                if let Ok(Ok(replies)) = fetched
                    && !replies.is_empty()
                {
                    updates.push((pin_id, replies));
                }
            }
            if updates.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let open_id = this.open_pin.as_ref().map(|o| o.pin_id.as_str());
                let mut changed = false;
                for (pin_id, replies) in updates {
                    let is_open = open_id == Some(pin_id.as_str());
                    if let Some(pin) = this.pins.get_mut(&pin_id) {
                        for reply in replies {
                            if pin.replies.iter().any(|r| r.id == reply.id) {
                                continue;
                            }
                            if !reply.is_operator {
                                pin.status = PinStatus::Replied;
                                if !is_open {
                                    pin.unread = true;
                                }
                            }
                            pin.replies.push(reply);
                            changed = true;
                        }
                    }
                }
                if changed {
                    let _ = this.pins.save();
                    this.sync_overlay_pins();
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

fn bot_display_name(agents: &[(String, String)], id: &str) -> String {
    if id == "operator" {
        return "You".to_owned();
    }
    if id == "main" {
        return "Dino".to_owned();
    }
    agents
        .iter()
        .find(|(aid, _)| aid == id)
        .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
}

async fn fetch_thread_replies(
    api: &crate::client::ApiClient,
    thread: &PinThreadRef,
    agents: &[(String, String)],
) -> Result<Vec<PinReply>, crate::client::ApiError> {
    match thread {
        PinThreadRef::Group {
            group_id,
            root_message_id,
        } => {
            let path = format!("/api/groups/{group_id}?limit=80");
            let detail: GroupDetailResponse = api.get(&path).await?;
            let mut msgs: Vec<_> = detail
                .messages
                .into_iter()
                .filter(|m| !m.silent && m.parent_id.as_deref() == Some(root_message_id.as_str()))
                .collect();
            msgs.sort_by_key(|m| m.seq);
            Ok(msgs
                .into_iter()
                .map(|m| PinReply {
                    id: m.id,
                    author_name: bot_display_name(agents, &m.author),
                    is_operator: m.author == "operator",
                    author_id: m.author,
                    body: m.body,
                    created_at: m.created_at,
                })
                .collect())
        }
        PinThreadRef::Peer {
            bot_id, sent_at, ..
        } => {
            let page = api.list_team_activity(Some(bot_id), None, 40).await?;
            let mut items: Vec<TeamMessage> = page
                .items
                .into_iter()
                .filter(|m| {
                    m.from_agent == *bot_id
                        && m.to_agent == "operator"
                        && m.created_at.as_str() >= sent_at.as_str()
                })
                .collect();
            items.sort_by(|a, b| a.created_at.cmp(&b.created_at));
            Ok(items
                .into_iter()
                .map(|m| PinReply {
                    id: m.id,
                    author_name: bot_display_name(agents, &m.from_agent),
                    is_operator: false,
                    author_id: m.from_agent,
                    body: m.content,
                    created_at: m.created_at,
                })
                .collect())
        }
        PinThreadRef::Main {
            conversation_id,
            sent_at,
            ..
        } => {
            let updates = api.conversation_updates(conversation_id, None).await?;
            let items = match updates {
                crate::models::ConversationUpdates::Snapshot { messages, .. } => messages,
                crate::models::ConversationUpdates::Delta { upserts, .. } => upserts,
            };
            let replies = items
                .into_iter()
                .map(|dm| dm.message)
                .filter(|m| {
                    m.role == ChatRole::Assistant
                        && !m.content.trim().is_empty()
                        && m.created_at
                            .as_deref()
                            .is_some_and(|ts| ts >= sent_at.as_str())
                })
                .map(|m| PinReply {
                    id: m.id,
                    author_id: "main".to_owned(),
                    author_name: "Dino".to_owned(),
                    is_operator: false,
                    body: m.content,
                    created_at: m.created_at.unwrap_or_default(),
                })
                .collect();
            Ok(replies)
        }
    }
}
