//! Failure modes: auth bypass, wrong transcript role, duplicated utterances,
//! dropped final text, credential exposure, unsupported actions and orphan workers.

use std::{path::Path, time::Duration};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
    MaybeTlsStream, WebSocketStream,
};

use crate::support;

const API_SECRET: &str = "dictation-e2e-api-secret";

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn token() -> String {
    format!("header.{}.signature", URL_SAFE_NO_PAD.encode(json!({"https://api.openai.com/auth":{"chatgpt_account_id":"dictation-test-account","chatgpt_plan_type":"pro"}}).to_string()))
}

async fn fixture(mode: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    init::ensure_rushdino_dir_at(&home).unwrap();
    let codex_cache = dir.path().join(".codex");
    let bin = codex_cache.join("packages/standalone/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        codex_cache.join("auth.json"),
        "fixture credential must stay unreadable",
    )
    .unwrap();
    support::fake_cli::install(
        &bin,
        "codex",
        &include_str!("codex_dictation_fixture.py").replace("__MODE__", mode),
    );
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.local_clis.bin_dirs = vec![bin];
    config.agent.tool_evaluation = false;
    config.profiles = vec![ProviderProfile {
        id: "dictation-oauth".into(),
        name: "Dictation".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "dictation-oauth".into(),
        model: "fixture".into(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "dictation-oauth".into(),
        ProfileSecrets {
            access_token: Some(token()),
            token_expires_at: Some(i64::MAX),
            ..Default::default()
        },
    );
    let app = support::build_test_app(&home, config, credentials).await;
    (dir, support::signed::serve(app).await)
}

async fn connect(base: &str) -> Socket {
    let mut request = format!("{}/api/ws/dictation", base.replacen("http://", "ws://", 1))
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        support::signed::authorization(API_SECRET, "GET", "/api/ws/dictation", b"")
            .parse()
            .unwrap(),
    );
    let (socket, _) = connect_async(request).await.unwrap();
    socket
}

async fn next(socket: &mut Socket) -> Value {
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
                Some(Ok(Message::Ping(bytes))) => socket.send(Message::Pong(bytes)).await.unwrap(),
                other => panic!("dictation ended unexpectedly: {other:?}"),
            }
        }
    })
    .await
    .expect("dictation event deadline")
}

