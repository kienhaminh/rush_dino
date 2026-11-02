use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{ws::Message, State, WebSocketUpgrade},
    response::IntoResponse,
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, RwLock};
use uuid::Uuid;

use rushdino_agent::engine::WsStreamEvent;
use rushdino_common::models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID};
use rushdino_providers::types::ThinkingLevel;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
struct WsChatRequest {
    #[serde(rename = "type")]
    frame_type: Option<String>,
    message: Option<String>,
    conversation_id: Option<String>,
    project_id: Option<String>,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
    #[serde(default)]
    permission_policy: rushdino_agent::caller::PermissionPolicy,
}

pub async fn ws_chat(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: axum::extract::ws::WebSocket, state: AppState) {
    let session_id = Uuid::new_v4().to_string();
    let mut command_event_rx = state.commands.subscribe_events();
    let mut input_request_rx = state.input_gate.register_session(&session_id).await;
    let mut broadcast_rx = state.chat_broadcast.subscribe();
    let allowed_conversations = Arc::new(RwLock::new(HashMap::<String, String>::new()));
    if let Ok(engine) = state.runtime.engine() {
        if let Ok(conversations) = engine
            .list_owned_conversations(LOCAL_CONVERSATION_OWNER_ID)
            .await
        {
            let mut allowed = allowed_conversations.write().await;
            allowed.extend(
                conversations
                    .into_iter()
                    .map(|conversation| (conversation.id, conversation.source)),
            );
        }
    }
    let allowed_for_send = allowed_conversations.clone();
    let selected_conversation = Arc::new(RwLock::new(DESKTOP_CONVERSATION_ID.to_owned()));
    let selected_for_send = selected_conversation.clone();
    let (mut ws_sink, mut ws_recv) = socket.split();

    let (outbound_tx, mut outbound_rx) = mpsc::channel::<serde_json::Value>(256);

    let mut send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                outbound = outbound_rx.recv() => {
                    let Some(payload) = outbound else { break };
                    let selected = selected_for_send.read().await.clone();
                    let allowed = allowed_for_send.read().await;
                    let Some(payload) = filter_direct_event(payload, &selected, &allowed) else {
                        continue;
                    };
                    drop(allowed);
                    if ws_sink.send(Message::Text(payload.to_string())).await.is_err() {
                        break;
                    }
                }
                command_event = command_event_rx.recv() => {
                    let notice = match command_event {
                        Ok(notice) => notice,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    };
                    let payload = json!({
                        "type": "command_event",
                        "task_id": notice.task_id,
                        "conversation_id": notice.conversation_id,
                        "cursor": notice.cursor,
                    });
                    if ws_sink.send(Message::Text(payload.to_string())).await.is_err() {
                        break;
                    }
                }
                input_request = input_request_rx.recv() => {
                    let Some(request) = input_request else { break };
                    let conversation_id = request.conversation_id.clone();
                    let allowed = allowed_for_send.read().await;
                    let source = allowed.get(&conversation_id).cloned();
                    if source.is_none() { continue; }
                    let selected = selected_for_send.read().await;
                    let payload = if selected.as_str() == conversation_id {
                        json!({
                            "type": "input_request",
                            "request_id": request.request_id,
                            "run_id": request.run_id,
                            "conversation_id": conversation_id,
                            "source": source,
                            "payload": request.payload,
                            "created_at": request.created_at,
                        })
                    } else {
                        activity_payload(&conversation_id, source.as_deref().unwrap_or(""), "input_request")
                    };
                    drop(selected);
                    drop(allowed);
                    if ws_sink.send(Message::Text(payload.to_string())).await.is_err() {
                        break;
                    }
                }
                broadcast = broadcast_rx.recv() => {
                    let Ok(payload) = broadcast else {
                        continue;
                    };
                    let selected = selected_for_send.read().await.clone();
                    let allowed = allowed_for_send.read().await;
                    let Some(payload) = filter_broadcast_event(payload, &selected, &allowed) else {
                        continue;
                    };
                    drop(allowed);
                    if ws_sink.send(Message::Text(payload.to_string())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let runtime = state.runtime.clone();
    let state_for_overrides = state.clone();
    let state_for_conversations = state.clone();
    let allowed_for_recv = allowed_conversations.clone();
    let selected_for_recv = selected_conversation.clone();
    let session_id_clone = session_id.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(message)) = ws_recv.next().await {
            let Message::Text(text) = message else {
                continue;
            };

            let request = match parse_chat_payload(&text) {
                Ok(request) => request,
                Err(err) => {
                    let _ = outbound_tx
                        .send(json!({"type":"error", "message":err}))
                        .await;
                    continue;
                }
            };
            if request.frame_type.as_deref() == Some("select_conversation") {
                let Some(conversation_id) = request.conversation_id.as_deref() else {
                    let _ = outbound_tx
                        .send(json!({"type":"error", "message":"conversation_id is required"}))
                        .await;
                    continue;
                };
                let engine = match state_for_conversations.runtime.engine() {
                    Ok(engine) => engine,
                    Err(err) => {
                        let _ = outbound_tx
                            .send(json!({"type":"error", "message":err.to_string()}))
                            .await;
                        continue;
                    }
                };
                match engine
                    .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, conversation_id)
                    .await
                {
                    Ok(conversation) => {
                        *selected_for_recv.write().await = conversation.id.clone();
                        allowed_for_recv
                            .write()
                            .await
                            .insert(conversation.id.clone(), conversation.source.clone());
                        let _ = outbound_tx
                            .send(json!({
                                "type":"conversation_selected",
                                "conversation_id":conversation.id,
                                "source":conversation.source,
                            }))
                            .await;
                    }
                    Err(err) => {
                        let _ = outbound_tx
                            .send(json!({"type":"error", "message":err.to_string()}))
                            .await;
                    }
                }
                continue;
            }

            let Some(user_text) = request.message else {
                continue;
            };
            let conversation_id = match request
                .conversation_id
                .as_deref()
                .filter(|id| !id.trim().is_empty())
            {
                Some(id) => id.to_owned(),
                None => selected_for_recv.read().await.clone(),
            };

            let (event_tx, mut event_rx) = mpsc::channel::<WsStreamEvent>(128);

            let engine = match runtime.engine() {
                Ok(engine) => engine,
                Err(err) => {
                    let _ = outbound_tx
                        .send(serde_json::json!({
                            "type": "error",
                            "message": err.to_string(),
                        }))
                        .await;
                    continue;
                }
            };
            let conversation = match engine
                .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &conversation_id)
                .await
                .and_then(|conversation| {
                    if conversation_id != DESKTOP_CONVERSATION_ID {
                        conversation.admit_project(request.project_id.as_deref())?;
                    }
                    Ok(conversation)
                }) {
                Ok(conversation) => conversation,
                Err(err) => {
                    let _ = outbound_tx
                        .send(json!({
                            "type": "error",
                            "message": err.to_string(),
                        }))
                        .await;
                    continue;
                }
            };
            *selected_for_recv.write().await = conversation_id.clone();
            allowed_for_recv
                .write()
                .await
                .insert(conversation.id.clone(), conversation.source.clone());
            let source = conversation.source.clone();
            let mut overrides = match if request.project_id.is_some() {
                crate::run_overrides::resolve_project_run_overrides(
                    &state_for_overrides,
                    request.profile_id,
                    request.model,
                    request.thinking_mode,
                )
                .await
            } else {
                crate::run_overrides::resolve_run_overrides(
                    &state_for_overrides,
                    request.profile_id,
                    request.model,
                    request.thinking_mode,
                )
                .await
            } {
                Ok(overrides) => overrides,
                Err(err) => {
                    let _ = outbound_tx
                        .send(serde_json::json!({
                            "type": "error",
                            "message": err.to_string(),
                        }))
                        .await;
                    continue;
                }
            };

            overrides.permission_policy = request.permission_policy;
            let submitted = if let Some(project) = request.project_id.as_deref() {
                engine
                    .project_requests
                    .enqueue_with_overrides(
                        project,
                        &conversation_id,
                        &session_id_clone,
                        &user_text,
                        None,
                        true,
                        overrides,
                    )
                    .await
            } else {
                engine
                    .submit_ws_run(
                        &session_id_clone,
                        &conversation_id,
                        &user_text,
                        overrides,
                        event_tx,
                    )
                    .await
            };
            match submitted {
                Ok(run) => {
                    // Lets the client route this run to the selected source conversation.
                    let _ = outbound_tx
                        .send(serde_json::json!({
                            "type": "run_accepted",
                            "run_id": run.id,
                            "conversation_id": conversation_id.clone(),
                            "source": source.clone(),
                            "state": run.state,
                        }))
                        .await;
                    if request.project_id.is_some() {
                        if let Ok(Some(content)) =
                            engine.project_requests.acknowledgment(&run.id).await
                        {
                            let _ = outbound_tx.send(json!({"type":"assistant_message","run_id":run.id,"conversation_id":conversation_id,"source":source,"content":content})).await;
                        }
                    }
                    // Start forwarding only now so `run_accepted` always
                    // precedes the run's own events; they buffer until then.
                    let outbound_tx_clone = outbound_tx.clone();
                    tokio::spawn(async move {
                        while let Some(event) = event_rx.recv().await {
                            let payload = serialize_ws_event(event, &source);
                            if outbound_tx_clone.send(payload).await.is_err() {
                                break;
                            }
                        }
                    });
                }
                Err(err) => {
                    let _ = outbound_tx
                        .send(serde_json::json!({
                            "type": "error",
                            "message": err.to_string(),
                        }))
                        .await;
                    let _ = outbound_tx
                        .send(serde_json::json!({
                            "type": "chat_chunk",
                            "conversation_id": conversation_id,
                            "source": source,
                            "delta": format!("Error: {err}"),
                            "tool_calls": [],
                            "done": true,
                        }))
                        .await;
                }
            }
        }
    });

    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }

    state.input_gate.unregister_session(&session_id).await;
}

