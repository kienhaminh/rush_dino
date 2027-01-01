use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use crate::client::ApiClient;
use crate::client::api::websocket_url;

use super::{
    BridgeEvent, DictationDraftAnchor, DictationPhase, DictationWsSession, MAX_DRAFT_BYTES,
    MAX_EVENT_BYTES, ServerEvent, SessionUpdate, parse_bridge_event, parse_server_event,
};

#[test]
fn draft_anchor_preserves_existing_text_and_caps_utf8_safely() {
    let empty = DictationDraftAnchor::from_draft("   \n");
    assert_eq!(empty.prefix, "");
    assert_eq!(empty.splice_transcript("Xin chào"), "Xin chào");

    let with_text = DictationDraftAnchor::from_draft("Tóm tắt giúp tôi");
    assert_eq!(with_text.prefix, "Tóm tắt giúp tôi ");
    assert_eq!(
        with_text.splice_transcript("nội dung cuộc họp"),
        "Tóm tắt giúp tôi nội dung cuộc họp"
    );
    // Cumulative updates overwrite from the anchor rather than appending duplicates.
    assert_eq!(
        with_text.splice_transcript("nội dung cuộc họp sáng nay"),
        "Tóm tắt giúp tôi nội dung cuộc họp sáng nay"
    );

    let trailing_space = DictationDraftAnchor::from_draft("Note:\n");
    assert_eq!(trailing_space.prefix, "Note:\n");

    let huge = "á".repeat(MAX_DRAFT_BYTES);
    let spliced = with_text.splice_transcript(&huge);
    assert!(spliced.len() <= MAX_DRAFT_BYTES);
    assert!(spliced.starts_with(&with_text.prefix));
}

