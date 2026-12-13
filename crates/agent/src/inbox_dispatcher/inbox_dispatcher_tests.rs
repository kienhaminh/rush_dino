use std::{fs, sync::Arc};

use rushdino_providers::{CompletionsProvider, Provider};
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    agent_task_memory::AgentTaskMemory,
    conversation::ConversationManager,
    engine::AgentConfig,
    tool_registry::{SessionToolContext, ToolRegistry},
};

use super::InboxDispatcher;

async fn turn_ctx(
    pool: &Arc<SqlitePool>,
    dir: &std::path::Path,
    provider: Arc<Provider>,
    registry: std::sync::Weak<ToolRegistry>,
    session_ctx: std::sync::Weak<SessionToolContext>,
) -> crate::engine::turn_runner::AgentTurnCtx {
    let agent_manager = Arc::new(AgentManager::with_pool(pool.clone(), dir.to_owned()));
    agent_manager.hydrate().await.unwrap();
    crate::engine::turn_runner::AgentTurnCtx {
        agent_manager,
        conversation: Arc::new(ConversationManager::new(pool.clone())),
        provider,
        registry,
        session_ctx,
        config: AgentConfig::default(),
        spans: crate::tracing::SpanOpener::new(
            crate::tracing::TraceStore::disabled(pool.clone()),
            Default::default(),
        ),
    }
}

async fn spawn_sse_provider(response_text: &str) -> Arc<Provider> {
    let sse_body = format!(
        concat!(
            "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{}\"}},\"finish_reason\":null}}]}}\n\n",
            "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
            "data: [DONE]\n\n"
        ),
        response_text
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = stream.read(&mut buf).await;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });

    Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )))
}

