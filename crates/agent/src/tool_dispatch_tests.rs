use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;

use rushdino_common::{
    db,
    models::{Role, ToolCall},
    rich_content::RichContentBlock,
};
use rushdino_security::taint::TaintLevel;

use super::{dispatch_tool_calls, DispatchContext};
use crate::{
    project_scope::{self, ProjectScope},
    react_loop_guard::TurnGuard,
    tool_registry::ToolRegistry,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
    tools::present_message::PresentMessageTool,
};

#[tokio::test]
async fn last_present_message_call_wins() {
    let registry = ToolRegistry::new();
    registry.register(PresentMessageTool::new());

    let outcome = dispatch_tool_calls(
        vec![
            ToolCall {
                id: "call-1".to_owned(),
                name: "message".to_owned(),
                arguments: json!({
                    "fallbackText": "First",
                    "blocks": [
                        {
                            "type": "formatted_text",
                            "text": "First",
                            "format": "plain_text"
                        }
                    ]
                }),
            },
            ToolCall {
                id: "call-2".to_owned(),
                name: "message".to_owned(),
                arguments: json!({
                    "fallbackText": "Second",
                    "blocks": [
                        {
                            "type": "formatted_text",
                            "text": "Second",
                            "format": "plain_text"
                        }
                    ]
                }),
            },
        ],
        DispatchContext {
            registry: Arc::new(registry),
            base_taint: TaintLevel::Clean,
            events: None,
            guard: &mut TurnGuard::new(0),
            trace: None,
            observer: None,
            provider: None,
        },
    )
    .await;
    let messages = outcome.messages;
    let rich_content = outcome
        .presented
        .expect("present_message should capture the last rich payload");

    assert_eq!(rich_content.fallback_text, "Second");
    assert!(!outcome.non_presentation_ran_after);
    assert_eq!(messages.len(), 2);
    assert!(messages.iter().all(|message| message.role == Role::Tool));
}

#[tokio::test]
async fn non_presentation_tool_after_send_user_is_flagged() {
    struct NoopBroker;
    #[async_trait::async_trait]
    impl crate::system_broker::SystemBroker for NoopBroker {
        async fn execute_shell(
            &self,
            _: crate::system_broker::ShellExecRequest,
        ) -> rushdino_common::Result<crate::system_broker::ShellExecResult> {
            unreachable!()
        }
        async fn request_user_input(
            &self,
            _: crate::system_broker::InputRequest,
        ) -> rushdino_common::Result<crate::system_broker::InputRequestResult> {
            unreachable!()
        }
        async fn send_user_message(
            &self,
            _: crate::system_broker::UserMessageRequest,
        ) -> rushdino_common::Result<String> {
            Ok("msg-1".to_owned())
        }
    }

    let registry = ToolRegistry::new();
    registry.register(crate::tools::send_message::SendUserTool::new(Arc::new(
        NoopBroker,
    )));
    registry.register(Scripted {
        name: "patient",
        timeout: None,
    });

    let mut ctx = desktop_context();
    ctx.turn = crate::caller::Turn::Main;
    ctx.run_id = Some("run-1".to_owned());
    let outcome = with_tool_execution_context(ctx, async {
        dispatch_tool_calls(
            vec![
                ToolCall {
                    id: "call-1".to_owned(),
                    name: "send_user".to_owned(),
                    arguments: json!({ "text": "Checking files..." }),
                },
                ToolCall {
                    id: "call-2".to_owned(),
                    name: "patient".to_owned(),
                    arguments: json!({}),
                },
            ],
            DispatchContext {
                registry: Arc::new(registry),
                base_taint: TaintLevel::Clean,
                events: None,
                guard: &mut TurnGuard::new(0),
                trace: None,
                observer: None,
                provider: None,
            },
        )
        .await
    })
    .await;

    let rich = outcome
        .presented
        .expect("send_user should capture rich content");
    assert_eq!(rich.fallback_text, "Checking files...");
    assert!(outcome.non_presentation_ran_after);
}

