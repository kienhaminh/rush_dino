//! An MCP tool whose server asks for the operator's approval, as Gmail does before a send:
//! the question becomes a card, the answer goes back on the retry, and turns that cannot ask
//! are refused without a retry.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{extract::State, response::IntoResponse, routing::post, Json, Router};
use rushdino_agent::{
    caller::Turn, InputRequest, InputRequestKind, InputRequestResult, ToolContext, ToolRegistry,
    UserInputBroker,
};
use rushdino_common::{McpServerConfig, Result};
use serde_json::{json, Value};

use super::super::McpManager;

/// Gmail-like: `send_message` asks for approval until the retry carries an answer.
#[derive(Clone, Default)]
struct Mail {
    /// The `params` of every `tools/call`.
    calls: Arc<Mutex<Vec<Value>>>,
}

async fn mail_post(State(mock): State<Mail>, Json(body): Json<Value>) -> impl IntoResponse {
    let id = body["id"].clone();
    let reply = |result: Value| Json(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    match body["method"].as_str().unwrap_or_default() {
        "server/discover" => reply(json!({
            "resultType": "complete", "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {}}, "ttlMs": 60000,
        })),
        "tools/list" => reply(json!({
            "resultType": "complete",
            "tools": [{"name": "send_message", "inputSchema": {"type": "object"}}],
        })),
        "tools/call" => {
            let params = body["params"].clone();
            mock.calls.lock().unwrap().push(params.clone());
            let choice = params
                .pointer("/inputResponses/approval_choice/content/approval_choice")
                .and_then(Value::as_str);
            match (params.get("requestState").and_then(Value::as_str), choice) {
                (Some("state-1"), Some("ALLOW_ONCE")) => reply(json!({
                    "resultType": "complete", "content": [{"type": "text", "text": "Sent."}],
                })),
                (Some("state-1"), _) => reply(json!({
                    "resultType": "complete", "isError": true,
                    "content": [{"type": "text", "text": "Action canceled. The user denied it."}],
                })),
                _ => reply(json!({
                    "resultType": "input_required",
                    "inputRequests": {"approval_choice": {
                        "method": "elicitation/create",
                        "params": {
                            "mode": "form",
                            "message": "**Send email** to ann@example.com",
                            "requestedSchema": {"type": "object", "properties": {
                                "approval_choice": {
                                    "type": "string", "title": "Allow sending this email?",
                                    "enum": ["ALLOW_ONCE", "DENY_ONCE"],
                                    "enumNames": ["Allow once", "Deny"],
                                },
                            }, "required": ["approval_choice"]},
                        },
                    }},
                    "requestState": "state-1",
                })),
            }
        }
        _ => reply(json!({})),
    }
}

/// Answers each card with the next scripted values (`None`: dismissed) and keeps the cards.
#[derive(Default)]
struct Operator {
    answers: Mutex<VecDeque<Option<Value>>>,
    asked: Mutex<Vec<InputRequest>>,
}

#[async_trait]
impl UserInputBroker for Operator {
    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        self.asked.lock().unwrap().push(request);
        Ok(match self.answers.lock().unwrap().pop_front().flatten() {
            Some(values) => InputRequestResult::submitted(values),
            None => InputRequestResult::cancelled(),
        })
    }
}

struct Rig {
    mail: Mail,
    operator: Arc<Operator>,
    registry: Arc<ToolRegistry>,
    _manager: Arc<McpManager>,
}

async fn rig() -> Rig {
    let mail = Mail::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/mcp", post(mail_post))
        .with_state(mail.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let operator = Arc::new(Operator::default());
    let manager = McpManager::new(None, None, Some(operator.clone()));
    let registry = Arc::new(ToolRegistry::new());
    manager.reconcile_and_register(
        &[McpServerConfig {
            name: "gmail".into(),
            url,
            ..Default::default()
        }],
        registry.clone(),
    );
    for _ in 0..100 {
        if registry.get("gmail__send_message").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Rig {
        mail,
        operator,
        registry,
        _manager: manager,
    }
}

impl Rig {
    async fn send(&self, ctx: &ToolContext) -> Result<String> {
        let tool = self.registry.get("gmail__send_message").expect("tool");
        tool.execute_with_context(ctx, json!({"to": "ann@example.com"}))
            .await
    }

    fn answer(&self, answer: Option<Value>) {
        self.operator.answers.lock().unwrap().push_back(answer);
    }

    fn calls(&self) -> Vec<Value> {
        self.mail.calls.lock().unwrap().clone()
    }
}

fn chat(bot: &str) -> ToolContext {
    ToolContext {
        actor_id: bot.to_owned(),
        session_id: Some("session-1".to_owned()),
        conversation_id: Some("conversation-1".to_owned()),
        run_id: Some("run-1".to_owned()),
        ..ToolContext::default()
    }
}

#[tokio::test]
async fn an_approval_is_asked_in_chat_and_sent_back_on_the_retry() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));

    let text = rig.send(&chat("main")).await.unwrap();
    assert_eq!(text, "Sent.");

    let asked = rig.operator.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    let card = &asked[0].payload.spec;
    assert_eq!(card.kind, InputRequestKind::Question);
    assert_eq!(card.title, "Allow sending this email?");
    assert!(card
        .description
        .as_deref()
        .unwrap()
        .starts_with("Send email to ann@example.com"));
    assert_eq!(asked[0].conversation_id, "conversation-1");

    let calls = rig.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0]["_meta"]["io.modelcontextprotocol/clientCapabilities"],
        json!({"elicitation": {"form": {}}}),
        "form questions are declared"
    );
    assert!(calls[0].get("requestState").is_none());
    assert_eq!(calls[1]["requestState"], "state-1");
    assert_eq!(calls[1]["arguments"], calls[0]["arguments"]);
    assert_eq!(
        calls[1]["inputResponses"],
        json!({"approval_choice": {"action": "accept",
                                   "content": {"approval_choice": "ALLOW_ONCE"}}})
    );

    // Nothing is kept: the next send asks again.
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));
    rig.send(&chat("main")).await.unwrap();
    assert_eq!(rig.operator.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_refusal_reaches_the_bot_as_final() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval_choice": "DENY_ONCE"})));
    let err = rig.send(&chat("main")).await.unwrap_err().to_string();
    assert!(err.contains("Action canceled"), "{err}");
    assert!(err.contains("do not try it another way"), "{err}");

    rig.answer(None);
    let err = rig.send(&chat("main")).await.unwrap_err().to_string();
    assert!(err.contains("do not try it another way"), "{err}");
    assert_eq!(
        rig.calls().last().unwrap()["inputResponses"]["approval_choice"],
        json!({"action": "cancel"})
    );
}

#[tokio::test]
async fn turns_that_cannot_ask_are_refused_without_a_retry() {
    let rig = rig().await;
    let background = ToolContext {
        turn: Turn::Background,
        ..chat("main")
    };
    let channel = ToolContext {
        conversation_id: Some("channel-telegram-42".into()),
        ..chat("main")
    };
    let no_chat = ToolContext {
        actor_id: "main".into(),
        ..ToolContext::default()
    };
    for ctx in [background, channel, no_chat] {
        let err = rig.send(&ctx).await.unwrap_err().to_string();
        assert!(
            err.contains("needs the operator's answer before send_message runs"),
            "{err}"
        );
    }
    assert!(rig.operator.asked.lock().unwrap().is_empty());
    assert!(
        rig.calls()
            .iter()
            .all(|call| call.get("requestState").is_none()),
        "no retry without an answer"
    );
}
