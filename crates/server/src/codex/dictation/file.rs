use std::{path::Path, time::Duration};

#[cfg(feature = "test-support")]
use std::path::PathBuf;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_common::{AppError, Result};
use serde_json::json;

use super::protocol::{wait_started, Client, TranscriptDraft};
use crate::codex_app_server::{
    codex_features, features_json, launch, AppServer, Features, HandshakeStage, Launch,
};
use crate::codex_oauth::CodexOAuthAuth;

const BOOTSTRAP_LIMIT: Duration = Duration::from_secs(20);
const STARTED_LIMIT: Duration = Duration::from_secs(20);
const TRANSCRIBE_LIMIT: Duration = Duration::from_secs(90);
const STOP_LIMIT: Duration = Duration::from_secs(2);
const CHUNK_BYTES: usize = 9_600; // 4,800 mono PCM16 samples = 200 ms at 24 kHz
const SILENCE_CHUNKS: usize = 10; // 2.0 s trailing silence so server VAD closes the utterance
const WAIT_FIRST_TEXT: Duration = Duration::from_secs(12);
const WAIT_PENDING_FINAL: Duration = Duration::from_secs(6);
const WAIT_IDLE_AFTER_FINAL: Duration = Duration::from_secs(2);
const FEATURES: &Features = &codex_features(true, false);

pub(super) async fn transcribe_pcm16_24k(
    binary: &Path,
    auth: CodexOAuthAuth,
    pcm16_24k: &[u8],
    #[cfg(feature = "test-support")] scratch_in: Option<PathBuf>,
) -> Result<String> {
    if auth.access_token.is_empty() || auth.account_id.is_empty() {
        return Err(unavailable());
    }
    if pcm16_24k.len() < 2 {
        return Err(AppError::Validation(
            "Audio file contains no decodable sound.".into(),
        ));
    }
    if !Path::new(rushdino_security::confinement::SANDBOX_EXEC).is_file() {
        return Err(unavailable());
    }

    let AppServer {
        mut process,
        stdin,
        stdout,
        scratch,
    } = launch(
        binary,
        &Launch {
            scratch_prefix: "rushdino-codex-audio-",
            features: FEATURES,
            unavailable,
            #[cfg(feature = "test-support")]
            scratch_in,
        },
    )
    .await?;

    let result = tokio::time::timeout(
        TRANSCRIBE_LIMIT,
        run_session(stdin, stdout, &auth, &scratch, pcm16_24k),
    )
    .await
    .unwrap_or_else(|_| Err(unavailable()));
    process.stop().await;
    result
}

