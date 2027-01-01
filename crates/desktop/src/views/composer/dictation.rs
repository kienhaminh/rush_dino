//! Dictation in the chat box: the mic starts a listening session whose words land in the box
//! as they are heard (realtime WebRTC when available, with record-and-transcribe fallback);
//! ✓ finishes it and × cancels it.

use futures::FutureExt as _;
use gpui::{Context, Window};
use tokio::sync::mpsc;

use super::{ActiveDictation, Composer, DictationSession};
use crate::runtime::dictation::{
    BridgeEvent, DictationDraftAnchor, DictationPhase, DictationWsSession, SessionUpdate,
    bridge::WebRtcBridge,
};

fn is_hardware_or_permission_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("allow microphone access")
        || lower.contains("no microphone is available")
        || lower.contains("already in use")
        || lower.contains("blocked by the system")
        || lower.contains("macos only")
        || lower.contains("unavailable on this device")
}

impl Composer {
    pub fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dictation_phase {
            DictationPhase::Idle => self.start_dictation(window, cx),
            DictationPhase::Listening => self.stop_dictation(cx),
            DictationPhase::Checking | DictationPhase::Connecting => self.cancel_dictation(cx),
            DictationPhase::Finalizing => {}
        }
    }

    pub fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation_phase != DictationPhase::Listening {
            return;
        }
        self.dictation_phase = DictationPhase::Finalizing;
        if let Some(active) = &self.dictation {
            active.bridge.finish();
            if let DictationSession::Realtime(ws) = &active.session {
                ws.request_finish();
            }
        }
        cx.notify();
    }

    pub fn cancel_dictation(&mut self, cx: &mut Context<Self>) {
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation_task = None;
        self.dictation = None;
        if self.dictation_phase != DictationPhase::Idle {
            self.dictation_phase = DictationPhase::Idle;
            cx.notify();
        }
    }

    pub fn dismiss_dictation_error(&mut self, cx: &mut Context<Self>) {
        if self.dictation_error.take().is_some() {
            cx.notify();
        }
    }

    fn start_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation_phase.is_active() {
            return;
        }
        let state = self.app_state.read(cx);
        if !state.server_status.is_ready() {
            return;
        }
        let Some(api) = state.api.clone() else {
            return;
        };
        let tokio_handle = state.runtime().handle().clone();
        let anchor = DictationDraftAnchor::from_draft(&self.input.read(cx).value());

        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        let nonce = self.dictation_nonce;
        self.dictation_error = None;
        self.dictation_phase = DictationPhase::Checking;
        cx.notify();

        self.dictation_task = Some(cx.spawn_in(window, async move |view, cx| {
            let caps_result = tokio_handle
                .spawn({
                    let api = api.clone();
                    async move { api.dictation_capabilities().await }
                })
                .await;

            let caps = match caps_result {
                Ok(Ok(caps)) if caps.available => caps,
                Ok(Ok(caps)) => {
                    let message = caps
                        .reason
                        .filter(|r| !r.trim().is_empty())
                        .unwrap_or_else(|| {
                            "Connect OpenAI (with Codex CLI) or set a Gemini API key in Settings to use dictation."
                                .to_owned()
                        });
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                    return;
                }
                Ok(Err(err)) => {
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, err.message, cx));
                    return;
                }
                Err(_) => {
                    let _ = view.update(cx, |this, cx| {
                        this.fail_dictation(
                            nonce,
                            "Could not check dictation availability. Try again.".to_owned(),
                            cx,
                        )
                    });
                    return;
                }
            };

            if caps.supports_realtime() {
                let fallback_to_record =
                    Self::run_realtime_dictation(view.clone(), cx, nonce, &api, &tokio_handle, anchor.clone(), caps.record)
                        .await;
                if fallback_to_record {
                    log::warn!("Realtime dictation failed during connect; falling back to record-and-transcribe.");
                    Self::run_record_dictation(view, cx, nonce, api, tokio_handle, anchor).await;
                }
            } else if caps.record {
                Self::run_record_dictation(view, cx, nonce, api, tokio_handle, anchor).await;
            }
        }));
    }

    async fn run_realtime_dictation(
        view: gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
        nonce: u64,
        api: &crate::client::ApiClient,
        tokio_handle: &tokio::runtime::Handle,
        anchor: DictationDraftAnchor,
        can_fallback: bool,
    ) -> bool {
        let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel();
        let ws_request = match api.dictation_ws_request() {
            Ok(request) => request,
            Err(err) => {
                if can_fallback {
                    return true;
                }
                let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, err.message, cx));
                return false;
            }
        };

        let mut start_failed_fallback = false;
        let ws_rx_opt = view
            .update(cx, |this, cx| {
                if this.dictation_nonce != nonce || this.dictation_phase != DictationPhase::Checking
                {
                    return None;
                }
                let bridge = match WebRtcBridge::start(bridge_tx) {
                    Ok(bridge) => bridge,
                    Err(message) => {
                        if can_fallback && !is_hardware_or_permission_error(&message) {
                            start_failed_fallback = true;
                        } else {
                            this.fail_dictation(nonce, message, cx);
                        }
                        return None;
                    }
                };
                let (ws, ws_rx) = DictationWsSession::spawn(tokio_handle, ws_request);
                this.dictation = Some(ActiveDictation {
                    anchor,
                    bridge,
                    session: DictationSession::Realtime(ws),
                });
                this.dictation_phase = DictationPhase::Connecting;
                cx.notify();
                Some(ws_rx)
            })
            .ok()
            .flatten();

        let Some(mut ws_rx) = ws_rx_opt else {
            return start_failed_fallback;
        };

        let mut heard_any = false;
        let mut connected = false;

        loop {
            enum Next {
                Bridge(Option<BridgeEvent>),
                Ws(Option<SessionUpdate>),
            }
            let next = futures::select! {
                ev = bridge_rx.recv().fuse() => Next::Bridge(ev),
                upd = ws_rx.recv().fuse() => Next::Ws(upd),
            };
            let keep_going = match next {
                Next::Bridge(Some(BridgeEvent::Offer { sdp })) => view
                    .update(cx, |this, _| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        if let Some(ActiveDictation {
                            session: DictationSession::Realtime(ws),
                            ..
                        }) = &this.dictation
                        {
                            ws.send_offer(sdp);
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false),
                Next::Bridge(Some(BridgeEvent::Connected)) => {
                    connected = true;
                    view.update(cx, |this, _| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        if let Some(ActiveDictation {
                            session: DictationSession::Realtime(ws),
                            ..
                        }) = &this.dictation
                        {
                            ws.mark_connected();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false)
                }
                Next::Bridge(Some(BridgeEvent::ReadyToFinish)) => view
                    .update(cx, |this, _| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        if let Some(ActiveDictation {
                            session: DictationSession::Realtime(ws),
                            ..
                        }) = &this.dictation
                        {
                            ws.mark_ready_to_finish();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false),
                Next::Bridge(Some(BridgeEvent::Recorded { .. })) => true,
                Next::Bridge(Some(BridgeEvent::Failed(message))) => {
                    if can_fallback && !heard_any && !is_hardware_or_permission_error(&message) {
                        let _ = view.update(cx, |this, _| {
                            if this.dictation_nonce == nonce {
                                this.dictation = None;
                            }
                        });
                        return true;
                    }
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                    false
                }
                Next::Bridge(None) => false,
                Next::Ws(Some(SessionUpdate::Answer { sdp })) => view
                    .update(cx, |this, cx| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        if let Some(active) = &this.dictation {
                            if let Err(message) = active.bridge.apply_answer(&sdp) {
                                this.fail_dictation(nonce, message, cx);
                                return false;
                            }
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false),
                Next::Ws(Some(SessionUpdate::Phase(phase))) => view
                    .update(cx, |this, cx| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        this.dictation_phase = phase;
                        if phase == DictationPhase::Finalizing
                            && let Some(active) = &this.dictation
                        {
                            active.bridge.finish();
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false),
                Next::Ws(Some(SessionUpdate::Transcript { text, .. })) => {
                    if !text.trim().is_empty() {
                        heard_any = true;
                    }
                    view.update_in(cx, |this, window, cx| {
                        if this.dictation_nonce != nonce {
                            return false;
                        }
                        this.apply_dictation_transcript(&text, window, cx);
                        true
                    })
                    .unwrap_or(false)
                }
                Next::Ws(Some(SessionUpdate::Finished { heard_speech })) => {
                    let _ = view.update_in(cx, |this, window, cx| {
                        this.finish_dictation_cleanly(nonce, heard_speech, window, cx);
                    });
                    false
                }
                Next::Ws(Some(SessionUpdate::Error(message))) => {
                    if can_fallback && !connected && !heard_any {
                        let _ = view.update(cx, |this, _| {
                            if this.dictation_nonce == nonce {
                                this.dictation = None;
                            }
                        });
                        return true;
                    }
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                    false
                }
                Next::Ws(None) => {
                    if can_fallback && !connected && !heard_any {
                        let _ = view.update(cx, |this, _| {
                            if this.dictation_nonce == nonce {
                                this.dictation = None;
                            }
                        });
                        return true;
                    }
                    let _ = view.update(cx, |this, cx| {
                        this.fail_dictation(
                            nonce,
                            "The dictation connection closed. Your draft is ready to review."
                                .to_owned(),
                            cx,
                        );
                    });
                    false
                }
            };
            if !keep_going {
                break;
            }
        }
        false
    }

    async fn run_record_dictation(
        view: gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
        nonce: u64,
        api: std::sync::Arc<crate::client::ApiClient>,
        tokio_handle: tokio::runtime::Handle,
        anchor: DictationDraftAnchor,
    ) {
        let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel();
        let started = view
            .update(cx, |this, cx| {
                if this.dictation_nonce != nonce {
                    return false;
                }
                let bridge = match WebRtcBridge::start_recording(bridge_tx) {
                    Ok(bridge) => bridge,
                    Err(message) => {
                        this.fail_dictation(nonce, message, cx);
                        return false;
                    }
                };
                this.dictation = Some(ActiveDictation {
                    anchor,
                    bridge,
                    session: DictationSession::Record,
                });
                this.dictation_phase = DictationPhase::Connecting;
                cx.notify();
                true
            })
            .unwrap_or(false);
        if !started {
            return;
        }

        while let Some(event) = bridge_rx.recv().await {
            match event {
                BridgeEvent::Connected => {
                    let _ = view.update(cx, |this, cx| {
                        if this.dictation_nonce == nonce {
                            this.dictation_phase = DictationPhase::Listening;
                            cx.notify();
                        }
                    });
                }
                BridgeEvent::Recorded { wav_bytes } => {
                    let _ = view.update(cx, |this, cx| {
                        if this.dictation_nonce == nonce {
                            this.dictation_phase = DictationPhase::Finalizing;
                            cx.notify();
                        }
                    });
                    let result = tokio_handle
                        .spawn(async move { api.transcribe_dictation(wav_bytes).await })
                        .await;
                    let _ = view.update_in(cx, |this, window, cx| {
                        if this.dictation_nonce != nonce {
                            return;
                        }
                        match result {
                            Ok(Ok(text)) => {
                                let heard_speech = !text.trim().is_empty();
                                if heard_speech {
                                    this.apply_dictation_transcript(&text, window, cx);
                                }
                                this.finish_dictation_cleanly(nonce, heard_speech, window, cx);
                            }
                            Ok(Err(err)) => this.fail_dictation(nonce, err.message, cx),
                            Err(_) => this.fail_dictation(
                                nonce,
                                "Could not transcribe recorded audio. Try again.".to_owned(),
                                cx,
                            ),
                        }
                    });
                    break;
                }
                BridgeEvent::Failed(message) => {
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                    break;
                }
                BridgeEvent::Offer { .. } | BridgeEvent::ReadyToFinish => {}
            }
        }
    }

    fn apply_dictation_transcript(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        let Some(active) = &self.dictation else {
            return;
        };
        let updated = active.anchor.splice_transcript(text);
        self.has_text = !updated.trim().is_empty();
        self.input.update(cx, |input, cx| {
            input.set_value(updated, window, cx);
        });
        self.persist_draft(cx);
        cx.notify();
    }

    fn finish_dictation_cleanly(
        &mut self,
        nonce: u64,
        heard_speech: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dictation_nonce != nonce {
            return;
        }
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation = None;
        self.dictation_task = None;
        self.dictation_phase = DictationPhase::Idle;
        if !heard_speech {
            self.dictation_error =
                Some("No speech was detected. Check your microphone and try again.".to_owned());
        }
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn fail_dictation(&mut self, nonce: u64, message: String, cx: &mut Context<Self>) {
        if self.dictation_nonce != nonce {
            return;
        }
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation = None;
        self.dictation_task = None;
        self.dictation_phase = DictationPhase::Idle;
        self.dictation_error = Some(message);
        cx.notify();
    }
}