async fn make_pool() -> Arc<SqlitePool> {
    Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

async fn seed_agent(
    pool: &Arc<SqlitePool>,
    dir: &std::path::Path,
    name: &str,
    inbox_enabled: bool,
) -> String {
    let manager = AgentManager::with_pool(pool.clone(), dir.to_owned());
    manager
        .save_bot(&crate::agent_manager::AgentTemplate {
            id: name.to_owned(),
            slug: name.to_owned(),
            is_main: false,
            display_name: None,
            description: "test agent".to_owned(),
            system_prompt: format!("You are {name}. Reply briefly."),
            rules: None,
            icon: None,
            tools: Some("read, write".to_owned()),
            skills: None,
            color: None,
            avatar: None,
            profile_id: None,
            model: None,
            model_tier: None,
            effort: None,
            inbox_enabled,
            claim_tags: None,
            temperament: None,
        })
        .await
        .unwrap();
    manager.resolve(name).unwrap()
}

#[tokio::test]
async fn poll_once_processes_pending_writer_message_and_creates_reply() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send(
            &main,
            &writer_id,
            "Reply with 'da nhan'.",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("da nhan").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    dispatcher.poll_once().await.unwrap();

    let source = store.get(&original.id).await.unwrap().unwrap();
    assert_eq!(source.state, AgentMessageState::Processed);

    let all = store.list_all(10).await.unwrap();
    let reply = all
        .iter()
        .find(|message| message.reply_to_message_id.as_deref() == Some(original.id.as_str()))
        .expect("reply row should exist");
    assert_eq!(reply.from_agent, writer_id);
    assert_eq!(reply.to_agent, main);
    assert_eq!(reply.content, "da nhan");
    assert_eq!(reply.state, AgentMessageState::Processed);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn poll_once_marks_failures_without_duplicate_reply() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-dispatcher-fail-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send(
            &main,
            &writer_id,
            "Reply to this.",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            Arc::new(Provider::OpenRouter(CompletionsProvider::new(
                "http://127.0.0.1:0".to_owned(),
                "mock-model".to_owned(),
                Some("fixture-key".to_owned()),
                Some("openrouter".to_owned()),
            ))),
            std::sync::Weak::new(),
            std::sync::Weak::new(),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    dispatcher.poll_once().await.unwrap();

    let source = store.get(&original.id).await.unwrap().unwrap();
    assert_eq!(source.state, AgentMessageState::Failed);
    assert!(source.failure_reason.is_some());

    let replies: Vec<_> = store
        .list_all(10)
        .await
        .unwrap()
        .into_iter()
        .filter(|message| message.reply_to_message_id.as_deref() == Some(original.id.as_str()))
        .collect();
    assert!(
        replies.is_empty(),
        "failed processing should not emit a reply row"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn poll_once_queues_blocker_message_to_main_when_teammate_fails() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-dispatcher-blocker-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: main.clone(),
            to: writer_id.clone(),
            content: "Check repo metrics and summarize.".to_owned(),
            state: AgentMessageState::Pending,
            root_chat_conversation_id: Some("desktop".to_owned()),
            root_run_id: Some("root-run-1".to_owned()),
            mission_id: Some("mission-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();

    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            Arc::new(Provider::OpenRouter(CompletionsProvider::new(
                "http://127.0.0.1:0".to_owned(),
                "mock-model".to_owned(),
                Some("fixture-key".to_owned()),
                Some("openrouter".to_owned()),
            ))),
            std::sync::Weak::new(),
            std::sync::Weak::new(),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    dispatcher.poll_once().await.unwrap();

    let source = store.get(&original.id).await.unwrap().unwrap();
    assert_eq!(source.state, AgentMessageState::Failed);

    let all = store.list_all(10).await.unwrap();
    let blocker = all
        .iter()
        .find(|message| {
            message.from_agent == writer_id && message.to_agent == main && message.kind == "blocker"
        })
        .expect("blocker message should be queued in main inbox");
    assert_eq!(
        blocker.root_chat_conversation_id.as_deref(),
        Some("desktop")
    );
    assert_eq!(blocker.mission_id.as_deref(), Some("mission-1"));
    assert!(blocker.content.contains(&writer_id));

    let _ = fs::remove_dir_all(&temp_dir);
}

fn failing_provider() -> Arc<Provider> {
    Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:0".to_owned(),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )))
}

/// `lead` gives `writer` a task that fails (no tool registry); returns the blockers queued.
async fn fail_task_given_by_lead(
    lead_inbox: bool,
) -> (
    Vec<crate::agent_message_store::AgentMessage>,
    crate::agent_message_store::AgentMessage,
    String,
) {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!(
        "inbox-dispatcher-assigner-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;
    let lead_id = seed_agent(&pool, &temp_dir, "lead", lead_inbox).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: lead_id.clone(),
            to: writer_id.clone(),
            content: "Draft the release notes.".to_owned(),
            state: AgentMessageState::Pending,
            root_chat_conversation_id: Some("desktop".to_owned()),
            mission_id: Some("mission-1".to_owned()),
            hop_count: Some(1),
            ..Default::default()
        })
        .await
        .unwrap();
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            failing_provider(),
            std::sync::Weak::new(),
            std::sync::Weak::new(),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    dispatcher.poll_once().await.unwrap();

    let blockers = store
        .list_all(20)
        .await
        .unwrap()
        .into_iter()
        .filter(|message| message.kind == "blocker")
        .collect();
    let _ = fs::remove_dir_all(&temp_dir);
    (blockers, original, main)
}

#[tokio::test]
async fn a_failed_task_is_reported_to_the_bot_that_gave_it() {
    let (blockers, original, _) = fail_task_given_by_lead(true).await;

    assert_eq!(blockers.len(), 1, "{blockers:?}");
    let blocker = &blockers[0];
    assert_eq!(blocker.from_agent, original.to_agent);
    assert_eq!(blocker.to_agent, original.from_agent);
    // It answers lead's request, so lead's answer to it does not wake writer again.
    assert_eq!(
        blocker.reply_to_message_id.as_deref(),
        Some(original.id.as_str())
    );
    assert_eq!(blocker.mission_id.as_deref(), Some("mission-1"));
    assert_eq!(
        blocker.root_chat_conversation_id.as_deref(),
        Some("desktop")
    );
    assert!(
        blocker.content.contains("the task you gave it"),
        "{}",
        blocker.content
    );
}

#[tokio::test]
async fn a_failed_task_goes_to_main_when_its_giver_takes_no_messages() {
    let (blockers, _, main) = fail_task_given_by_lead(false).await;

    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert_eq!(blockers[0].to_agent, main);
    assert_eq!(blockers[0].reply_to_message_id, None);
}

#[tokio::test]
async fn answering_a_blocker_does_not_wake_the_bot_that_failed() {
    let pool = make_pool().await;
    let temp_dir = std::env::temp_dir().join(format!(
        "inbox-dispatcher-blocker-answer-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;
    let lead_id = seed_agent(&pool, &temp_dir, "lead", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: lead_id.clone(),
            to: writer_id.clone(),
            content: "Draft the release notes.".to_owned(),
            state: AgentMessageState::Failed,
            mission_id: Some("mission-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let to = store
        .blocker_recipient(&writer_id, &original)
        .await
        .unwrap()
        .expect("lead hears of the failure");
    assert_eq!(to, lead_id);
    store
        .queue_blocker(&to, &writer_id, &original, "writer failed".to_owned())
        .await
        .unwrap();

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("I gave it to editor").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    dispatcher.poll_once().await.unwrap();

    let all = store.list_all(20).await.unwrap();
    let answer = all
        .iter()
        .find(|message| {
            message.from_agent == lead_id
                && message.to_agent == writer_id
                && message.kind == "deliverable"
        })
        .expect("lead's answer is kept for writer");
    assert_eq!(answer.content, "I gave it to editor");
    assert_eq!(answer.state, AgentMessageState::Processed, "{all:?}");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn poll_once_retains_multi_turn_history_across_inbox_messages() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-multi-turn-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    // Legacy explicit lists and the sentinel must not restrict actual turns.
    sqlx::query("UPDATE bots SET tools = 'read' WHERE id = ?")
        .bind(&writer_id)
        .execute(pool.as_ref())
        .await
        .unwrap();

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let captured_srv = captured.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        for idx in 1..=2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 32768];
            let n = stream.read(&mut buf).await.unwrap();
            captured_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let sse_body = format!(
                concat!(
                    "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"turn-{}\"}},\"finish_reason\":null}}]}}\n\n",
                    "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
                    "data: [DONE]\n\n"
                ),
                idx
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });

    let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let states = Arc::new(crate::file_state::FileStateStore::default());
    registry.insert(Arc::new(crate::tools::file_read::FileReadTool::new(
        temp_dir.clone(),
        states.clone(),
    )));
    registry.insert(Arc::new(crate::tools::file_write::FileWriteTool::new(
        temp_dir.clone(),
        states,
    )));
    let session_ctx = Arc::new(SessionToolContext::with_external(
        registry.enabled_tools(),
        registry.clone(),
    ));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            provider,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    store
        .send(
            &main,
            &writer_id,
            "FIRST_TURN_SECRET_42",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    dispatcher.poll_once().await.unwrap();

    sqlx::query("UPDATE bots SET tools = '__no_tools__' WHERE id = ?")
        .bind(&writer_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    dispatcher.turn.agent_manager.hydrate().await.unwrap();

    store
        .send(
            &main,
            &writer_id,
            "SECOND_TURN_QUESTION",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    dispatcher.poll_once().await.unwrap();

    {
        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 2);
        for request in requests.iter() {
            let body = request.split_once("\r\n\r\n").unwrap().1;
            let payload: serde_json::Value = serde_json::from_str(body).unwrap();
            let names: Vec<_> = payload["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str())
                .collect();
            assert!(
                names.contains(&"read") && !names.contains(&"write"),
                "{names:?}"
            );
        }
        assert!(
            requests[1].contains("FIRST_TURN_SECRET_42"),
            "second inbox turn must carry prior user message: {}",
            requests[1]
        );
        assert!(
            requests[1].contains("turn-1"),
            "second inbox turn must carry prior assistant reply: {}",
            requests[1]
        );
    }
    let archived: Option<String> =
        sqlx::query_scalar("SELECT archived_at FROM conversations WHERE id=?")
            .bind(format!("inbox-{writer_id}"))
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(archived.is_none(), "peer bot conversation stays unarchived");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn operator_direct_turn_keeps_memory_on_demand_and_records_usage() {
    let pool = make_pool().await;
    let temp_dir = std::env::temp_dir().join(format!("inbox-direct-op-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('m1','memory','zephyr','convention','global','positive','zephyr_protocol uses cargo test','active','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let captured_srv = captured.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 32768];
        let n = stream.read(&mut buf).await.unwrap();
        captured_srv
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(&buf[..n]).into_owned());
        let sse_body = concat!(
            "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12}}\n\n",
            "data: [DONE]\n\n"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });

    let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            provider,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    store
        .send(
            "operator",
            &writer_id,
            "Check zephyr_protocol status please",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    dispatcher.poll_once().await.unwrap();

    let req = captured.lock().unwrap()[0].clone();
    assert!(!req.contains("You received an inter-agent inbox message."));
    assert!(req.contains("You are Writer."));
    assert!(!req.contains("## Peer Bots"));
    assert!(!req.contains("zephyr_protocol uses cargo test"));
    assert!(!req.contains("## Recall hint"));
    assert!(req.contains("zephyr_protocol"));

    let metric_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM usage_metrics WHERE conversation_id=?")
            .bind(format!("inbox-{writer_id}"))
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(metric_count, 1);

    let links:i64=sqlx::query_scalar(
        "SELECT count(DISTINCT m.role) FROM trace_message_links l JOIN messages m ON m.id=l.message_id
         WHERE l.conversation_id=? AND m.role IN ('user','assistant')")
        .bind(format!("inbox-{writer_id}"))
        .fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(
        links, 2,
        "operator request and bot answer must share a trace"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn delegation_turn_stops_own_background_processes_without_touching_main() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!(
        "rushdino-inbox-bg-cleanup-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let processes = crate::background_processes::BackgroundProcesses::new(temp_dir.join("bg"));
    let provider = spawn_sse_provider("delegation finished").await;
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            provider,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    )
    .with_processes(processes.clone());

    let msg = store
        .send(
            &main,
            &writer_id,
            "Run background check",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let delegate_proc = processes
        .start(crate::background_processes::Launch {
            command: "sleep 30".to_owned(),
            cwd: temp_dir.clone(),
            env: Vec::new(),
            name: Some("delegate-worker".to_owned()),
            lifetime: None,
            idle_timeout: None,
            owner: Some(crate::caller::Caller {
                actor: writer_id.clone(),
                run: Some(format!("inbox:{}", msg.id)),
                ..Default::default()
            }),
            tracer: None,
            guard: None,
        })
        .unwrap();

    let main_proc = processes
        .start(crate::background_processes::Launch {
            command: "sleep 30".to_owned(),
            cwd: temp_dir.clone(),
            env: Vec::new(),
            name: Some("main-server".to_owned()),
            lifetime: None,
            idle_timeout: None,
            owner: Some(crate::caller::Caller {
                actor: main.clone(),
                actor_is_main: true,
                run: Some("main-root-run".to_owned()),
                ..Default::default()
            }),
            tracer: None,
            guard: None,
        })
        .unwrap();

    dispatcher.poll_once().await.unwrap();

    let delegate_view = processes.get(None, &delegate_proc.id).unwrap();
    assert_eq!(
        delegate_view.state,
        crate::background_processes::State::Killed
    );
    assert_eq!(
        delegate_view.stop_reason.as_deref(),
        Some(crate::background_processes::reason::DELEGATION_ENDED)
    );

    let main_view = processes.get(None, &main_proc.id).unwrap();
    assert_eq!(main_view.state, crate::background_processes::State::Running);

    processes.shutdown().await;
    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn process_main_message_without_engine_requeues_and_does_not_mark_done() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-no-engine-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let message = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: "channel:tg-1".to_owned(),
            to: main.clone(),
            content: "Hello Dino".to_owned(),
            state: AgentMessageState::Pending,
            root_chat_conversation_id: Some("channel-tg-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();

    let tasks = crate::bot_tasks::BotTaskStore::new(pool.clone());
    let task = tasks
        .create(crate::bot_tasks::CreateBotTaskInput {
            title: "Reply to channel".to_owned(),
            assigned_agent: Some(main.clone()),
            created_by: Some("channel:tg-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    tasks
        .mark_dispatched(&task.id, &main, &message.id)
        .await
        .unwrap();

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("unused").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );

    // Direct call to process_main_message returns Err and requeues without Done/Processed.
    let err = dispatcher
        .process_main_message(message.clone())
        .await
        .expect_err("missing engine must error");
    assert!(err.to_string().contains("unavailable"));
    let kept = store.get(&message.id).await.unwrap().unwrap();
    assert_eq!(kept.state, AgentMessageState::Pending);
    let task_after = tasks.get(&task.id).await.unwrap().unwrap();
    assert_ne!(task_after.status, crate::bot_tasks::BotTaskStatus::Done);

    // poll_once also leaves it Pending without spinning or marking Done.
    dispatcher.poll_once().await.unwrap();
    let kept_after_poll = store.get(&message.id).await.unwrap().unwrap();
    assert_eq!(kept_after_poll.state, AgentMessageState::Pending);
    assert_eq!(store.list_all(10).await.unwrap().len(), 1);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn teammate_inbox_turn_populates_run_pool_and_aborts_via_cancellation_token() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-abort-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel();
    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = stream.read(&mut buf).await;
        let _ = arrived_tx.send(());
        let mut rest = [0u8; 64];
        let _ =
            tokio::time::timeout(std::time::Duration::from_secs(3), stream.read(&mut rest)).await;
        let _ = closed_tx.send(());
    });

    let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )));
    let runtime = Arc::new(crate::runtime::AgentRuntime::new(pool.clone()));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = Arc::new(
        InboxDispatcher::new(
            turn_ctx(
                &pool,
                &temp_dir,
                provider,
                Arc::downgrade(&registry),
                Arc::downgrade(&session_ctx),
            )
            .await,
            store.clone(),
            Arc::new(AgentTaskMemory::new(pool.clone())),
            temp_dir.clone(),
            Arc::new(tokio::sync::Notify::new()),
            crate::safety::test_safety().await,
        )
        .with_runtime(runtime.clone()),
    );

    let msg = store
        .send(
            &main,
            &writer_id,
            "Long running work",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let worker = {
        let dispatcher = dispatcher.clone();
        tokio::spawn(async move { dispatcher.poll_once().await })
    };
    arrived_rx.await.unwrap();

    let runs = runtime
        .list_runs(crate::runtime::RunListFilter {
            conversation_id: Some(format!("inbox-{writer_id}")),
            limit: 5,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    runtime.abort_run(&runs[0].id).await.unwrap();

    tokio::time::timeout(std::time::Duration::from_millis(500), closed_rx)
        .await
        .expect("teammate abort must drop provider socket immediately")
        .unwrap();
    worker.await.unwrap().unwrap();

    let updated = runtime.get_run(&runs[0].id).await.unwrap();
    assert_eq!(updated.state, crate::runtime::RunState::Aborted);
    let msg_after = store.get(&msg.id).await.unwrap().unwrap();
    assert_eq!(msg_after.state, AgentMessageState::Failed);
    assert_eq!(
        msg_after.failure_reason.as_deref(),
        Some(super::OPERATOR_CANCELLED)
    );
    // The operator stopped this work: Main is not asked to recover or redo it.
    let all = store.list_all(10).await.unwrap();
    assert!(
        !all.iter()
            .any(|m| m.to_agent == main && m.kind == "blocker"),
        "an operator abort must not queue a blocker for main: {all:?}"
    );
    let failures: Vec<i64> = sqlx::query_scalar(
        "SELECT consecutive_failures FROM auto_pause WHERE item_kind='agent' AND item_id=?",
    )
    .bind(&writer_id)
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert!(
        failures.iter().all(|n| *n == 0),
        "an operator abort is not a failure toward auto-pause: {failures:?}"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn main_inbox_worker_does_not_consume_teammate_semaphore_permits() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-semaphore-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let mut workers = Vec::new();
    for i in 1..=4 {
        workers.push(seed_agent(&pool, &temp_dir, &format!("worker-{i}"), true).await);
    }

    // Occupy all 4 teammate worker slots on slow hanging provider sockets.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (release_tx, release_rx) = tokio::sync::watch::channel(false);
    let reached = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reached_srv = reached.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut rx = release_rx.clone();
            let reached = reached_srv.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = stream.read(&mut buf).await;
                reached.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                while !*rx.borrow() {
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
                let sse_body = concat!(
                    "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
                    "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}\n\n",
                    "data: [DONE]\n\n"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let notify = Arc::new(tokio::sync::Notify::new());
    let dispatcher = Arc::new(InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            provider,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        notify.clone(),
        crate::safety::test_safety().await,
    ));

    for worker in &workers {
        store
            .send(&main, worker, "Hold slot", AgentMessageState::Pending, None)
            .await
            .unwrap();
    }

    let task = dispatcher.clone().start();
    notify.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while reached.load(std::sync::atomic::Ordering::SeqCst) < 4 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("all 4 teammate permits should be occupied");

    // While all 4 teammate Semaphore(4) permits are held, send a message to `main` and
    // verify `main`'s inbox worker wakes without waiting for any teammate permit.
    struct TestBroker;
    #[async_trait::async_trait]
    impl crate::system_broker::ShellExecutor for TestBroker {
        async fn execute_shell(
            &self,
            _request: crate::system_broker::ShellExecRequest,
        ) -> rushdino_common::Result<crate::system_broker::ShellExecResult> {
            Err(rushdino_common::AppError::Agent("unused".into()))
        }
    }
    #[async_trait::async_trait]
    impl crate::system_broker::UserInputBroker for TestBroker {
        async fn request_user_input(
            &self,
            _request: crate::system_broker::InputRequest,
        ) -> rushdino_common::Result<crate::system_broker::InputRequestResult> {
            Err(rushdino_common::AppError::Agent("unused".into()))
        }
    }
    impl crate::system_broker::ImageGenerator for TestBroker {}

    let main_provider = spawn_sse_provider("main-woke-immediately").await;
    let engine_home = temp_dir.join("engine");
    fs::create_dir_all(&engine_home).unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(&engine_home).unwrap();
    crate::conversation::ConversationManager::new(pool.clone())
        .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
        .await
        .unwrap();
    let engine = Arc::new(
        crate::engine::AgentEngine::new(
            crate::engine::deps::EngineBuildInput {
                provider: main_provider,
                pool: pool.clone(),
                home_dir: engine_home,
                tinyfish_api_key: None,
                tinyfish_search_endpoint: "https://example.invalid".to_owned(),
                allowed_external_hosts: Vec::new(),
                gemini_api_key: None,
                config: AgentConfig::default(),
                thinking_level_override: None,
                runtime: Arc::new(crate::runtime::AgentRuntime::new(pool.clone())),
                system_broker: Arc::new(TestBroker),
                jev: None,
                decisions: None,
                tracing_config: rushdino_common::config::TracingConfig::default(),
                trace_secrets: Vec::new(),
                shared_redactor: None,
                safety: crate::safety::test_safety().await,
                capabilities: rushdino_common::config::CapabilitiesConfig::default(),
                background: None,
                background_processes: crate::background_processes::BackgroundProcesses::new(
                    temp_dir.join("engine-bg"),
                ),
                tool_contributors: Vec::new(),
            },
            "openrouter".to_owned(),
            rushdino_common::config::AuthMethod::ApiKey,
        )
        .unwrap(),
    );
    engine.hydrate_bots().await.unwrap();
    dispatcher.set_engine(Arc::downgrade(&engine));

    let main_msg = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: workers[0].clone(),
            to: main.clone(),
            content: "Need main while teammates are busy".to_owned(),
            state: AgentMessageState::Pending,
            root_chat_conversation_id: Some("desktop".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    notify.notify_one();

    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let current = store.get(&main_msg.id).await.unwrap().unwrap();
            if current.state == AgentMessageState::Processed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("main inbox message must complete while all 4 teammate permits remain occupied");
    assert_eq!(reached.load(std::sync::atomic::Ordering::SeqCst), 4);

    let _ = release_tx.send(true);
    let _ = task.stop.send(true);
    let _ = task.task.await;
    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn inbox_retry_deduplicates_user_message_and_uses_provider_label() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-retry-dedup-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let captured_requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let attempt = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reqs_clone = captured_requests.clone();
    let attempt_clone = attempt.clone();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let reqs = reqs_clone.clone();
            let attempt = attempt_clone.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                reqs.lock().unwrap().push(body);
                let n_attempt = attempt.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let response = if n_attempt == 0 {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail".to_owned()
                } else {
                    let sse = concat!(
                        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"recovered\"},\"finish_reason\":null}]}\n\n",
                        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n"
                    );
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        sse.len(),
                        sse
                    )
                };
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });

    // CompletionsProvider with explicit gateway name: Provider::label() returns "openrouter"
    // consistently (whereas earlier inbox code used Debug formatting of ProviderKind).
    let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "mock-model".to_owned(),
        Some("fixture-key".to_owned()),
        Some("openrouter".to_owned()),
    )));
    let expected_label = provider.label().to_owned();
    assert_eq!(expected_label, "openrouter");

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send(
            &main,
            &writer_id,
            "Do the task cleanly.",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let runtime = Arc::new(crate::runtime::AgentRuntime::new(pool.clone()));
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            provider,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    )
    .with_runtime(runtime);

    // Attempt 1 fails -> message is failed; requeue for attempt 2.
    dispatcher.poll_once().await.unwrap();
    store.requeue(&original.id).await.unwrap();
    dispatcher.poll_once().await.unwrap();

    let conv_id = crate::agent_message_store::inbox_conversation_id(&writer_id, &main);
    let user_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id = ?1 AND role = 'user'",
    )
    .bind(&conv_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(user_rows, 1, "retry must not persist duplicate Role::User");

    let run_provider: String = sqlx::query_scalar(
        "SELECT provider FROM runtime_runs WHERE conversation_id = ?1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&conv_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(run_provider, expected_label);

    let reqs = captured_requests.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    for raw in reqs.iter() {
        let body: serde_json::Value = serde_json::from_str(raw).unwrap();
        let users: Vec<_> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["role"] == "user")
            .map(|item| item["content"].as_str().unwrap())
            .collect();
        assert_eq!(users.len(), 1, "exactly one user task per attempt");
        assert!(users[0].contains(&format!(" | request {}]", original.id)));
        assert!(users[0].contains("Do the task cleanly."));
    }

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn finished_board_task_hands_the_bot_its_next_task() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-autopull-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;

    let tasks = crate::bot_tasks::BotTaskStore::new(pool.clone());
    let new_task = |title: &str| crate::bot_tasks::CreateBotTaskInput {
        title: title.to_owned(),
        assigned_agent: Some(writer_id.clone()),
        ..Default::default()
    };
    let first = tasks.create(new_task("Draft intro")).await.unwrap();
    let second = tasks.create(new_task("Draft outro")).await.unwrap();

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let handed = store
        .send(
            &main,
            &writer_id,
            &crate::team_board::task_brief(&first),
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    tasks
        .mark_dispatched(&first.id, &writer_id, &handed.id)
        .await
        .unwrap();
    // The bot marks its task done during its turn (`team_tasks complete`).
    tasks
        .update(
            &first.id,
            crate::bot_tasks::UpdateBotTaskInput {
                status: Some("done".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("intro drafted").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );
    dispatcher.poll_once().await.unwrap();

    // The pulled task was handed over and picked up in the same poll (the mock provider then
    // fails that second turn, so its status is not checked here).
    let next = tasks.get(&second.id).await.unwrap().unwrap();
    assert_ne!(next.status, crate::bot_tasks::BotTaskStatus::Backlog);
    let pulled_id = next.last_message_id.clone().expect("next task handed over");
    let pulled = store.get(&pulled_id).await.unwrap().unwrap();
    assert_eq!(pulled.to_agent, writer_id);
    assert_eq!(
        pulled.from_agent, main,
        "the bot's manager hands the next task over"
    );
    assert!(pulled.content.contains(&second.id));
    assert_eq!(
        tasks.get(&first.id).await.unwrap().unwrap().status,
        crate::bot_tasks::BotTaskStatus::Done
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn new_bot_greeting_is_framed_and_answered_to_the_operator() {
    let pool = make_pool().await;
    let temp_dir = std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;
    let quiet_id = seed_agent(&pool, &temp_dir, "quiet", false).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let manager = AgentManager::with_pool(pool.clone(), temp_dir.clone());
    manager.hydrate().await.unwrap();
    let writer = manager.get(&writer_id).unwrap();
    assert!(crate::bot_greeting::queue(&store, &writer).await.unwrap());
    assert!(
        !crate::bot_greeting::queue(&store, &manager.get(&quiet_id).unwrap())
            .await
            .unwrap()
    );
    assert!(!crate::bot_greeting::queue(&store, &manager.get_main())
        .await
        .unwrap());
    let wake = store.inbox(&writer_id, true).await.unwrap();
    assert_eq!(wake.len(), 1);
    assert_eq!(wake[0].from_agent, crate::bot_greeting::GREETING_SENDER);
    assert_eq!(wake[0].kind, crate::bot_greeting::GREETING_KIND);

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("Xin chao, minh la writer.").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );
    dispatcher.poll_once().await.unwrap();

    let all = store.list_all(10).await.unwrap();
    let reply = all
        .iter()
        .find(|m| m.reply_to_message_id.as_deref() == Some(wake[0].id.as_str()))
        .expect("the greeting reaches the operator");
    assert_eq!(reply.from_agent, writer_id);
    assert_eq!(reply.to_agent, "operator");
    assert_eq!(reply.content, "Xin chao, minh la writer.");
    assert_eq!(reply.state, AgentMessageState::Processed);

    let turn: String = sqlx::query_scalar("SELECT content FROM messages WHERE id = ?1")
        .bind(format!("inbox-user:{}", wake[0].id))
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert!(
        turn.starts_with("You were just added to the team"),
        "{turn}"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn a_room_wake_becomes_the_bots_post_without_a_reply() {
    let pool = make_pool().await;
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let temp_dir = std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    let writer_id = seed_agent(&pool, &temp_dir, "writer", true).await;
    let editor_id = seed_agent(&pool, &temp_dir, "editor", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let rooms = crate::team_room::Rooms::new(store.clone());
    let view = rooms
        .open(crate::team_room::OpenRoom {
            lead: main.clone(),
            requester: "operator".to_owned(),
            title: "Launch post".to_owned(),
            brief: "Write the launch post.".to_owned(),
            members: vec![writer_id.clone(), editor_id.clone()],
            discuss: true,
            ..Default::default()
        })
        .await
        .unwrap();
    let wake = store.inbox(&writer_id, true).await.unwrap();
    assert_eq!(wake.len(), 1);

    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let dispatcher = InboxDispatcher::new(
        turn_ctx(
            &pool,
            &temp_dir,
            spawn_sse_provider("Lead with the customer story.").await,
            Arc::downgrade(&registry),
            Arc::downgrade(&session_ctx),
        )
        .await,
        store.clone(),
        Arc::new(AgentTaskMemory::new(pool.clone())),
        temp_dir.clone(),
        Arc::new(tokio::sync::Notify::new()),
        crate::safety::test_safety().await,
    );
    dispatcher.process_agent(&wake[0].to_agent).await.unwrap();

    let view = rooms.view(&view.room.id).await.unwrap().unwrap();
    let post = view
        .posts
        .iter()
        .find(|p| p.author == writer_id)
        .expect("the turn's answer is the writer's analysis");
    assert_eq!(post.kind, crate::team_room::PostKind::Analysis);
    assert_eq!(post.body, "Lead with the customer story.");
    let all = store.list_all(20).await.unwrap();
    assert!(
        all.iter()
            .all(|m| m.reply_to_message_id.as_deref() != Some(wake[0].id.as_str())),
        "no reply goes back to the room: {all:?}"
    );
    assert_eq!(
        store.get(&wake[0].id).await.unwrap().unwrap().state,
        AgentMessageState::Processed
    );
    let turn: String = sqlx::query_scalar("SELECT content FROM messages WHERE id = ?1")
        .bind(format!("inbox-user:{}", wake[0].id))
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert!(turn.starts_with("[Team room: Launch post]"), "{turn}");

    let _ = fs::remove_dir_all(&temp_dir);
}
