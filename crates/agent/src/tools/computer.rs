//! The server owns the workspace. Desktop operations are explicit operator requests.
use super::cli_intent::{cli_intent, CliIntent};
use crate::{
    caller::Turn,
    system_broker::{InputRequestStatus, SharedUserInputBroker},
    tool_contract::ToolContext,
    user_input::{input_request_for, prepare_spec},
};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComputerTarget {
    #[default]
    Server,
    Client,
}

pub(crate) fn is_client(args: &Value) -> bool {
    args.get("target").and_then(Value::as_str) == Some("client")
}

pub(super) fn client_search_path(path: Option<String>) -> Result<String> {
    path.filter(|p| !p.trim().is_empty()).ok_or_else(|| {
        AppError::Validation("Client searches require an explicit path (absolute or ~/).".into())
    })
}

/// Client filesystem operations are available to Main and delegated teammates
/// on operator turns, but never from external channels.
pub(super) fn ensure_client_fs_allowed(ctx: &ToolContext) -> Result<()> {
    if ctx.channel_receipt_id.is_some() || ctx.channel_group || ctx.telegram_card_dm_id.is_some() {
        return Err(AppError::Agent(
            "Client file tools are unavailable from external channels".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientTask {
    Capabilities,
    Read {
        path: String,
        offset: u64,
        limit: u64,
    },
    Codex {
        task: String,
        timeout_seconds: u64,
    },
}

pub(super) async fn client_command(
    operator: Option<&SharedUserInputBroker>,
    ctx: &ToolContext,
    command: &str,
    cwd: Option<&str>,
    timeout_secs: u64,
) -> Result<String> {
    if ctx.workspace_fenced || crate::mission_folders::desktop_mission(ctx.mission_id.as_deref()) {
        return Err(AppError::Validation(
            "Desktop CLI is unavailable in artifact chats".into(),
        ));
    }
    if cwd.is_some() {
        return Err(AppError::Validation(
            "Client tasks do not accept cwd".into(),
        ));
    }
    let denied = || {
        AppError::Validation(
            "This desktop message must explicitly request the matching Codex CLI action".into(),
        )
    };
    // A failed output screen clears action_request. Main's prompt may include
    // generated file context, and only the latest delivered steer may authorize a call.
    ctx.action_request.as_ref().ok_or_else(denied)?;
    let chat = match ctx.turn {
        Turn::Main => ctx.conversation_id.as_deref(),
        Turn::Agent => ctx.operator_chat_id.as_deref(),
        _ => None,
    };
    let source = ctx
        .operator_messages
        .read()
        .map_err(|_| denied())?
        .last()
        .filter(|message| Some(message.conversation_id.as_str()) == chat)
        .ok_or_else(denied)?
        .text
        .clone();
    rushdino_security::validation::screen_agent_output(
        source.as_bytes(),
        ctx.desktop_cli_redactor.as_deref(),
    )
    .map_err(|_| denied())?;
    let valid_task = |s: &str| {
        !s.is_empty() && !s.starts_with('-') && s.chars().count() <= 4000 && !s.contains('\0')
    };
    let task = match (command.trim(), cli_intent(&source)) {
        ("capabilities", Some(CliIntent::Check)) => ClientTask::Capabilities,
        (cmd, Some(CliIntent::Run(task)))
            if cmd
                .strip_prefix("codex exec ")
                .map(str::trim)
                .is_some_and(valid_task) =>
        {
            ClientTask::Codex {
                task: task.into(),
                timeout_seconds: timeout_secs.clamp(1, 600),
            }
        }
        _ => return Err(denied()),
    };
    request(operator, ctx, task).await
}

pub(super) async fn client_read(
    operator: Option<&SharedUserInputBroker>,
    ctx: &ToolContext,
    path: String,
    offset: u64,
    limit: u64,
) -> Result<String> {
    if path.trim().is_empty()
        || path.len() > 1024
        || path.chars().any(char::is_control)
        || limit == 0
    {
        return Err(AppError::Validation(
            "Choose a valid file name and positive line limit".into(),
        ));
    }
    request(
        operator,
        ctx,
        ClientTask::Read {
            path,
            offset,
            limit,
        },
    )
    .await
}

async fn request(
    operator: Option<&SharedUserInputBroker>,
    ctx: &ToolContext,
    task: ClientTask,
) -> Result<String> {
    if !ctx.desktop_turn
        || !matches!(ctx.turn, Turn::Main | Turn::Agent)
        || ctx.root_chat.is_some()
        || ctx.delegation_depth != 0
        || ctx.channel_receipt_id.is_some()
        || ctx.channel_group
        || ctx.telegram_card_dm_id.is_some()
    {
        return Err(AppError::Agent(
            "Client tools require a direct desktop chat".into(),
        ));
    }
    let broker = operator.ok_or_else(|| AppError::Agent("Desktop requests unavailable".into()))?;
    let title = match task {
        ClientTask::Read { .. } => "Open RushDino desktop to review this request",
        ClientTask::Capabilities | ClientTask::Codex { .. } => "Waiting for desktop Codex",
    };
    let spec = prepare_spec(serde_json::from_value(json!({
        "kind":"form", "title":title,
        "fields":[{"name":"output","label":"Desktop result","type":"textarea","required":true,"max_length":4096}]
    })).map_err(|e|AppError::Agent(e.to_string()))?)?;
    let mut req = input_request_for(ctx, spec)?;
    if ctx.turn == Turn::Agent {
        let home = crate::operator_chat::home_id(&ctx.actor_id);
        if ctx.operator_chat_id.as_deref() != Some(home.as_str()) {
            return Err(AppError::Agent(
                "Client tools require a direct desktop chat".into(),
            ));
        }
    }
    if !matches!(task, ClientTask::Read { .. }) && ctx.desktop_cli_closed.set(()).is_err() {
        return Err(AppError::Agent(
            "Desktop CLI unavailable for the rest of this turn".into(),
        ));
    }
    req.computer = Some(task);
    let answer = crate::mission_folders::until_retired(
        ctx.mission_id.as_deref().filter(|_| ctx.workspace_fenced),
        broker.request_user_input(req),
    )
    .await?;
    if answer.status != InputRequestStatus::Submitted {
        return Err(AppError::Agent(
            "Desktop request declined or expired".into(),
        ));
    }
    answer
        .values
        .as_ref()
        .and_then(|v| v.get("output"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AppError::Agent("Missing desktop result".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_broker::{InputRequest, InputRequestResult, UserInputBroker};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Capture(Mutex<Vec<InputRequest>>);
    #[async_trait::async_trait]
    impl UserInputBroker for Capture {
        async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
            self.0.lock().unwrap().push(request);
            Ok(InputRequestResult::submitted(json!({"output":"review"})))
        }
    }
    fn steer(ctx: &ToolContext, message: &str) {
        ctx.operator_messages
            .write()
            .unwrap()
            .push(crate::runtime_context::OperatorMessage {
                id: "id".into(),
                text: message.into(),
                conversation_id: "chat".into(),
                said_at: chrono::Utc::now(),
            });
    }
    fn desktop() -> ToolContext {
        let ctx = ToolContext {
            turn: Turn::Main,
            desktop_turn: true,
            action_request: Some("Check Codex CLI".into()),
            run_id: Some("run".into()),
            session_id: Some("session".into()),
            conversation_id: Some("chat".into()),
            ..Default::default()
        };
        steer(&ctx, "Check Codex CLI");
        ctx
    }
    #[tokio::test]
    async fn client_requests_are_explicit_and_only_for_interactive_desktop() {
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        for ctx in [
            ToolContext {
                channel_group: true,
                ..desktop()
            },
            ToolContext {
                turn: Turn::Background,
                ..desktop()
            },
            ToolContext {
                desktop_turn: false,
                ..desktop()
            },
            ToolContext {
                delegation_depth: 1,
                ..desktop()
            },
            ToolContext {
                turn: Turn::Agent,
                actor_id: "peer".into(),
                operator_chat_id: Some("telegram-dm:peer:1:2".into()),
                ..desktop()
            },
        ] {
            assert!(
                client_command(Some(&broker), &ctx, "capabilities", None, 30)
                    .await
                    .is_err()
            );
            assert!(client_read(Some(&broker), &ctx, "notes".into(), 0, 20)
                .await
                .is_err());
        }
        let run = desktop();
        steer(&run, "Dùng Codex CLI để review");
        for cmd in [
            "capabilities",
            "ls",
            "codex exec --help",
            "codex exec ",
            "claude -p review",
            "opencode run review",
            "agy -p review",
        ] {
            assert!(client_command(Some(&broker), &run, cmd, None, 30)
                .await
                .is_err());
        }
        assert!(capture.0.lock().unwrap().is_empty());
        assert_eq!(
            client_read(Some(&broker), &desktop(), "notes".into(), 2, 10)
                .await
                .unwrap(),
            "review"
        );
        let calls = capture.0.lock().unwrap();
        assert_eq!(
            serde_json::to_value(&calls[0]).unwrap()["computer"],
            json!({"kind":"read","path":"notes","offset":2,"limit":10})
        );
    }

    #[tokio::test]
    async fn desktop_cli_dispatches_only_the_requested_action_once_across_clones() {
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        let command = "codex exec model supplied content";
        assert!(client_command(Some(&broker), &desktop(), command, None, 30)
            .await
            .is_err());
        for ctx in [
            ToolContext {
                action_request: None,
                ..desktop()
            },
            ToolContext {
                conversation_id: Some("other".into()),
                ..desktop()
            },
            ToolContext {
                workspace_fenced: true,
                operator_messages: Default::default(),
                ..desktop()
            },
        ] {
            assert!(client_command(Some(&broker), &ctx, command, None, 30)
                .await
                .is_err());
            assert!(
                client_command(Some(&broker), &ctx, "capabilities", None, 30)
                    .await
                    .is_err()
            );
        }
        let ctx = ToolContext {
            desktop_cli_redactor: Some(Arc::new(rushdino_security::SecretRedactor::new(vec![
                "private-test-marker".into(),
            ]))),
            ..desktop()
        };
        steer(&ctx, "Dùng Codex CLI để review private-test-marker");
        assert!(client_command(Some(&broker), &ctx, command, None, 30)
            .await
            .is_err());
        steer(&ctx, "Dùng Codex CLI để review");
        steer(&ctx, "review");
        assert!(client_command(Some(&broker), &ctx, command, None, 30)
            .await
            .is_err());
        steer(&ctx, "Dùng Codex CLI để review");
        let other = ctx.clone();
        let (a, b) = tokio::join!(
            client_command(Some(&broker), &ctx, command, None, 30),
            client_command(Some(&broker), &other, command, None, 30),
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let calls = capture.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].computer,
            Some(ClientTask::Codex {
                task: "review".into(),
                timeout_seconds: 30,
            })
        );
    }

    #[tokio::test]
    async fn peer_desktop_request_is_addressed_to_its_own_chat() {
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        let peer = ToolContext {
            turn: Turn::Agent,
            actor_id: "peer".into(),
            operator_chat_id: Some("desktop-peer:peer".into()),
            ..desktop()
        };
        peer.operator_messages.write().unwrap()[0].conversation_id = "desktop-peer:peer".into();
        let spec = prepare_spec(
            serde_json::from_value(json!({
                "kind":"form", "title":"Question",
                "fields":[{"name":"answer","label":"Answer","type":"text","required":true}]
            }))
            .unwrap(),
        )
        .unwrap();
        let question = input_request_for(&peer, spec).unwrap();
        assert_eq!(question.conversation_id, "desktop-peer:peer");
        assert_eq!(question.agent_id.as_deref(), Some("peer"));
        assert_eq!(
            client_command(Some(&broker), &peer, "capabilities", None, 30)
                .await
                .unwrap(),
            "review"
        );
        assert_eq!(
            client_read(Some(&broker), &peer, "notes".into(), 0, 20)
                .await
                .unwrap(),
            "review"
        );
        let calls = capture.0.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for call in calls.iter() {
            assert_eq!(call.conversation_id, "desktop-peer:peer");
            assert_eq!(call.session_id, "desktop-peer:peer");
            assert_eq!(call.agent_id.as_deref(), Some("peer"));
        }
    }

    #[tokio::test]
    async fn space_chat_cannot_launch_cli_even_with_explicit_intent() {
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        let ctx = ToolContext {
            mission_id: Some("space-file-example".into()),
            ..desktop()
        };
        steer(&ctx, "Dùng Codex CLI để review");
        assert!(
            client_command(Some(&broker), &ctx, "codex exec review", None, 30)
                .await
                .is_err()
        );
        assert!(capture.0.lock().unwrap().is_empty());
    }
}
