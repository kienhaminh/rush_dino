//! Client state, draft splicing, and signed WebSocket coordinator for composer dictation.

pub mod bridge;

use std::pin::Pin;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Sleep;
use tokio_tungstenite::tungstenite::{Message, http::Request};

pub const MAX_DRAFT_BYTES: usize = 100_000;
pub const MAX_EVENT_BYTES: usize = 96 * 1024;
pub const MAX_RECORDED_AUDIO_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_RECORDED_EVENT_BYTES: usize = MAX_RECORDED_AUDIO_BYTES * 4 / 3 + 1024;
pub const MAX_SDP_BYTES: usize = 64 * 1024;
pub const MAX_TRANSCRIPT_BYTES: usize = 64 * 1024;
pub const MAX_ERROR_BYTES: usize = 1024;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
pub const SESSION_MAX_DURATION: Duration = Duration::from_secs(285);
pub const FINISH_TIMEOUT: Duration = Duration::from_secs(15);
pub const BRIDGE_FINISH_GRACE: Duration = Duration::from_millis(1_500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DictationPhase {
    #[default]
    Idle,
    Checking,
    Connecting,
    Listening,
    Finalizing,
}

impl DictationPhase {
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Checking => "Checking dictation…",
            Self::Connecting => "Connecting microphone…",
            Self::Listening => "Listening",
            Self::Finalizing => "Finishing dictation…",
        }
    }
}

/// Preserves text present in the composer before dictation started so cumulative session
/// transcripts overwrite only the dictated segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationDraftAnchor {
    pub prefix: String,
    pub suffix: String,
}

impl DictationDraftAnchor {
    pub fn from_draft(existing: &str) -> Self {
        if existing.trim().is_empty() {
            return Self {
                prefix: String::new(),
                suffix: String::new(),
            };
        }
        let mut prefix = existing.to_owned();
        if !prefix.ends_with(char::is_whitespace) {
            prefix.push(' ');
        }
        Self {
            prefix,
            suffix: String::new(),
        }
    }

    pub fn splice_transcript(&self, transcript: &str) -> String {
        let budget = MAX_DRAFT_BYTES.saturating_sub(self.prefix.len() + self.suffix.len());
        let chunk = truncate_utf8_bytes(transcript, budget);
        let mut out = String::with_capacity(self.prefix.len() + chunk.len() + self.suffix.len());
        out.push_str(&self.prefix);
        out.push_str(chunk);
        out.push_str(&self.suffix);
        out
    }
}

fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Answer { sdp: String },
    Transcript { text: String, is_final: bool },
    Finished,
    Error(String),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawServerEvent {
    Answer { sdp: String },
    Transcript { text: String, is_final: bool },
    Finished,
    Error { message: Option<String> },
}