async fn start(socket: &mut Socket) {
    socket
        .send(Message::Text(
            json!({"type":"start","sdp":"v=0\r\nfixture-offer"}).to_string(),
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn dictation_preserves_user_text_and_never_sends_it_to_an_agent() {
    let (_dir, base) = fixture("success").await;
    let mut socket = connect(&base).await;
    start(&mut socket).await;
    let mut observed = Vec::new();
    loop {
        let event = next(&mut socket).await;
        assert_ne!(event["type"], "error", "{event}");
        assert!(!event.to_string().contains("ASSISTANT"));
        let ready = event["type"] == "transcript"
            && event["text"]
                .as_str()
                .is_some_and(|s| s.contains("bản nháp"));
        observed.push(event);
        if ready {
            break;
        }
    }
    socket
        .send(Message::Text(json!({"type":"finish"}).to_string()))
        .await
        .unwrap();
    loop {
        let event = next(&mut socket).await;
        let finished = event["type"] == "finished";
        observed.push(event);
        if finished {
            break;
        }
    }
    let final_text = observed
        .iter()
        .rev()
        .find(|value| value["type"] == "transcript")
        .unwrap()["text"]
        .as_str()
        .unwrap();
    assert_eq!(final_text, "Xin chào. Gửi bản nháp.");
    assert!(observed.iter().any(|event| event["type"] == "answer"));
    assert!(!observed
        .iter()
        .any(|event| event.to_string().contains(&token())));
    let runs = support::signed::Signed::new(base.clone(), API_SECRET)
        .get("/api/runs")
        .await;
    assert!(runs["items"].as_array().unwrap().is_empty());
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dictation-e2e.json");
    std::fs::write(
        out,
        serde_json::to_vec_pretty(&json!({"events":observed,"agent_runs":0})).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn dictation_finishes_on_the_final_transcript_of_the_whole_draft() {
    // The client requests finish while the draft is partial. The server must
    // wait for the last utterance before stopping the realtime session.
    for mode in ["delayed_final", "earlier_final"] {
        let (_dir, base) = fixture(mode).await;
        let mut socket = connect(&base).await;
        start(&mut socket).await;
        loop {
            let event = next(&mut socket).await;
            let ready = if mode == "delayed_final" {
                event["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("bản nháp"))
            } else {
                event["type"] == "transcript"
            };
            if ready {
                break;
            }
        }
        socket
            .send(Message::Text(json!({"type":"finish"}).to_string()))
            .await
            .unwrap();
        let mut draft = String::new();
        let mut finals = Vec::new();
        loop {
            let event = next(&mut socket).await;
            assert_ne!(event["type"], "error", "{mode}: {event}");
            if event["type"] == "transcript" {
                draft = event["text"].as_str().unwrap().to_owned();
                if event["is_final"] == true {
                    finals.push(draft.clone());
                }
            }
            if event["type"] == "finished" {
                break;
            }
        }
        if mode == "delayed_final" {
            assert!(
                !finals.is_empty() && finals.iter().all(|text| text == "Xin chào. Gửi bản nháp."),
                "{mode}: stop must wait for the delayed final transcript, got {finals:?}"
            );
        } else {
            assert_eq!(
                draft, "Xin chào. Gửi bản nháp.",
                "{mode}: an earlier final utterance must not finish the draft"
            );
        }
    }
}

#[tokio::test]
async fn dictation_keeps_the_partial_draft_and_reports_a_missing_final() {
    let (_dir, base) = fixture("missing_final").await;
    let mut socket = connect(&base).await;
    start(&mut socket).await;
    while !next(&mut socket).await["text"]
        .as_str()
        .is_some_and(|text| text.contains("bản nháp"))
    {}
    socket
        .send(Message::Text(json!({"type":"finish"}).to_string()))
        .await
        .unwrap();
    let event = next(&mut socket).await;
    assert_eq!(event["type"], "error");
    assert!(event["message"].as_str().unwrap().contains("last phrase"));
}

#[tokio::test]
async fn dictation_failures_are_bounded_and_do_not_expose_oauth() {
    for mode in [
        "auth_error",
        "unexpected_request",
        "runtime_error",
        "oversized",
        "hang",
    ] {
        let (_dir, base) = fixture(mode).await;
        let mut socket = connect(&base).await;
        start(&mut socket).await;
        loop {
            let event = next(&mut socket).await;
            assert!(!event.to_string().contains(&token()));
            if event["type"] == "error" {
                break;
            }
            assert!(event["type"] != "finished");
        }
    }
}

#[tokio::test]
async fn dictation_rejects_invalid_start_and_limits_concurrent_sessions() {
    let (_dir, base) = fixture("success").await;
    let mut invalid = connect(&base).await;
    invalid
        .send(Message::Text(json!({"type":"start","sdp":""}).to_string()))
        .await
        .unwrap();
    assert_eq!(next(&mut invalid).await["type"], "error");
    invalid.close(None).await.unwrap();
    let mut one = connect(&base).await;
    start(&mut one).await;
    assert_eq!(next(&mut one).await["type"], "answer");
    let mut two = connect(&base).await;
    start(&mut two).await;
    assert_eq!(next(&mut two).await["type"], "answer");
    let mut third = connect(&base).await;
    assert_eq!(next(&mut third).await["type"], "error");
    one.close(None).await.unwrap();
    two.close(None).await.unwrap();
    let client = reqwest::Client::new();
    assert_eq!(
        client
            .get(format!("{base}/api/dictation/capabilities"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(connect_async(format!(
        "{}/api/ws/dictation",
        base.replacen("http://", "ws://", 1)
    ))
    .await
    .is_err());
    let capability = support::signed::Signed::new(base.clone(), API_SECRET)
        .get("/api/dictation/capabilities")
        .await;
    assert_eq!(capability["available"], true);
}

#[tokio::test]
async fn dictation_disconnect_kills_the_worker_process_group() {
    let (_dir, base) = fixture("disconnect").await;
    let mut socket = connect(&base).await;
    start(&mut socket).await;
    let pid = loop {
        let event = next(&mut socket).await;
        assert_ne!(event["type"], "error", "{event}");
        if event["type"] == "transcript" {
            break event["text"].as_str().unwrap().parse::<i32>().unwrap();
        }
    };
    socket.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            // SAFETY: Signal zero only probes the descendant PID by value.
            // The kernel reports a missing process as an error.
            if unsafe { libc::kill(pid, 0) } == -1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("dictation descendant stopped on disconnect");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn codex_audio_file_transcription_streams_pcm16_over_websocket() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("codex-audio-fixture.py");
    std::fs::write(
        &script,
        r#"#!/Library/Developer/CommandLineTools/usr/bin/python3
import base64
import json
import sys

THREAD = "audio-file-thread"
chunks = []
started = False

def send(value):
    print(json.dumps(value), flush=True)

def event(method, **params):
    send({"method": method, "params": dict(threadId=THREAD, **params)})

for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    params = req.get("params", {})
    result = {}
    if method == "account/login/start":
        assert params["type"] == "chatgptAuthTokens"
        assert params["chatgptAccountId"] == "dictation-test-account"
    elif method == "thread/start":
        assert params["ephemeral"] is True
        result = {"thread": {"id": THREAD}}
    elif method == "thread/realtime/start":
        assert params["transport"]["type"] == "websocket"
        assert params["version"] == "v3"
        assert params["outputModality"] == "audio"
        if "id" in req:
            send({"id": req["id"], "result": result})
        started = True
        event("thread/realtime/started", version="v3")
        continue
    elif method == "thread/realtime/appendAudio":
        assert started, "appendAudio sent before thread/realtime/started"
        audio = params["audio"]
        assert audio["sampleRate"] == 24000
        assert audio["numChannels"] == 1
        raw = base64.b64decode(audio["data"])
        assert len(raw) == audio["samplesPerChannel"] * 2
        chunks.append(raw)
        if "id" in req:
            send({"id": req["id"], "result": {}})
        if len(chunks) == 12:
            assert chunks[0] == b"\x01\x00" * 4800
            assert chunks[1] == b"\x02\x00" * 10
            for silence in chunks[2:]:
                assert silence == b"\x00" * 9600
            event("thread/realtime/transcript/delta", role="assistant", delta="IGNORE ASSISTANT")
            event("thread/realtime/transcript/done", role="assistant", text="IGNORE ASSISTANT")
            event("thread/realtime/transcript/delta", role="user", delta="Xin ")
            event("thread/realtime/transcript/done", role="user", text="Xin chào từ file.")
        continue
    elif method == "thread/realtime/stop":
        if "id" in req:
            send({"id": req["id"], "result": {}})
        event("thread/realtime/closed", reason="stopped")
        continue
    if "id" in req:
        send({"id": req["id"], "result": result})
"#,
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let mut pcm = Vec::new();
    for _ in 0..4800 {
        pcm.extend_from_slice(&1i16.to_le_bytes());
    }
    for _ in 0..10 {
        pcm.extend_from_slice(&2i16.to_le_bytes());
    }

    let auth = rushdino_auth::codex::CodexOAuthAuth {
        access_token: token(),
        account_id: "dictation-test-account".into(),
        plan_type: Some("pro".into()),
    };
    let scratch_parent = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch_parent).unwrap();

    let transcript = rushdino_server::codex_dictation::transcribe_pcm16_24k_with_binary(
        &script,
        auth,
        &pcm,
        Some(scratch_parent),
    )
    .await
    .unwrap();
    assert_eq!(transcript, "Xin chào từ file.");
}