fn activity_payload(conversation_id: &str, source: &str, activity: &str) -> serde_json::Value {
    json!({
        "type": "conversation_activity",
        "conversation_id": conversation_id,
        "source": source,
        "activity": activity,
    })
}

fn filter_broadcast_event(
    mut payload: serde_json::Value,
    selected_conversation_id: &str,
    allowed_conversations: &HashMap<String, String>,
) -> Option<serde_json::Value> {
    let Some(conversation_id) = payload
        .get("conversation_id")
        .and_then(serde_json::Value::as_str)
    else {
        return (payload.get("type").and_then(serde_json::Value::as_str)
            == Some("runtime_log_error"))
        .then_some(payload);
    };
    let source = allowed_conversations.get(conversation_id)?;
    if conversation_id != selected_conversation_id {
        let activity = payload
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("conversation_update");
        return Some(activity_payload(conversation_id, source, activity));
    }
    if let Some(object) = payload.as_object_mut() {
        object.insert("source".to_owned(), json!(source));
    }
    Some(payload)
}

fn filter_direct_event(
    mut payload: serde_json::Value,
    selected_conversation_id: &str,
    allowed_conversations: &HashMap<String, String>,
) -> Option<serde_json::Value> {
    let Some(conversation_id) = payload
        .get("conversation_id")
        .and_then(serde_json::Value::as_str)
    else {
        return (payload.get("type").and_then(serde_json::Value::as_str) == Some("error"))
            .then_some(payload);
    };
    if conversation_id != selected_conversation_id {
        return None;
    }
    let source = allowed_conversations.get(conversation_id)?;
    if let Some(object) = payload.as_object_mut() {
        object.insert("source".to_owned(), json!(source));
    }
    Some(payload)
}

