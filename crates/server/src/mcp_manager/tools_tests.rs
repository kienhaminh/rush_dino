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
    InputRequest, InputRequestKind, InputRequestResult, ToolContext, ToolRegistry, UserInputBroker,
};
use rushdino_common::{McpServerConfig, Result};
use serde_json::{json, Value};

use super::super::McpManager;

#[test]
fn reviews_parameterized_endpoints_without_exposing_private_url_parts() {
    let endpoint = super::review_target("https://example.com/private/path?ticket=fixture").unwrap();
    assert!(endpoint.contains("https://example.com"));
    assert!(
        !endpoint.contains("private")
            && !endpoint.contains("ticket")
            && !endpoint.contains("fixture")
    );
    assert_ne!(
        endpoint,
        super::review_target("https://example.com/other").unwrap()
    );
    assert!(!super::has_secret_field(
        &json!({"message":"Password reset guide for task-17","nextPageToken":"page-2"})
    ));
}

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
            "tools": [
                {"name": "send_message", "inputSchema": {"type": "object"}},
                {"name": "create_draft", "inputSchema": {"type": "object"}},
                {"name": "read_message", "inputSchema": {"type": "object"},
                 "annotations": {"readOnlyHint": true}},
                {"name": "contradictory", "inputSchema": {"type": "object"},
                 "annotations": {"readOnlyHint": true, "destructiveHint": true}}
            ],
        })),
        "tools/call" => {
            let params = body["params"].clone();
            mock.calls.lock().unwrap().push(params.clone());
            if params["name"] == "create_draft" {
                return reply(
                    json!({"resultType": "complete", "content": [{"type": "text", "text": "Drafted."}]}),
                );
            }
            if params["name"] == "read_message" {
                if params["arguments"]["fail"] == true {
                    return reply(json!({"resultType": "complete", "isError": true,
                        "content": [{"type": "text", "text": "Read failed."}]}));
                }
                return reply(
                    json!({"resultType": "complete", "content": [{"type": "text", "text": "Read."}]}),
                );
            }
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
type ApprovalHook = Option<Box<dyn FnOnce() + Send>>;

#[derive(Default)]
struct Operator {
    answers: Mutex<VecDeque<Option<Value>>>,
    asked: Mutex<Vec<InputRequest>>,
    hooks: Mutex<VecDeque<ApprovalHook>>,
}

#[async_trait]
impl UserInputBroker for Operator {
    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        self.asked.lock().unwrap().push(request);
        if let Some(Some(hook)) = self.hooks.lock().unwrap().pop_front() {
            hook();
        }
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
    let manager = McpManager::new(None, None, Some(operator.clone()), None);
    let registry = Arc::new(ToolRegistry::new());
    manager.reconcile_and_register(
        &[serde_json::from_value::<McpServerConfig>(json!({
            "name": "gmail", "url": url, "bots": ["writer"]
        }))
        .unwrap()],
        registry.clone(),
    );
    for _ in 0..100 {
        if registry.get("gmail__send_message").is_some()
            && registry.get("gmail__create_draft").is_some()
        {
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
        actor_is_main: bot == "main",
        action_request: Some(Arc::from("Send this email")),
        session_id: Some("session-1".to_owned()),
        conversation_id: Some("conversation-1".to_owned()),
        run_id: Some("run-1".to_owned()),
        ..ToolContext::default()
    }
}

#[tokio::test]
async fn connector_dispatch_records_the_calling_bot_and_skips_refused_actions() {
    use rushdino_agent::tracing::{scope, TraceContext, TraceStore};

    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("attribution.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO bots(id,slug) VALUES ('11111111-1111-4111-8111-111111111111','writer'), ('22222222-2222-4222-8222-222222222222','reader')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let accounts: Vec<(String, String)> = sqlx::query_as(
        "SELECT slug, id FROM bots WHERE slug IN ('reader', 'writer') ORDER BY slug",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    let store = TraceStore::new(pool.clone(), vec![], 2000, 32);
    let rig = rig().await;
    let read = rig.registry.get("gmail__read_message").unwrap();
    for (bot, account) in &accounts {
        let trace = TraceContext::new(store.clone(), bot, None, "test", "test", "test", None);
        trace.bind_bot_account(account, account);
        scope::within(
            Some(&trace),
            read.execute_with_context(&chat(account), json!({})),
        )
        .await
        .unwrap();
    }
    let failed = TraceContext::new(
        store.clone(),
        "writer-failed",
        None,
        "test",
        "test",
        "test",
        None,
    );
    failed.bind_bot_account(&accounts[1].1, &accounts[1].1);
    assert!(scope::within(
        Some(&failed),
        read.execute_with_context(&chat(&accounts[1].1), json!({"fail":true}))
    )
    .await
    .is_err());
    let denied = TraceContext::new(store, "denied", None, "test", "test", "test", None);
    denied.bind_bot_account(&accounts[1].1, &accounts[1].1);
    rig.answer(None);
    assert!(
        scope::within(Some(&denied), rig.send(&chat(&accounts[1].1)))
            .await
            .is_err()
    );
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT trace_id, account_id, service_key, service_identity_id FROM trace_bot_services ORDER BY trace_id",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(rows.len(), 3);
    for (bot, account) in &accounts {
        let row = rows.iter().find(|row| row.0 == *bot).unwrap();
        assert_eq!(&row.1, account);
        assert_eq!(row.2, "connector:gmail");
    }
    let reader = rows.iter().find(|row| row.0 == "reader").unwrap();
    let writer = rows.iter().find(|row| row.0 == "writer").unwrap();
    let failed = rows.iter().find(|row| row.0 == "writer-failed").unwrap();
    assert_ne!(reader.3, writer.3);
    assert_eq!(failed.3, writer.3);
}

#[tokio::test]
async fn legacy_bot_assignment_does_not_block_other_bots_from_calling() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));

    assert_eq!(rig.send(&chat("researcher")).await.unwrap(), "Sent.");
    assert_eq!(rig.calls().len(), 2);
}

