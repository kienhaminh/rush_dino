use std::time::Duration;

use axum::{
    extract::{ws::Message, State, WebSocketUpgrade},
    http::{header, HeaderValue},
    response::{Html, IntoResponse, Response},
    Json,
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

use crate::{
    codex_dictation::{self, DictationCommand, DictationEvent},
    state::AppState,
};

pub async fn client() -> Response {
    let mut response = Html(include_str!("../dictation/client.html")).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; script-src 'unsafe-inline'; media-src blob:; connect-src 'none'; base-uri 'none'; frame-ancestors 'none'"));
    response
}

pub async fn capabilities(State(state): State<AppState>) -> Json<serde_json::Value> {
    let available = codex_dictation::available(&state.config_path, &state.credentials_path)
        .await
        .unwrap_or(false);
    Json(
        json!({"available": available, "reason": if available { None } else { Some("Connect OpenAI in Settings and install Codex CLI to use dictation.") }}),
    )
}

pub async fn socket(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.max_message_size(96 * 1024)
        .max_frame_size(96 * 1024)
        .on_upgrade(move |socket| handle(socket, state))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Start { sdp: String },
    Finish,
    Cancel,
}

async fn handle(socket: axum::extract::ws::WebSocket, state: AppState) {
    let (mut sink, mut source) = socket.split();
    let Ok(_permit) = state.dictation_slots.clone().try_acquire_owned() else {
        let _ = transmit(&mut sink, Message::Text(json!({"type":"error","message":"Dictation is already in use. Stop the other recording and try again."}).to_string())).await;
        return;
    };
    let first = tokio::time::timeout(Duration::from_secs(20), source.next()).await;
    let sdp = match first {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<Request>(&text) {
            Ok(Request::Start { sdp }) if !sdp.trim().is_empty() && sdp.len() <= 64 * 1024 => sdp,
            _ => {
                let _ = transmit(&mut sink, Message::Text(json!({"type":"error","message":"Could not start the microphone connection."}).to_string())).await;
                return;
            }
        },
        _ => return,
    };
    let (event_tx, mut event_rx) = mpsc::channel(32);
    let (command_tx, command_rx) = mpsc::channel(2);
    let worker = codex_dictation::run(
        &state.config_path,
        &state.credentials_path,
        sdp,
        event_tx,
        command_rx,
    );
    tokio::pin!(worker);
    let mut finishing = false;
    let mut events_open = true;
    loop {
        tokio::select! {
            result = &mut worker => {
                if let Err(error) = result {
                    let _ = transmit(&mut sink, Message::Text(json!({"type":"error","message":error.to_string()}).to_string())).await;
                } else {
                    while let Ok(event) = event_rx.try_recv() {
                        if transmit(&mut sink, Message::Text(payload(event).to_string())).await.is_err() { break; }
                    }
                }
                break;
            }
            event = event_rx.recv(), if events_open => {
                let Some(event) = event else { events_open = false; continue };
                let finished = matches!(event, DictationEvent::Finished);
                if transmit(&mut sink, Message::Text(payload(event).to_string())).await.is_err() || finished { break; }
            }
            incoming = source.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<Request>(&text) {
                        Ok(Request::Finish) if !finishing => {
                            finishing = true;
                            if command_tx.send(DictationCommand::Finish).await.is_err() { break; }
                        }
                        Ok(Request::Cancel) => {
                            let _ = command_tx.try_send(DictationCommand::Cancel);
                            break;
                        }
                        _ => break,
                    },
                    Some(Ok(Message::Ping(bytes))) => {
                        if transmit(&mut sink, Message::Pong(bytes)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Pong(_))) => {},
                    _ => break,
                }
            }
        }
    }
}

fn payload(event: DictationEvent) -> serde_json::Value {
    match event {
        DictationEvent::Answer { sdp } => json!({"type":"answer","sdp":sdp}),
        DictationEvent::Transcript { text, is_final } => {
            json!({"type":"transcript","text":text,"is_final":is_final})
        }
        DictationEvent::Finished => json!({"type":"finished"}),
    }
}

async fn transmit(
    sink: &mut futures::stream::SplitSink<axum::extract::ws::WebSocket, Message>,
    message: Message,
) -> std::result::Result<(), ()> {
    tokio::time::timeout(Duration::from_secs(5), sink.send(message))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}