async fn run_session(
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    auth: &CodexOAuthAuth,
    scratch: &Path,
    pcm16_24k: &[u8],
) -> Result<String> {
    let mut client = Client::new(stdin, stdout);
    tokio::time::timeout(BOOTSTRAP_LIMIT, async {
        client
            .handshake("rushdino-audio-transcribe", auth)
            .await
            .map_err(|(stage, error)| match stage {
                HandshakeStage::Initialize => at_stage(error, "initialize"),
                HandshakeStage::Initialized => error,
                HandshakeStage::Login => at_stage(error, "login"),
            })
    })
    .await
    .map_err(|_| unavailable())??;

    let thread = tokio::time::timeout(
        BOOTSTRAP_LIMIT,
        client.request(
            "thread/start",
            json!({
                "cwd": scratch.to_string_lossy(),
                "ephemeral": true,
                "sandbox": "read-only",
                "approvalPolicy": "never",
                "baseInstructions": include_str!("../../../../catalog/prompts/media/dictation.md"),
                "runtimeWorkspaceRoots": [scratch.to_string_lossy()],
                "environments": [],
                "disabledPluginIds": [],
                "config": {"web_search": "disabled", "features": features_json(FEATURES)},
            }),
        ),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|error| at_stage(error, "thread"))?;

    let thread_id = thread["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .ok_or_else(unavailable)?
        .to_owned();

    tokio::time::timeout(
        STARTED_LIMIT,
        client.request(
            "thread/realtime/start",
            json!({
                "threadId": thread_id,
                "outputModality": "audio",
                "version": "v3",
                "transport": {"type": "websocket"},
                "includeStartupContext": false,
                "clientManagedHandoffs": true,
                "flushTranscriptTailOnSessionEnd": false,
                "prompt": include_str!("../../../../catalog/prompts/media/dictation-realtime.md"),
                "realtimeStartInstructions": "",
                "realtimeEndInstructions": "",
            }),
        ),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|error| at_stage(error, "realtime"))?;

    tokio::time::timeout(STARTED_LIMIT, wait_started(&mut client, &thread_id))
        .await
        .map_err(|_| unavailable())?
        .map_err(|error| at_stage(error, "started"))?;

    // Ensure an even number of bytes for signed 16-bit PCM samples.
    let aligned_len = pcm16_24k.len() & !1;
    for chunk in pcm16_24k[..aligned_len].chunks(CHUNK_BYTES) {
        append_audio(&mut client, &thread_id, chunk).await?;
    }

    let silence = [0u8; CHUNK_BYTES];
    for _ in 0..SILENCE_CHUNKS {
        append_audio(&mut client, &thread_id, &silence).await?;
    }

    let mut draft = TranscriptDraft::new();
    let mut closed = false;
    while let Some(message) = client.pop_queued() {
        if is_closed(&message, &thread_id) {
            closed = true;
            continue;
        }
        let _ = draft.accept_silent(&message, &thread_id)?;
    }

    if !closed {
        loop {
            let wait = if !draft.has_any_text() {
                WAIT_FIRST_TEXT
            } else if draft.has_pending_text() {
                WAIT_PENDING_FINAL
            } else {
                WAIT_IDLE_AFTER_FINAL
            };
            match tokio::time::timeout(wait, client.next_notification()).await {
                Ok(Ok(message)) => {
                    if is_closed(&message, &thread_id) {
                        break;
                    }
                    let _ = draft.accept_silent(&message, &thread_id)?;
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => break,
            }
        }
    }

    let _ = tokio::time::timeout(
        STOP_LIMIT,
        client.request("thread/realtime/stop", json!({"threadId": thread_id})),
    )
    .await;

    while let Some(message) = client.pop_queued() {
        if !is_closed(&message, &thread_id) {
            let _ = draft.accept_silent(&message, &thread_id)?;
        }
    }

    let text = draft.final_text();
    if text.is_empty() {
        return Err(AppError::Validation(
            "No speech could be transcribed from this audio file.".into(),
        ));
    }
    Ok(text)
}

async fn append_audio(client: &mut Client, thread_id: &str, chunk: &[u8]) -> Result<()> {
    client
        .request(
            "thread/realtime/appendAudio",
            json!({
                "threadId": thread_id,
                "audio": {
                    "data": STANDARD.encode(chunk),
                    "sampleRate": 24000,
                    "numChannels": 1,
                    "samplesPerChannel": chunk.len() / 2,
                }
            }),
        )
        .await
        .map_err(|error| at_stage(error, "appendAudio"))?;
    Ok(())
}

fn is_closed(message: &serde_json::Value, thread_id: &str) -> bool {
    message["method"] == "thread/realtime/closed"
        && message["params"]["threadId"].as_str() == Some(thread_id)
}

fn unavailable() -> AppError {
    AppError::ProviderFailed(rushdino_common::provider_failure::ProviderFailure {
        kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex audio transcription could not start or continue. Reconnect OpenAI in Settings and try again.".into(),
    })
}

fn at_stage(error: AppError, stage: &str) -> AppError {
    match error {
        AppError::ProviderFailed(mut failure) => {
            failure.message.push_str(&format!(" ({stage})"));
            AppError::ProviderFailed(failure)
        }
        other => other,
    }
}