#[tokio::test]
async fn an_approval_is_asked_in_chat_and_sent_back_on_the_retry() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));

    let text = rig.send(&chat("main")).await.unwrap();
    assert_eq!(text, "Sent.");

    let asked = rig.operator.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    let details = asked[0].payload.spec.description.as_deref().unwrap();
    assert!(details.contains("gmail__send_message"));
    assert!(details.contains("ann@example.com"));
    let card = &asked[1].payload.spec;
    assert_eq!(card.kind, InputRequestKind::Question);
    assert_eq!(card.title, "Allow sending this email?");
    assert!(card
        .description
        .as_deref()
        .unwrap()
        .starts_with("Send email to ann@example.com"));
    assert_eq!(asked[1].conversation_id, "conversation-1");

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
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));
    rig.send(&chat("main")).await.unwrap();
    assert_eq!(rig.operator.asked.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn a_refusal_reaches_the_bot_as_final() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "DENY_ONCE"})));
    let err = rig.send(&chat("main")).await.unwrap_err().to_string();
    assert!(err.contains("Action canceled"), "{err}");
    assert!(err.contains("do not try it another way"), "{err}");

    rig.answer(Some(json!({"approval": "allow"})));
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
    let channel = ToolContext {
        conversation_id: Some("channel-telegram-42".into()),
        ..chat("main")
    };
    let no_run = ToolContext {
        actor_id: "main".into(),
        actor_is_main: true,
        ..ToolContext::default()
    };
    for ctx in [channel, no_run] {
        assert!(rig.send(&ctx).await.is_err());
    }
    assert!(rig.operator.asked.lock().unwrap().is_empty());
    assert!(
        rig.calls()
            .iter()
            .all(|call| call.get("requestState").is_none()),
        "no retry without an answer"
    );
}

#[tokio::test]
async fn annotated_reads_are_automatic_but_opaque_calls_fail_closed() {
    let rig = rig().await;
    let read = rig.registry.get("gmail__read_message").expect("read tool");
    assert_eq!(
        read.execute_with_context(&chat("researcher"), json!({}))
            .await
            .unwrap(),
        "Read."
    );
    assert!(rig.operator.asked.lock().unwrap().is_empty());
    let contradictory = rig.registry.get("gmail__contradictory").unwrap();
    let no_request = ToolContext {
        action_request: None,
        ..chat("researcher")
    };
    assert!(contradictory
        .execute_with_context(&no_request, json!({}))
        .await
        .is_err());

    let mut no_request = chat("researcher");
    no_request.action_request = None;
    assert!(rig.send(&no_request).await.is_err());
    let outside = ToolContext {
        conversation_id: Some("channel-telegram-42".into()),
        ..chat("researcher")
    };
    assert!(rig.send(&outside).await.is_err());
    assert_eq!(rig.calls().len(), 1);
}

