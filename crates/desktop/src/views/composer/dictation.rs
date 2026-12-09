//! Dictation in the chat box: the mic starts a listening session whose words land in the box
//! as they are heard; ✓ finishes it and × cancels it.

use futures::FutureExt as _;
use gpui::{Context, Window};
use tokio::sync::mpsc;

use super::{ActiveDictation, Composer};
use crate::client::dictation::{
    BridgeEvent, DictationDraftAnchor, DictationPhase, DictationWsSession, SessionUpdate,
    bridge::WebRtcBridge,
};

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
            active.ws.request_finish();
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

            match caps_result {
                Ok(Ok(caps)) if caps.available => {}
                Ok(Ok(caps)) => {
                    let message =
                        caps.reason
                            .filter(|r| !r.trim().is_empty())
                            .unwrap_or_else(|| {
                                "Connect OpenAI in Settings and install Codex CLI to use dictation."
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
            }

            let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel();
            let ws_request = match api.dictation_ws_request() {
                Ok(request) => request,
                Err(err) => {
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, err.message, cx));
                    return;
                }
            };

            let ws_rx_opt = view
                .update(cx, |this, cx| {
                    if this.dictation_nonce != nonce
                        || this.dictation_phase != DictationPhase::Checking
                    {
                        return None;
                    }
                    let bridge = match WebRtcBridge::start(bridge_tx) {
                        Ok(bridge) => bridge,
                        Err(message) => {
                            this.fail_dictation(nonce, message, cx);
                            return None;
                        }
                    };
                    let (ws, ws_rx) = DictationWsSession::spawn(&tokio_handle, ws_request);
                    this.dictation = Some(ActiveDictation { anchor, bridge, ws });
                    this.dictation_phase = DictationPhase::Connecting;
                    cx.notify();
                    Some(ws_rx)
                })
                .ok()
                .flatten();

            let Some(mut ws_rx) = ws_rx_opt else {
                return;
            };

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
                            if let Some(active) = &this.dictation {
                                active.ws.send_offer(sdp);
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::Connected)) => view
                        .update(cx, |this, _| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                active.ws.mark_connected();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::ReadyToFinish)) => view
                        .update(cx, |this, _| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                active.ws.mark_ready_to_finish();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::Failed(message))) => {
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
                    Next::Ws(Some(SessionUpdate::Transcript { text, .. })) => view
                        .update_in(cx, |this, window, cx| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            this.apply_dictation_transcript(&text, window, cx);
                            true
                        })
                        .unwrap_or(false),
                    Next::Ws(Some(SessionUpdate::Finished { heard_speech })) => {
                        let _ = view.update_in(cx, |this, window, cx| {
                            this.finish_dictation_cleanly(nonce, heard_speech, window, cx);
                        });
                        false
                    }
                    Next::Ws(Some(SessionUpdate::Error(message))) => {
                        let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                        false
                    }
                    Next::Ws(None) => {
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
        }));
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