#[test]
fn parses_valid_and_malformed_server_and_bridge_events() {
    assert_eq!(
        parse_server_event(r#"{"type":"answer","sdp":"v=0"}"#),
        Ok(ServerEvent::Answer {
            sdp: "v=0".to_owned()
        })
    );
    assert_eq!(
        parse_server_event(r#"{"type":"transcript","text":"hello","is_final":true}"#),
        Ok(ServerEvent::Transcript {
            text: "hello".to_owned(),
            is_final: true
        })
    );
    assert_eq!(
        parse_server_event(r#"{"type":"finished"}"#),
        Ok(ServerEvent::Finished)
    );
    assert_eq!(
        parse_server_event(r#"{"type":"error","message":"   "}"#),
        Ok(ServerEvent::Error(
            "Dictation could not continue. Your draft is ready to review.".to_owned()
        ))
    );
    assert!(parse_server_event(r#"{"type":"answer","sdp":""}"#).is_err());
    assert!(parse_server_event(&"x".repeat(MAX_EVENT_BYTES + 1)).is_err());

    assert_eq!(
        parse_bridge_event(r#"{"type":"offer","sdp":"v=0"}"#),
        Some(BridgeEvent::Offer {
            sdp: "v=0".to_owned()
        })
    );
    assert_eq!(
        parse_bridge_event(r#"{"type":"connected"}"#),
        Some(BridgeEvent::Connected)
    );
    assert_eq!(
        parse_bridge_event(r#"{"type":"ready_to_finish"}"#),
        Some(BridgeEvent::ReadyToFinish)
    );
    assert_eq!(parse_bridge_event(r#"{"type":"offer","sdp":"   "}"#), None);

    // Recorded WAV base64 event decodes cleanly and rejects empty payloads.
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let wav = b"RIFFdemoWAVE";
    let encoded = STANDARD.encode(wav);
    let recorded_json = format!(r#"{{"type":"recorded","wav_base64":"{encoded}"}}"#);
    assert_eq!(
        parse_bridge_event(&recorded_json),
        Some(BridgeEvent::Recorded {
            wav_bytes: wav.to_vec()
        })
    );
    assert_eq!(
        parse_bridge_event(r#"{"type":"recorded","wav_base64":""}"#),
        None
    );

    // Backwards-compatible supports_realtime check.
    let legacy = crate::models::DictationCapabilities {
        available: true,
        realtime: false,
        record: false,
        reason: None,
    };
    assert!(legacy.supports_realtime());
    let gemini_only = crate::models::DictationCapabilities {
        available: true,
        realtime: false,
        record: true,
        reason: None,
    };
    assert!(!gemini_only.supports_realtime());
}

#[test]
fn builds_signed_websocket_urls_and_headers() {
    assert_eq!(
        websocket_url("http://127.0.0.1:28847/", "/api/ws/dictation").unwrap(),
        "ws://127.0.0.1:28847/api/ws/dictation"
    );
    assert_eq!(
        websocket_url("https://dino.local:8443", "/api/ws/dictation").unwrap(),
        "wss://dino.local:8443/api/ws/dictation"
    );
    assert!(websocket_url("ftp://example.com", "/api/ws/dictation").is_err());

    let client = ApiClient::new("http://127.0.0.1:28847", "0011223344556677").unwrap();
    let request = client.dictation_ws_request().unwrap();
    assert_eq!(
        request.uri().to_string(),
        "ws://127.0.0.1:28847/api/ws/dictation"
    );
    let auth = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(auth.starts_with("HMAC-SHA256 "), "{auth}");
}

#[tokio::test]
#[allow(clippy::result_large_err)]
async fn signed_ws_session_streams_transcript_and_finishes_cleanly() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut captured_auth = None;
        let mut ws = tokio_tungstenite::accept_hdr_async(
            tcp,
            |req: &tokio_tungstenite::tungstenite::handshake::server::Request, resp| {
                captured_auth = req
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Ok(resp)
            },
        )
        .await
        .unwrap();
        assert!(
            captured_auth
                .as_deref()
                .is_some_and(|v| v.starts_with("HMAC-SHA256 "))
        );

        let start = match ws.next().await.unwrap().unwrap() {
            Message::Text(raw) => serde_json::from_str::<Value>(&raw).unwrap(),
            other => panic!("unexpected start frame: {other:?}"),
        };
        assert_eq!(start["type"], "start");
        assert_eq!(start["sdp"], "v=0-offer");

        ws.send(Message::Text(
            json!({ "type": "answer", "sdp": "v=0-answer" }).to_string(),
        ))
        .await
        .unwrap();
        ws.send(Message::Ping(b"hb".to_vec())).await.unwrap();
        match ws.next().await.unwrap().unwrap() {
            Message::Pong(bytes) => assert_eq!(bytes, b"hb"),
            other => panic!("expected pong, got {other:?}"),
        }

        ws.send(Message::Text(
            json!({ "type": "transcript", "text": "hello world", "is_final": false }).to_string(),
        ))
        .await
        .unwrap();

        let finish = match ws.next().await.unwrap().unwrap() {
            Message::Text(raw) => serde_json::from_str::<Value>(&raw).unwrap(),
            other => panic!("unexpected finish frame: {other:?}"),
        };
        assert_eq!(finish["type"], "finish");

        ws.send(Message::Text(
            json!({ "type": "transcript", "text": "hello world!", "is_final": true }).to_string(),
        ))
        .await
        .unwrap();
        ws.send(Message::Text(json!({ "type": "finished" }).to_string()))
            .await
            .unwrap();
    });

    let client = ApiClient::new(format!("http://{addr}"), "0011223344556677").unwrap();
    let request = client.dictation_ws_request().unwrap();
    let (session, mut updates) =
        DictationWsSession::spawn(&tokio::runtime::Handle::current(), request);

    session.send_offer("v=0-offer".to_owned());
    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Answer {
            sdp: "v=0-answer".to_owned()
        })
    );

    session.mark_connected();
    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Phase(DictationPhase::Listening))
    );

    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Transcript {
            text: "hello world".to_owned(),
            is_final: false
        })
    );

    session.request_finish();
    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Phase(DictationPhase::Finalizing))
    );
    session.mark_ready_to_finish();

    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Transcript {
            text: "hello world!".to_owned(),
            is_final: true
        })
    );
    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Finished { heard_speech: true })
    );

    server.await.unwrap();
}

#[tokio::test]
async fn server_error_event_surfaces_message_and_stops_session() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(tcp).await.unwrap();
        let _ = ws.next().await;
        ws.send(Message::Text(
            json!({ "type": "error", "message": "Install Codex CLI to use dictation" }).to_string(),
        ))
        .await
        .unwrap();
    });

    let client = ApiClient::new(format!("http://{addr}"), "0011223344556677").unwrap();
    let request = client.dictation_ws_request().unwrap();
    let (session, mut updates) =
        DictationWsSession::spawn(&tokio::runtime::Handle::current(), request);
    session.send_offer("v=0-offer".to_owned());

    assert_eq!(
        updates.recv().await,
        Some(SessionUpdate::Error(
            "Install Codex CLI to use dictation".to_owned()
        ))
    );
    assert_eq!(updates.recv().await, None);
    server.await.unwrap();
}