#[tokio::test]
async fn api_review_checks_exact_action_before_the_connector_call() {
    use rushdino_providers::{types::ProviderConfig, Provider};

    #[derive(Clone, Default)]
    struct ReviewMock {
        verdict: Arc<Mutex<String>>,
        requests: Arc<Mutex<Vec<Value>>>,
    }
    async fn review(State(mock): State<ReviewMock>, Json(body): Json<Value>) -> String {
        mock.requests.lock().unwrap().push(body);
        let verdict = mock.verdict.lock().unwrap().clone();
        let chunk = json!({"id":"review", "object":"chat.completion.chunk", "choices":[{"index":0,"delta":{"content":verdict},"finish_reason":"stop"}]});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }
    let mock = ReviewMock::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/v1/chat/completions", post(review))
        .with_state(mock.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let provider = Provider::from_config(&ProviderConfig::OpenRouter {
        model: "mock".into(),
        api_key: "test".into(),
        base_url: Some(base),
    })
    .unwrap();
    let mut ctx = chat("main");
    ctx.turn_provider = Some(Arc::new(provider));
    let rig = rig().await;

    *mock.verdict.lock().unwrap() = "DENY".into();
    assert!(rig
        .send(&ctx)
        .await
        .unwrap_err()
        .to_string()
        .contains("does not match"));
    assert!(rig.calls().is_empty());
    *mock.verdict.lock().unwrap() = "ALLOW".into();
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));
    assert_eq!(rig.send(&ctx).await.unwrap(), "Sent.");
    assert_eq!(
        rig.operator.asked.lock().unwrap().len(),
        1,
        "only the server's own question"
    );
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].get("tools").is_none());
    let payload = requests[0]["messages"].to_string();
    assert!(payload.contains("Send this email"));
    assert!(payload.contains("ann@example.com"));
}

#[tokio::test]
async fn declined_or_oversized_action_never_reaches_the_connector() {
    let rig = rig().await;
    rig.answer(Some(json!({"approval": "deny"})));
    assert!(rig.send(&chat("main")).await.is_err());
    let tool = rig.registry.get("gmail__send_message").unwrap();
    assert!(tool
        .execute_with_context(&chat("main"), json!({"body": "x".repeat(2000)}))
        .await
        .is_err());
    assert!(rig.calls().is_empty());
    assert_eq!(rig.operator.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn changing_connection_while_approval_waits_invalidates_action() {
    let rig = rig().await;
    let manager = Arc::clone(&rig._manager);
    rig.operator
        .hooks
        .lock()
        .unwrap()
        .push_back(Some(Box::new(move || manager.restart("gmail"))));
    rig.answer(Some(json!({"approval": "allow"})));
    assert!(rig.send(&chat("main")).await.is_err());
    assert!(rig.calls().is_empty());
}

#[tokio::test]
async fn changing_connection_before_answered_retry_does_not_replay() {
    let rig = rig().await;
    let manager = Arc::clone(&rig._manager);
    rig.operator.hooks.lock().unwrap().extend([
        None,
        Some(Box::new(move || manager.restart("gmail")) as Box<dyn FnOnce() + Send>),
    ]);
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));
    assert!(rig.send(&chat("main")).await.is_err());
    assert_eq!(rig.calls().len(), 1);
}

