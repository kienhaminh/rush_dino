//! Microphone + WebRTC peer bridge for desktop dictation.
//!
//! On macOS a hidden non-persistent `WKWebView` loaded at `http://localhost/` opens the system
//! microphone with `getUserMedia`, negotiates the WebRTC SDP offer/answer with `codex_dictation`
//! over the server's signed WebSocket, and posts lifecycle/ICE events back to Rust. Elsewhere
//! dictation reports platform unavailability cleanly.

use tokio::sync::mpsc;

use super::BridgeEvent;

pub use imp::WebRtcBridge;

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{BridgeEvent, mpsc};

    pub struct WebRtcBridge;

    impl WebRtcBridge {
        pub fn start(_events: mpsc::UnboundedSender<BridgeEvent>) -> Result<Self, String> {
            Err("Dictation is available on macOS only.".to_owned())
        }

        pub fn apply_answer(&self, _sdp: &str) -> Result<(), String> {
            Ok(())
        }

        pub fn finish(&self) {}

        pub fn close(&self) {}
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::{Cell, RefCell};

    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{
        NSError, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL,
    };
    use objc2_web_kit::{
        WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction,
        WKNavigationActionPolicy, WKNavigationDelegate, WKPermissionDecision, WKScriptMessage,
        WKScriptMessageHandler, WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration,
        WKWebsiteDataStore,
    };

    use super::{BridgeEvent, mpsc};
    use crate::client::dictation::parse_bridge_event;

    const HANDLER_NAME: &str = "dictation";

    const BRIDGE_HTML: &str = r#"<!doctype html>
<html>
<head><meta charset="utf-8"></head>
<body>
<script>
(() => {
  const post = (payload) => {
    try {
      window.webkit.messageHandlers.dictation.postMessage(JSON.stringify(payload));
    } catch (_) {}
  };

  let stream = null;
  let silence = null;
  let peer = null;
  let channel = null;
  let audioCtx = null;
  let remoteAudio = null;
  let finishing = false;
  let closed = false;

  const stopTracks = (mediaStream) => {
    if (!mediaStream) return;
    for (const track of mediaStream.getTracks()) {
      try { track.stop(); } catch (_) {}
    }
  };

  const cleanup = () => {
    if (closed) return;
    closed = true;
    stopTracks(stream);
    stopTracks(silence);
    stream = null;
    silence = null;
    try { channel?.close(); } catch (_) {}
    try { peer?.close(); } catch (_) {}
    try { remoteAudio?.remove(); } catch (_) {}
    try { void audioCtx?.close()?.catch(() => {}); } catch (_) {}
    channel = null;
    peer = null;
    audioCtx = null;
    remoteAudio = null;
  };

  const fail = (message) => {
    cleanup();
    post({ type: "failed", message });
  };

  window.__rushdinoApplyAnswer = async (sdp) => {
    if (closed || !peer) return;
    try {
      await peer.setRemoteDescription({ type: "answer", sdp });
    } catch (_) {
      fail("Could not connect dictation. Try again.");
    }
  };

  window.__rushdinoFinish = async () => {
    if (closed || finishing) {
      post({ type: "ready_to_finish" });
      return;
    }
    finishing = true;
    try {
      if (peer && typeof AudioContext !== "undefined") {
        audioCtx = new AudioContext();
        const destination = audioCtx.createMediaStreamDestination();
        const source = audioCtx.createConstantSource();
        source.offset.value = 0;
        source.connect(destination);
        source.start();
        silence = destination.stream;
        const sender = peer.getSenders().find((item) => item.track && item.track.kind === "audio");
        const replacing = sender ? sender.replaceTrack(silence.getAudioTracks()[0] ?? null) : null;
        stopTracks(stream);
        if (replacing) await replacing;
        await audioCtx.resume();
        await new Promise((resolve) => setTimeout(resolve, 600));
      } else {
        stopTracks(stream);
      }
      if (!closed && channel && channel.readyState === "open") {
        channel.send(JSON.stringify({ type: "session.close" }));
      }
      post({ type: "ready_to_finish" });
    } catch (_) {
      stopTracks(stream);
      post({ type: "ready_to_finish" });
    }
  };

  window.__rushdinoStop = () => {
    cleanup();
  };

  const start = async () => {
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia || typeof RTCPeerConnection === "undefined") {
      fail("Microphone dictation is unavailable on this device.");
      return;
    }
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
        },
        video: false,
      });
      if (closed) {
        stopTracks(stream);
        return;
      }
      peer = new RTCPeerConnection({ iceServers: [] });
      for (const track of stream.getAudioTracks()) {
        track.onended = () => {
          if (!finishing && !closed) {
            fail("The microphone was disconnected. Try again.");
          }
        };
        peer.addTrack(track, stream);
      }
      channel = peer.createDataChannel("oai-events");
      peer.ontrack = ({ track }) => {
        if (closed) return;
        const audio = document.createElement("audio");
        audio.muted = true;
        audio.autoplay = true;
        audio.srcObject = new MediaStream([track]);
        remoteAudio?.remove();
        remoteAudio = audio;
        document.body.appendChild(audio);
        void audio.play().catch(() => {});
      };
      peer.onconnectionstatechange = () => {
        if (closed || !peer) return;
        if (peer.connectionState === "connected" && !finishing) {
          post({ type: "connected" });
        } else if (peer.connectionState === "failed") {
          fail("The microphone connection was interrupted. Try again.");
        }
      };

      const offer = await peer.createOffer();
      await peer.setLocalDescription(offer);
      if (closed) return;
      if (peer.iceGatheringState !== "complete") {
        await new Promise((resolve, reject) => {
          const timer = setTimeout(() => {
            peer?.removeEventListener("icegatheringstatechange", changed);
            reject(new Error("ICE timeout"));
          }, 8000);
          const changed = () => {
            if (closed || !peer || peer.iceGatheringState === "complete") {
              clearTimeout(timer);
              peer?.removeEventListener("icegatheringstatechange", changed);
              resolve();
            }
          };
          peer.addEventListener("icegatheringstatechange", changed);
        });
      }
      if (closed || !peer) return;
      const sdp = peer.localDescription?.sdp;
      if (!sdp) {
        fail("Could not prepare the microphone connection.");
        return;
      }
      post({ type: "offer", sdp });
    } catch (failure) {
      const name = failure && failure.name ? failure.name : "";
      if (name === "NotAllowedError") {
        fail("Allow microphone access for RushDino in System Settings → Privacy & Security → Microphone.");
      } else if (name === "NotFoundError") {
        fail("No microphone is available.");
      } else {
        fail("Could not start the microphone. Check its permission and try again.");
      }
    }
  };

  void start();
})();
</script>
</body>
</html>"#;

    struct Live {
        view: Retained<WKWebView>,
        // The navigation and UI delegate properties are weak.
        _delegate: Retained<DictationDelegate>,
    }

    pub struct Ivars {
        first: Cell<bool>,
        events: mpsc::UnboundedSender<BridgeEvent>,
    }

    // SAFETY: This direct NSObject subclass uses objc2-managed ivars and is main-thread only.
    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Ivars]
        struct DictationDelegate;

        // SAFETY: NSObject supplies all required methods unchanged.
        unsafe impl NSObjectProtocol for DictationDelegate {}

        // SAFETY: The selectors and argument types match WKNavigationDelegate, including
        // nullable navigation objects. Each policy block is called exactly once before return.
        unsafe impl WKNavigationDelegate for DictationDelegate {
            #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
            fn decide(
                &self,
                _web_view: &WKWebView,
                _action: &WKNavigationAction,
                decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
            ) {
                let allow = self.ivars().first.replace(false);
                decision.call((if allow {
                    WKNavigationActionPolicy::Allow
                } else {
                    WKNavigationActionPolicy::Cancel
                },));
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            fn did_fail(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                let _ = self.ivars().events.send(BridgeEvent::Failed(
                    error.localizedDescription().to_string(),
                ));
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn did_fail_provisional(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                let _ = self.ivars().events.send(BridgeEvent::Failed(
                    error.localizedDescription().to_string(),
                ));
            }

            #[unsafe(method(webViewWebContentProcessDidTerminate:))]
            fn terminated(&self, _web_view: &WKWebView) {
                let _ = self.ivars().events.send(BridgeEvent::Failed(
                    "The microphone bridge stopped unexpectedly. Try again.".to_owned(),
                ));
            }
        }

        // SAFETY: The capture selector matches WKUIDelegate and answers the borrowed block once.
        unsafe impl WKUIDelegate for DictationDelegate {
            #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
            fn request_media_capture(
                &self,
                _web_view: &WKWebView,
                origin: &WKSecurityOrigin,
                _frame: &WKFrameInfo,
                media_type: WKMediaCaptureType,
                decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
            ) {
                // SAFETY: WebKit lends a live WKSecurityOrigin to this main-thread callback.
                let host = unsafe { origin.host() }.to_string();
                let decision =
                    if media_type == WKMediaCaptureType::Microphone && host == "localhost" {
                        WKPermissionDecision::Grant
                    } else {
                        WKPermissionDecision::Deny
                    };
                decision_handler.call((decision,));
            }
        }

        // SAFETY: The required selector takes a controller and message borrowed for this call.
        unsafe impl WKScriptMessageHandler for DictationDelegate {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn did_receive_script_message(
                &self,
                _controller: &objc2_web_kit::WKUserContentController,
                message: &WKScriptMessage,
            ) {
                // SAFETY: WebKit keeps the message live here. Its body stays untyped until downcast.
                let body = unsafe { message.body() };
                if let Some(text) = body.downcast_ref::<NSString>()
                    && let Some(event) = parse_bridge_event(&text.to_string())
                {
                    let _ = self.ivars().events.send(event);
                }
            }
        }
    );

    impl DictationDelegate {
        fn new(
            mtm: MainThreadMarker,
            events: mpsc::UnboundedSender<BridgeEvent>,
        ) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars {
                first: Cell::new(true),
                events,
            });
            // SAFETY: The fresh allocation has its ivars set and is passed once to NSObject.init.
            unsafe { msg_send![super(this), init] }
        }
    }

    pub struct WebRtcBridge {
        // Owning the WebKit objects keeps close and Drop on their creating thread.
        live: RefCell<Option<Live>>,
    }

    impl WebRtcBridge {
        pub fn start(events: mpsc::UnboundedSender<BridgeEvent>) -> Result<Self, String> {
            let Some(mtm) = MainThreadMarker::new() else {
                return Err("Dictation must start on the application main thread.".to_owned());
            };
            // SAFETY: The marker proves we construct this WebKit object on the main thread.
            let config = unsafe { WKWebViewConfiguration::new(mtm) };
            let delegate = DictationDelegate::new(mtm, events);
            // SAFETY: This configuration is fresh, so the handler name is unused. The delegate
            // implements WKScriptMessageHandler and stays retained until it is unregistered.
            unsafe {
                config
                    .defaultWebpagePreferences()
                    .setAllowsContentJavaScript(true);
                config
                    .preferences()
                    .setJavaScriptCanOpenWindowsAutomatically(false);
                config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
                let handler_name = NSString::from_str(HANDLER_NAME);
                config.userContentController().addScriptMessageHandler_name(
                    ProtocolObject::from_ref(&*delegate),
                    &handler_name,
                );
            }

            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
            // SAFETY: WebKit initializes a fresh main-thread allocation with a finite frame
            // and the fully configured, still retained configuration.
            let view = unsafe {
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config)
            };
            // SAFETY: The registered object implements both protocols and Live retains it
            // until close clears both weak references.
            unsafe {
                view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            }

            let base_url = NSURL::URLWithString(&NSString::from_str("http://localhost/"));
            let html = NSString::from_str(BRIDGE_HTML);
            // SAFETY: The main-thread view has both delegates and WebKit copies the HTML
            // and optional base URL for the navigation.
            if unsafe { view.loadHTMLString_baseURL(&html, base_url.as_deref()) }.is_none() {
                return Err("Could not start the microphone bridge.".to_owned());
            }
            Ok(Self {
                live: RefCell::new(Some(Live {
                    view,
                    _delegate: delegate,
                })),
            })
        }

        pub fn apply_answer(&self, sdp: &str) -> Result<(), String> {
            let escaped =
                serde_json::to_string(sdp).map_err(|err| format!("invalid SDP answer: {err}"))?;
            self.eval(&format!("window.__rushdinoApplyAnswer?.({escaped});"));
            Ok(())
        }

        pub fn finish(&self) {
            self.eval("window.__rushdinoFinish?.();");
        }

        pub fn close(&self) {
            if let Some(live) = self.live.take() {
                let script = NSString::from_str("window.__rushdinoStop?.();");
                let handler_name = NSString::from_str(HANDLER_NAME);
                // SAFETY: Taking Live makes teardown run once. It owns the main-thread view
                // and delegate through unregistration. No completion block outlives this call.
                unsafe {
                    live.view
                        .evaluateJavaScript_completionHandler(&script, None);
                    live.view
                        .configuration()
                        .userContentController()
                        .removeScriptMessageHandlerForName(&handler_name);
                    live.view.setNavigationDelegate(None);
                    live.view.setUIDelegate(None);
                    live.view.stopLoading();
                }
            }
        }

        fn eval(&self, script: &str) {
            let view = self.live.borrow().as_ref().map(|live| live.view.clone());
            if let Some(view) = view {
                let js = NSString::from_str(script);
                // SAFETY: The main-thread view is retained, the NSString lives through the
                // call, and WebKit receives no callback borrowing Rust state.
                unsafe { view.evaluateJavaScript_completionHandler(&js, None) };
            }
        }
    }

    impl Drop for WebRtcBridge {
        fn drop(&mut self) {
            self.close();
        }
    }
}