pub fn parse_server_event(raw: &str) -> Result<ServerEvent, String> {
    if raw.len() > MAX_EVENT_BYTES {
        return Err(
            "Dictation returned an invalid response. Your draft is ready to review.".to_owned(),
        );
    }
    let parsed = serde_json::from_str::<RawServerEvent>(raw).map_err(|_| {
        "Dictation returned an invalid response. Your draft is ready to review.".to_owned()
    })?;
    match parsed {
        RawServerEvent::Answer { sdp } if !sdp.is_empty() && sdp.len() <= MAX_SDP_BYTES => {
            Ok(ServerEvent::Answer { sdp })
        }
        RawServerEvent::Transcript { text, is_final } if text.len() <= MAX_TRANSCRIPT_BYTES => {
            Ok(ServerEvent::Transcript { text, is_final })
        }
        RawServerEvent::Finished => Ok(ServerEvent::Finished),
        RawServerEvent::Error { message } => {
            let fallback = "Dictation could not continue. Your draft is ready to review.";
            let text = message
                .as_deref()
                .map(str::trim)
                .filter(|msg| !msg.is_empty() && msg.len() <= MAX_ERROR_BYTES)
                .unwrap_or(fallback)
                .to_owned();
            Ok(ServerEvent::Error(text))
        }
        _ => {
            Err("Dictation returned an invalid response. Your draft is ready to review.".to_owned())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Offer { sdp: String },
    Connected,
    ReadyToFinish,
    Recorded { wav_bytes: Vec<u8> },
    Failed(String),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawBridgeEvent {
    Offer { sdp: String },
    Connected,
    ReadyToFinish,
    Recorded { wav_base64: String },
    Failed { message: Option<String> },
}

pub fn parse_bridge_event(raw: &str) -> Option<BridgeEvent> {
    if raw.len() > MAX_RECORDED_EVENT_BYTES {
        return None;
    }
    let parsed = serde_json::from_str::<RawBridgeEvent>(raw).ok()?;
    match parsed {
        RawBridgeEvent::Recorded { wav_base64 } => {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            let wav_bytes = STANDARD.decode(wav_base64.trim()).ok()?;
            if wav_bytes.is_empty() || wav_bytes.len() > MAX_RECORDED_AUDIO_BYTES {
                return None;
            }
            Some(BridgeEvent::Recorded { wav_bytes })
        }
        other if raw.len() <= MAX_EVENT_BYTES => match other {
            RawBridgeEvent::Offer { sdp }
                if !sdp.trim().is_empty() && sdp.len() <= MAX_SDP_BYTES =>
            {
                Some(BridgeEvent::Offer { sdp })
            }
            RawBridgeEvent::Connected => Some(BridgeEvent::Connected),
            RawBridgeEvent::ReadyToFinish => Some(BridgeEvent::ReadyToFinish),
            RawBridgeEvent::Failed { message } => Some(BridgeEvent::Failed(
                message
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or(
                        "Could not start the microphone. Check its permission and try again.",
                    )
                    .to_owned(),
            )),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionUpdate {
    Phase(DictationPhase),
    Answer { sdp: String },
    Transcript { text: String, is_final: bool },
    Finished { heard_speech: bool },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsAction {
    Offer(String),
    Connected,
    Finish,
    ReadyToFinish,
    Cancel,
}

pub struct DictationWsSession {
    action_tx: mpsc::UnboundedSender<WsAction>,
    task: tokio::task::JoinHandle<()>,
}

impl DictationWsSession {
    pub fn spawn(
        tokio_handle: &tokio::runtime::Handle,
        request: Request<()>,
    ) -> (Self, mpsc::UnboundedReceiver<SessionUpdate>) {
        let (action_tx, action_rx) = mpsc::unbounded_channel();
        let (update_tx, update_rx) = mpsc::unbounded_channel();
        let task = tokio_handle.spawn(run_ws_session(request, action_rx, update_tx));
        (Self { action_tx, task }, update_rx)
    }

    pub fn send_offer(&self, sdp: String) {
        let _ = self.action_tx.send(WsAction::Offer(sdp));
    }

    pub fn mark_connected(&self) {
        let _ = self.action_tx.send(WsAction::Connected);
    }

    pub fn request_finish(&self) {
        let _ = self.action_tx.send(WsAction::Finish);
    }

    pub fn mark_ready_to_finish(&self) {
        let _ = self.action_tx.send(WsAction::ReadyToFinish);
    }

    pub fn cancel(&self) {
        let _ = self.action_tx.send(WsAction::Cancel);
    }
}

impl Drop for DictationWsSession {
    fn drop(&mut self) {
        let _ = self.action_tx.send(WsAction::Cancel);
        self.task.abort();
    }
}

async fn wait_for_offer(action_rx: &mut mpsc::UnboundedReceiver<WsAction>) -> Option<String> {
    while let Some(action) = action_rx.recv().await {
        match action {
            WsAction::Offer(sdp) => return Some(sdp),
            WsAction::Cancel | WsAction::Finish => return None,
            WsAction::Connected | WsAction::ReadyToFinish => {}
        }
    }
    None
}

async fn run_ws_session(
    request: Request<()>,
    mut action_rx: mpsc::UnboundedReceiver<WsAction>,
    updates: mpsc::UnboundedSender<SessionUpdate>,
) {
    let connect_started = tokio::time::Instant::now();
    let offer_sdp =
        match tokio::time::timeout(CONNECT_TIMEOUT, wait_for_offer(&mut action_rx)).await {
            Ok(Some(sdp)) => sdp,
            Ok(None) => return,
            Err(_) => {
                let _ = updates.send(SessionUpdate::Error(
                    "Dictation took too long to connect. Try again.".to_owned(),
                ));
                return;
            }
        };

    let remaining = CONNECT_TIMEOUT.saturating_sub(connect_started.elapsed());
    // A server reached at a pinned address is held to its certificate here too.
    let connector = crate::client::tls::websocket_connector(&request.uri().to_string());
    let stream = match tokio::time::timeout(
        remaining.max(Duration::from_millis(100)),
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector),
    )
    .await
    {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(_)) | Err(_) => {
            let _ = updates.send(SessionUpdate::Error(
                "Could not connect dictation. Check the local server and try again.".to_owned(),
            ));
            return;
        }
    };

    let (mut ws_sink, mut ws_source) = stream.split();
    let start_payload = json!({ "type": "start", "sdp": offer_sdp }).to_string();
    if ws_sink.send(Message::Text(start_payload)).await.is_err() {
        let _ = updates.send(SessionUpdate::Error(
            "Could not connect dictation. Check the local server and try again.".to_owned(),
        ));
        return;
    }

    let mut connect_deadline: Pin<Box<Sleep>> =
        Box::pin(tokio::time::sleep_until(connect_started + CONNECT_TIMEOUT));
    let mut session_deadline: Pin<Box<Sleep>> = Box::pin(tokio::time::sleep(SESSION_MAX_DURATION));
    let mut finish_deadline: Pin<Box<Sleep>> = Box::pin(tokio::time::sleep(FINISH_TIMEOUT));
    let mut bridge_fallback: Pin<Box<Sleep>> = Box::pin(tokio::time::sleep(BRIDGE_FINISH_GRACE));

    let mut connect_armed = true;
    let mut session_armed = true;
    let mut finish_armed = false;
    let mut fallback_armed = false;
    let mut finishing = false;
    let mut finish_sent = false;
    let mut heard_speech = false;

    loop {
        tokio::select! {
            _ = &mut connect_deadline, if connect_armed => {
                let _ = ws_sink.send(Message::Text(json!({ "type": "cancel" }).to_string())).await;
                let _ = ws_sink.close().await;
                let _ = updates.send(SessionUpdate::Error(
                    "Dictation took too long to connect. Try again.".to_owned(),
                ));
                return;
            }
            _ = &mut session_deadline, if session_armed => {
                session_armed = false;
                if !finishing {
                    finishing = true;
                    connect_armed = false;
                    let _ = updates.send(SessionUpdate::Phase(DictationPhase::Finalizing));
                    finish_deadline = Box::pin(tokio::time::sleep(FINISH_TIMEOUT));
                    finish_armed = true;
                    bridge_fallback = Box::pin(tokio::time::sleep(BRIDGE_FINISH_GRACE));
                    fallback_armed = true;
                }
            }
            _ = &mut finish_deadline, if finish_armed => {
                let _ = ws_sink.close().await;
                let _ = updates.send(SessionUpdate::Error(
                    "Could not finish dictation. Your draft is ready to review.".to_owned(),
                ));
                return;
            }
            _ = &mut bridge_fallback, if fallback_armed => {
                fallback_armed = false;
                if finishing && !finish_sent {
                    finish_sent = true;
                    if ws_sink
                        .send(Message::Text(json!({ "type": "finish" }).to_string()))
                        .await
                        .is_err()
                    {
                        let _ = updates.send(SessionUpdate::Error(
                            "Could not finish dictation. Your draft is ready to review.".to_owned(),
                        ));
                        return;
                    }
                }
            }
            action = action_rx.recv() => {
                match action {
                    Some(WsAction::Connected) => {
                        connect_armed = false;
                        if !finishing {
                            let _ = updates.send(SessionUpdate::Phase(DictationPhase::Listening));
                        }
                    }
                    Some(WsAction::Finish) => {
                        if !finishing {
                            finishing = true;
                            connect_armed = false;
                            session_armed = false;
                            let _ = updates.send(SessionUpdate::Phase(DictationPhase::Finalizing));
                            finish_deadline = Box::pin(tokio::time::sleep(FINISH_TIMEOUT));
                            finish_armed = true;
                            bridge_fallback = Box::pin(tokio::time::sleep(BRIDGE_FINISH_GRACE));
                            fallback_armed = true;
                        }
                    }
                    Some(WsAction::ReadyToFinish) => {
                        if finishing && !finish_sent {
                            finish_sent = true;
                            fallback_armed = false;
                            if ws_sink
                                .send(Message::Text(json!({ "type": "finish" }).to_string()))
                                .await
                                .is_err()
                            {
                                let _ = updates.send(SessionUpdate::Error(
                                    "Could not finish dictation. Your draft is ready to review.".to_owned(),
                                ));
                                return;
                            }
                        }
                    }
                    Some(WsAction::Cancel) | None => {
                        let _ = ws_sink.send(Message::Text(json!({ "type": "cancel" }).to_string())).await;
                        let _ = ws_sink.close().await;
                        return;
                    }
                    Some(WsAction::Offer(_)) => {}
                }
            }
            incoming = ws_source.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match parse_server_event(&text) {
                        Ok(ServerEvent::Answer { sdp }) => {
                            let _ = updates.send(SessionUpdate::Answer { sdp });
                        }
                        Ok(ServerEvent::Transcript { text, is_final }) => {
                            if !text.trim().is_empty() {
                                heard_speech = true;
                            }
                            let _ = updates.send(SessionUpdate::Transcript { text, is_final });
                        }
                        Ok(ServerEvent::Finished) => {
                            let _ = ws_sink.close().await;
                            let _ = updates.send(SessionUpdate::Finished { heard_speech });
                            return;
                        }
                        Ok(ServerEvent::Error(message)) => {
                            let _ = ws_sink.close().await;
                            let _ = updates.send(SessionUpdate::Error(message));
                            return;
                        }
                        Err(message) => {
                            let _ = ws_sink.close().await;
                            let _ = updates.send(SessionUpdate::Error(message));
                            return;
                        }
                    },
                    Some(Ok(Message::Ping(bytes))) => {
                        if ws_sink.send(Message::Pong(bytes)).await.is_err() {
                            return;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        let message = if finishing {
                            "Could not finish dictation. Your draft is ready to review."
                        } else {
                            "The dictation connection closed. Your draft is ready to review."
                        };
                        let _ = updates.send(SessionUpdate::Error(message.to_owned()));
                        return;
                    }
                    Some(Ok(_)) => {
                        let _ = ws_sink.close().await;
                        let _ = updates.send(SessionUpdate::Error(
                            "Dictation returned an invalid response. Your draft is ready to review.".to_owned(),
                        ));
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "dictation_tests.rs"]
mod dictation_tests;
