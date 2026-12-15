use std::{path::Path, time::Duration};

use rushdino_common::{AppError, Result};
use serde_json::json;
use tokio::sync::mpsc;

use super::protocol::{next_answer, Client, TranscriptDraft};
use super::{DictationCommand, DictationEvent};
use crate::codex_app_server::{
    codex_features, features_json, launch, AppServer, Features, HandshakeStage, Launch,
};
use crate::codex_oauth::CodexOAuthAuth;

const BOOTSTRAP_LIMIT: Duration = Duration::from_secs(20);
const SESSION_LIMIT: Duration = Duration::from_secs(300);
const FINISH_DRAIN: Duration = Duration::from_secs(8);
const STOP_LIMIT: Duration = Duration::from_secs(2);
const FEATURES: &Features = &codex_features(true, false);

pub(super) async fn run(
    binary: &Path,
    auth: CodexOAuthAuth,
    sdp: String,
    events: mpsc::Sender<DictationEvent>,
    commands: mpsc::Receiver<DictationCommand>,
) -> Result<()> {
    if auth.access_token.is_empty() || auth.account_id.is_empty() {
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
            scratch_prefix: "rushdino-codex-dictation-",
            features: FEATURES,
            unavailable,
            #[cfg(feature = "test-support")]
            scratch_in: None,
        },
    )
    .await?;
    let result = tokio::time::timeout(SESSION_LIMIT, async {
        let (client, thread_id) = tokio::time::timeout(
            BOOTSTRAP_LIMIT,
            bootstrap(stdin, stdout, &auth, &sdp, &events, &scratch),
        )
        .await
        .map_err(|_| unavailable())??;
        session(client, thread_id, events.clone(), commands).await
    })
    .await
    .unwrap_or_else(|_| Err(unavailable()));
    process.stop().await;
    match result? {
        SessionEnd::Finished => events
            .send(DictationEvent::Finished)
            .await
            .map_err(|_| unavailable()),
        SessionEnd::Cancelled => Ok(()),
    }
}

async fn bootstrap(
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    auth: &CodexOAuthAuth,
    sdp: &str,
    events: &mpsc::Sender<DictationEvent>,
    scratch: &Path,
) -> Result<(Client, String)> {
    let mut client = Client::new(stdin, stdout);
    client
        .handshake("rushdino-dictation", auth)
        .await
        .map_err(|(stage, error)| match stage {
            HandshakeStage::Initialize => at_stage(error, "initialize"),
            HandshakeStage::Initialized => error,
            HandshakeStage::Login => at_stage(error, "login"),
        })?;
    let thread = client
        .request(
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
        )
        .await
        .map_err(|error| at_stage(error, "thread"))?;
    let thread_id = thread["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .ok_or_else(unavailable)?
        .to_owned();
    client
        .request(
            "thread/realtime/start",
            json!({
                "threadId": thread_id,
                "outputModality": "audio",
                "version": "v3",
                "transport": {"type": "webrtc", "sdp": sdp},
                "includeStartupContext": false,
                "clientManagedHandoffs": true,
                "flushTranscriptTailOnSessionEnd": false,
                "prompt": include_str!("../../../../catalog/prompts/media/dictation-realtime.md"),
                "realtimeStartInstructions": "",
                "realtimeEndInstructions": "",
            }),
        )
        .await
        .map_err(|error| at_stage(error, "realtime"))?;
    let answer = next_answer(&mut client, &thread_id)
        .await
        .map_err(|error| at_stage(error, "sdp"))?;
    events
        .send(DictationEvent::Answer { sdp: answer })
        .await
        .map_err(|_| unavailable())?;
    Ok((client, thread_id))
}

async fn session(
    mut client: Client,
    thread_id: String,
    events: mpsc::Sender<DictationEvent>,
    mut commands: mpsc::Receiver<DictationCommand>,
) -> Result<SessionEnd> {
    let mut draft = TranscriptDraft::new();
    loop {
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some(DictationCommand::Cancel) | None => return Ok(SessionEnd::Cancelled),
                Some(DictationCommand::Finish) => break,
            },
            notification = client.next_notification() => {
                let notification = notification?;
                draft.accept(&notification, &thread_id, &events).await?;
            }
        }
    }
    let drain = tokio::time::timeout(FINISH_DRAIN, async {
        loop {
            tokio::select! {
                biased;
                command = commands.recv() => match command {
                    Some(DictationCommand::Cancel) | None => return Ok(false),
                    Some(DictationCommand::Finish) => {},
                },
                notification = client.next_notification() => {
                    let notification = notification?;
                    draft.accept(&notification, &thread_id, &events).await?;
                }
            }
        }
    })
    .await;
    if matches!(drain, Ok(Ok(false))) {
        return Ok(SessionEnd::Cancelled);
    }
    if let Ok(Err(error)) = drain {
        return Err(error);
    }
    tokio::time::timeout(
        STOP_LIMIT,
        client.request("thread/realtime/stop", json!({"threadId": thread_id})),
    )
    .await
    .map_err(|_| unavailable())??;
    while let Some(notification) = client.pop_queued() {
        draft.accept(&notification, &thread_id, &events).await?;
    }
    if draft.has_pending_text() {
        return Err(super::unavailable(
            "Dictation could not finish the last phrase. Your draft is ready to review.",
        ));
    }
    Ok(SessionEnd::Finished)
}

#[derive(Clone, Copy)]
enum SessionEnd {
    Finished,
    Cancelled,
}

fn unavailable() -> AppError {
    AppError::ProviderFailed(rushdino_common::provider_failure::ProviderFailure {
        kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex dictation could not start or continue. Reconnect OpenAI in Settings and try again.".into(),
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