/// Converts a [`WsStreamEvent`] into a JSON payload for the WebSocket wire.
/// Handles `DelegateEvent` recursively by serializing the inner event and
/// wrapping it with delegate metadata.
fn serialize_ws_event(event: WsStreamEvent, source: &str) -> serde_json::Value {
    let mut payload = match event {
        WsStreamEvent::ChatChunk {
            run_id,
            conversation_id,
            chunk,
        } => serde_json::json!({
            "type": "chat_chunk",
            "run_id": run_id,
            "conversation_id": conversation_id,
            "delta": chunk.delta,
            "tool_calls": chunk.tool_calls,
            "done": chunk.done,
            "thinking_delta": chunk.thinking_delta,
        }),
        WsStreamEvent::AssistantReset {
            run_id,
            conversation_id,
        } => serde_json::json!({
            "type": "assistant_reset",
            "run_id": run_id,
            "conversation_id": conversation_id,
        }),
        WsStreamEvent::ToolStart {
            run_id,
            conversation_id,
            tool_call_id,
            tool_name,
            args,
        } => serde_json::json!({
            "type": "tool_start",
            "run_id": run_id,
            "conversation_id": conversation_id,
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "args": args,
        }),
        WsStreamEvent::ToolEnd {
            run_id,
            conversation_id,
            tool_call_id,
            tool_name,
            result,
            is_error,
        } => serde_json::json!({
            "type": "tool_end",
            "run_id": run_id,
            "conversation_id": conversation_id,
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "result": result,
            "is_error": is_error,
        }),
        WsStreamEvent::AssistantMessage {
            run_id,
            conversation_id,
            message_id,
            content,
            rich_content,
        } => {
            let mut frame = serde_json::json!({
                "type": "assistant_message",
                "run_id": run_id,
                "conversation_id": conversation_id,
                "content": content,
                "rich_content": rich_content,
            });
            // Absent rather than null: the app reads a present id as the saved message's.
            if let Some(message_id) = message_id {
                frame["message_id"] = serde_json::json!(message_id);
            }
            frame
        }
        WsStreamEvent::Error {
            run_id,
            conversation_id,
            message,
        } => serde_json::json!({
            "type": "error",
            "run_id": run_id,
            "conversation_id": conversation_id,
            "message": message,
        }),
        WsStreamEvent::DelegateEvent {
            delegate_conversation_id,
            agent_name,
            delegation_depth,
            inner,
        } => serde_json::json!({
            "type": "delegate_event",
            "delegate_conversation_id": delegate_conversation_id,
            "agent_name": agent_name,
            "delegation_depth": delegation_depth,
            "inner": serialize_ws_event(*inner, source),
        }),
    };
    if let Some(object) = payload.as_object_mut() {
        object.insert("source".to_owned(), json!(source));
    }
    payload
}

#[derive(Default)]
struct ParsedChatPayload {
    frame_type: Option<String>,
    message: Option<String>,
    conversation_id: Option<String>,
    project_id: Option<String>,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
    permission_policy: rushdino_agent::caller::PermissionPolicy,
}

fn parse_chat_payload(text: &str) -> std::result::Result<ParsedChatPayload, String> {
    if let Ok(request) = serde_json::from_str::<WsChatRequest>(text) {
        return Ok(ParsedChatPayload {
            frame_type: request.frame_type,
            message: request.message,
            conversation_id: request.conversation_id,
            project_id: request.project_id,
            profile_id: request.profile_id,
            model: request.model,
            thinking_mode: request.thinking_mode,
            permission_policy: request.permission_policy,
        });
    }
    if text.trim_start().starts_with('{') {
        return Err("invalid chat request".into());
    }
    Ok(ParsedChatPayload {
        frame_type: None,
        message: Some(text.to_owned()),
        conversation_id: None,
        project_id: None,
        profile_id: None,
        model: None,
        thinking_mode: None,
        permission_policy: Default::default(),
    })
}

#[cfg(test)]
#[path = "ws_tests.rs"]
mod tests;