#[tokio::test]
async fn admitted_panel_dispatch_round_trips_through_message_storage() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO operator(singleton,operator_id) VALUES(1,'operator-1')")
        .execute(pool.as_ref())
        .await
        .unwrap();

    let registry = ToolRegistry::new();
    registry.register(PresentMessageTool::with_pool(pool));
    let mut guard = TurnGuard::new(0);
    let outcome = project_scope::within(Some(ProjectScope::Main), async {
        with_tool_execution_context(desktop_context(), async {
            dispatch_tool_calls(
                vec![ToolCall {
                    id: "panel-call".to_owned(),
                    name: "message".to_owned(),
                    arguments: json!({
                        "fallbackText": "Project summary",
                        "blocks": [{
                            "type": "openui",
                            "source": "root = Panel([Text(\"Project overview\")])",
                            "bindings": []
                        }]
                    }),
                }],
                DispatchContext {
                    registry: Arc::new(registry),
                    base_taint: TaintLevel::Clean,
                    events: None,
                    guard: &mut guard,
                    trace: None,
                    observer: None,
                    provider: None,
                },
            )
            .await
        })
        .await
    })
    .await;

    let rich = outcome
        .presented
        .expect("dispatch should use the admitted tool result");
    let RichContentBlock::Openui { panel } = &rich.blocks[0] else {
        panic!("expected the admitted OpenUI panel");
    };
    assert_eq!(
        panel.source_hash,
        rushdino_common::panel::source_hash(&panel.source)
    );
    assert!(panel.panel_id.len() > 1);

    let (payload, encoding) =
        crate::conversation_storage::encode_rich_content(&rich.fallback_text, Some(&rich)).unwrap();
    let restored = crate::conversation_storage::decode_rich_content(
        &rich.fallback_text,
        payload.as_deref(),
        encoding,
    )
    .unwrap()
    .expect("stored rich content should be restored");
    assert_eq!(restored, rich);
}

fn desktop_context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: Some("desktop".to_owned()),
        conversation_id: Some("desktop".to_owned()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

struct Scripted {
    name: &'static str,
    timeout: Option<std::time::Duration>,
}

#[async_trait::async_trait]
impl crate::tool_registry::Tool for Scripted {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "scripted"
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type": "object"})
    }
    fn timeout(&self) -> Option<std::time::Duration> {
        self.timeout
    }
    async fn execute(&self, _args: serde_json::Value) -> rushdino_common::Result<String> {
        match self.name {
            "boom" => panic!("kaboom"),
            "stuck" => {
                tokio::time::sleep(std::time::Duration::from_secs(600)).await;
                Ok("never".to_owned())
            }
            _ => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                Ok("fine".to_owned())
            }
        }
    }
}

// Failure modes: a panic unwinds through the batch and ends the turn; a hung
// call with a limit never returns; a call without a limit is cut off; the
// failure reaches the model under another call's id; calls after it never run.
#[tokio::test]
async fn panicking_and_hung_tools_become_tool_errors() {
    let registry = ToolRegistry::new();
    for (name, timeout) in [
        ("boom", None),
        ("stuck", Some(std::time::Duration::from_millis(50))),
        ("patient", None),
    ] {
        registry.register(Scripted { name, timeout });
    }
    let calls: Vec<ToolCall> = ["boom", "stuck", "patient"]
        .into_iter()
        .map(|name| ToolCall {
            id: format!("call-{name}"),
            name: name.to_owned(),
            arguments: json!({}),
        })
        .collect();

    let started = std::time::Instant::now();
    let outcome = dispatch_tool_calls(
        calls,
        DispatchContext {
            registry: Arc::new(registry),
            base_taint: TaintLevel::Clean,
            events: None,
            guard: &mut TurnGuard::new(0),
            trace: None,
            observer: None,
            provider: None,
        },
    )
    .await;
    let (messages, timing) = (outcome.messages, outcome.timing);

    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let by_id: HashMap<&str, &str> = messages
        .iter()
        .map(|message| (message.id.as_str(), message.content.as_str()))
        .collect();
    assert!(
        by_id["call-boom"]
            .starts_with("[tool_error:boom] crashed: `boom` panicked: kaboom\nNext: "),
        "{by_id:?}"
    );
    assert!(
        by_id["call-stuck"]
            .starts_with("[tool_error:stuck] timeout: `stuck` did not finish within"),
        "{by_id:?}"
    );
    assert_eq!(by_id["call-patient"], "fine");
    let errors: Vec<bool> = timing.iter().map(|record| record.is_error).collect();
    assert_eq!(errors, [true, true, false]);
}
