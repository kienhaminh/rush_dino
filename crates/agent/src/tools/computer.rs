//! The server owns the workspace. Desktop operations are explicit operator requests.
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
        space: Option<String>,
    },
}

async fn attached_space(ctx: &ToolContext) -> Result<Option<String>> {
    if !ctx.workspace_fenced {
        return Ok(None);
    }
    let missing = || AppError::Agent("The pinned Space is no longer available".into());
    let pool = ctx.run_pool.as_deref().ok_or_else(missing)?;
    let folder = ctx.workspace_override.as_deref().ok_or_else(missing)?;
    let mission = ctx.mission_id.as_deref();
    crate::mission_folders::ensure_live(mission)?;
    if crate::mission_folders::folder_for(pool, mission)
        .await?
        .as_deref()
        != Some(folder)
    {
        return Err(missing());
    }
    let id = crate::memory_scope::project_for(pool, mission)
        .await?
        .ok_or_else(missing)?;
    Ok(Some(id))
}

pub(super) async fn client_command(
    operator: Option<&SharedUserInputBroker>,
    ctx: &ToolContext,
    command: &str,
    cwd: Option<&str>,
    timeout_secs: u64,
) -> Result<String> {
    if cwd.is_some() {
        return Err(AppError::Validation(
            "Client tasks do not accept cwd".into(),
        ));
    }
    let task = match command.trim() {
        "capabilities" => ClientTask::Capabilities,
        cmd => {
            let task = cmd
                .strip_prefix("codex exec ")
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && !s.starts_with('-')
                        && s.chars().count() <= 4000
                        && !s.contains('\0')
                })
                .ok_or_else(|| {
                    AppError::Validation(
                        "Use capabilities or codex exec <plain text task> on client".into(),
                    )
                })?;
            ClientTask::Codex {
                task: task.into(),
                timeout_seconds: timeout_secs.clamp(1, 600),
                space: attached_space(ctx).await?,
            }
        }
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
    let spec = prepare_spec(serde_json::from_value(json!({
        "kind":"form", "title":"Open RushDino desktop to review this request",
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
    fn desktop() -> ToolContext {
        ToolContext {
            turn: Turn::Main,
            desktop_turn: true,
            run_id: Some("run".into()),
            session_id: Some("session".into()),
            conversation_id: Some("chat".into()),
            ..Default::default()
        }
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
        for cmd in [
            "ls",
            "codex exec --help",
            "codex exec ",
            "claude -p review",
            "opencode run review",
            "agy -p review",
        ] {
            assert!(client_command(Some(&broker), &desktop(), cmd, None, 30)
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
    async fn peer_desktop_request_is_addressed_to_its_own_chat() {
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        let peer = ToolContext {
            turn: Turn::Agent,
            actor_id: "peer".into(),
            operator_chat_id: Some("desktop-peer:peer".into()),
            ..desktop()
        };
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
    async fn only_attach_the_space_pinned_to_the_current_mission() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let folder = tempfile::tempdir().unwrap();
        crate::mission_folders::pin(&pool, "mission", folder.path())
            .await
            .unwrap();
        crate::memory_scope::set_project(&pool, "mission", Some("A"))
            .await
            .unwrap();
        let mut ctx = ToolContext {
            mission_id: Some("mission".into()),
            workspace_fenced: true,
            workspace_override: Some(folder.path().canonicalize().unwrap()),
            run_pool: Some(pool),
            ..desktop()
        };
        let capture = Arc::new(Capture::default());
        let broker: SharedUserInputBroker = capture.clone();
        client_command(Some(&broker), &ctx, "codex exec review", None, 1200)
            .await
            .unwrap();
        ctx.workspace_override = Some("/b".into());
        assert!(
            client_command(Some(&broker), &ctx, "codex exec review", None, 30)
                .await
                .is_err()
        );
        let calls = capture.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            serde_json::to_value(&calls[0]).unwrap()["computer"],
            json!({"kind":"codex","task":"review","timeout_seconds":600,"space":"A"})
        );
    }
}