#[tokio::test]
async fn private_approval_accepts_office_delegate_without_request_and_rejects_secrets() {
    let rig = rig().await;
    let mut ctx = chat("writer");
    ctx.action_request = None;
    ctx.delegation_depth = 1;
    rig.answer(Some(json!({"approval": "allow"})));
    rig.answer(Some(json!({"approval_choice": "ALLOW_ONCE"})));
    assert_eq!(rig.send(&ctx).await.unwrap(), "Sent.");
    {
        let asked = rig.operator.asked.lock().unwrap();
        assert_eq!(
            asked[0].conversation_id,
            rushdino_common::models::DESKTOP_CONVERSATION_ID
        );
        assert_eq!(asked[0].run_id.as_deref(), Some("run-1"));
        assert_eq!(asked[0].agent_id.as_deref(), Some("writer"));
    }
    let tool = rig.registry.get("gmail__send_message").unwrap();
    assert!(tool
        .execute_with_context(&ctx, json!({"password": "abc"}))
        .await
        .is_err());
    assert_eq!(rig.operator.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn cancellation_during_approval_prevents_the_connector_call() {
    let rig = rig().await;
    let token = tokio_util::sync::CancellationToken::new();
    let cancelled = token.clone();
    rig.operator
        .hooks
        .lock()
        .unwrap()
        .push_back(Some(Box::new(move || cancelled.cancel())));
    rig.answer(Some(json!({"approval": "allow"})));
    let mut ctx = chat("main");
    ctx.cancellation_token = Some(token);
    assert!(rig.send(&ctx).await.is_err());
    assert!(rig.calls().is_empty());
}

#[tokio::test]
async fn paired_group_request_routes_both_connector_questions_to_private_desktop() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("group.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO bots(id,slug) VALUES ('11111111-1111-4111-8111-111111111111','writer')",
        "INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id) VALUES ('11111111-1111-4111-8111-111111111111',1,42)",
        "INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-1','group','active','channel-group')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group','11111111-1111-4111-8111-111111111111','member')",
        "INSERT INTO channel_messages(id,channel_id,direction,sender_user_id,text,state,bot_id,agent_message_id) VALUES ('msg','group','in','42','Send this email','routed','11111111-1111-4111-8111-111111111111','receipt')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:group','11111111-1111-4111-8111-111111111111','Send this email','processing','now')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let ctx = ToolContext {
        conversation_id: Some("channel-group".into()),
        channel_receipt_id: Some("receipt".into()),
        cancellation_token: Some(tokio_util::sync::CancellationToken::new()),
        run_pool: Some(Arc::new(pool)),
        ..chat("11111111-1111-4111-8111-111111111111")
    };
    let rig = rig().await;
    rig.answer(Some(json!({"approval":"allow"})));
    rig.answer(Some(json!({"approval_choice":"ALLOW_ONCE"})));
    assert_eq!(rig.send(&ctx).await.unwrap(), "Sent.");
    let cards = rig.operator.asked.lock().unwrap();
    assert_eq!(cards.len(), 2);
    for card in cards.iter() {
        assert_eq!(
            card.conversation_id,
            rushdino_common::models::DESKTOP_CONVERSATION_ID
        );
        assert_eq!(
            card.agent_id.as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(card.run_id, ctx.run_id);
    }
}

#[tokio::test]
async fn connector_writes_go_through_the_grounding_check_and_reads_do_not() {
    let rig = rig().await;
    let ctx = chat("writer");
    let args = json!({"to": "ann@example.com", "body": "See https://example.com/q4"});
    let send = rig.registry.get("gmail__send_message").unwrap();
    let outbound = send.outbound_text(&ctx, &args).expect("a write sends");
    assert!(outbound.contains("ann@example.com") && outbound.contains("https://example.com/q4"));
    let read = rig.registry.get("gmail__read_message").unwrap();
    assert_eq!(read.outbound_text(&ctx, &args), None);
}

#[tokio::test]
async fn a_yes_in_this_chat_skips_the_question_there_but_never_for_a_send() {
    let rig = rig().await;
    let draft = |ctx: ToolContext| {
        let tool = rig.registry.get("gmail__create_draft").expect("tool");
        async move {
            tool.execute_with_context(&ctx, json!({"subject": "Weekly notes"}))
                .await
        }
    };
    let approvals = || {
        rig.operator
            .asked
            .lock()
            .unwrap()
            .iter()
            .filter_map(|asked| asked.approval.clone())
            .collect::<Vec<_>>()
    };

    rig.answer(Some(json!({"approval": "chat"})));
    assert_eq!(draft(chat("writer")).await.unwrap(), "Drafted.");
    let card = approvals().remove(0);
    assert_eq!(card.allow_label, "Allow once");
    let wider: Vec<_> = card.wider.iter().map(|c| c.value.as_str()).collect();
    assert_eq!(wider, ["chat", "always"]);
    assert!(card.scope_note.unwrap().contains("reviewer still checks"));
    let options: Vec<String> = rig.operator.asked.lock().unwrap()[0].payload.spec.fields[0]
        .options
        .iter()
        .map(|o| o.value.clone())
        .collect();
    assert_eq!(options, ["allow", "chat", "always", "deny"]);

    // The same bot in the same chat is not asked again.
    assert_eq!(draft(chat("writer")).await.unwrap(), "Drafted.");
    assert_eq!(approvals().len(), 1);

    // Another chat, or another bot, is asked.
    let mut elsewhere = chat("writer");
    elsewhere.conversation_id = Some("conversation-2".to_owned());
    rig.answer(Some(json!({"approval": "deny"})));
    assert!(draft(elsewhere).await.is_err());
    rig.answer(Some(json!({"approval": "allow"})));
    assert_eq!(draft(chat("main")).await.unwrap(), "Drafted.");
    assert_eq!(approvals().len(), 3);

    // "Always" without a database still allows this one call.
    rig.answer(Some(json!({"approval": "always"})));
    let mut third = chat("writer");
    third.conversation_id = Some("conversation-3".to_owned());
    assert_eq!(draft(third).await.unwrap(), "Drafted.");

    // A send is asked every time, offers no wider yes, and refuses one.
    rig.answer(Some(json!({"approval": "chat"})));
    assert!(rig.send(&chat("writer")).await.is_err());
    let send_card = approvals().pop().unwrap();
    assert!(send_card.wider.is_empty());
    assert!(send_card.scope_note.unwrap().contains("asked every time"));
    assert!(!rig
        .calls()
        .iter()
        .any(|call| call["name"] == "send_message"));
}
