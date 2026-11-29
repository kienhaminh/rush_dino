use std::{fs, str::FromStr, sync::Arc};

use rushdino_providers::{CompletionsProvider, Provider};
use sqlx::sqlite::SqliteConnectOptions;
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
) -> crate::tools::agent_turn::AgentTurnCtx {
    let agent_manager = Arc::new(AgentManager::with_pool(pool.clone(), dir.to_owned()));
    agent_manager.hydrate().await.unwrap();
    crate::tools::agent_turn::AgentTurnCtx {
        agent_manager,
        conversation: Arc::new(ConversationManager::new(pool.clone())),
        provider,
        registry,
        session_ctx,
        memory: Arc::new(crate::memory::MemoryManager::new(dir.to_owned())),
        skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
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
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

async fn seed_agent(
    pool: &Arc<SqlitePool>,
    dir: &std::path::Path,
    name: &str,
    inbox_enabled: bool,
) {
    let manager = AgentManager::with_pool(pool.clone(), dir.to_owned());
    manager
        .save_bot(&crate::agent_manager::AgentTemplate {
            name: name.to_owned(),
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
            owns: None,
            anti_jobs: None,
            oversight: None,
            proof_requirements: None,
            space_owner: None,
            space_id: None,
            space_lead: false,
            sandbox_policy: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn poll_once_processes_pending_writer_message_and_creates_reply() {
    let pool = make_pool().await;
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send(
            "main",
            "writer",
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
    assert_eq!(reply.from_agent, "writer");
    assert_eq!(reply.to_agent, "main");
    assert_eq!(reply.content, "da nhan");
    assert_eq!(reply.state, AgentMessageState::Processed);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn poll_once_marks_failures_without_duplicate_reply() {
    let pool = make_pool().await;
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-dispatcher-fail-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send(
            "main",
            "writer",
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
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-dispatcher-blocker-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    seed_agent(&pool, &temp_dir, "writer", true).await;

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let original = store
        .send_structured(crate::agent_message_store::SendMessageOptions {
            from: "main".to_owned(),
            to: "writer".to_owned(),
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
            message.from_agent == "writer"
                && message.to_agent == "main"
                && message.kind == "blocker"
        })
        .expect("blocker message should be queued in main inbox");
    assert_eq!(
        blocker.root_chat_conversation_id.as_deref(),
        Some("desktop")
    );
    assert_eq!(blocker.mission_id.as_deref(), Some("mission-1"));
    assert!(blocker.content.contains("writer"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn poll_once_retains_multi_turn_history_across_inbox_messages() {
    let pool = make_pool().await;
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-multi-turn-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    seed_agent(&pool, &temp_dir, "writer", true).await;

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
            "main",
            "writer",
            "FIRST_TURN_SECRET_42",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    dispatcher.poll_once().await.unwrap();

    store
        .send(
            "main",
            "writer",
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
        sqlx::query_scalar("SELECT archived_at FROM conversations WHERE id='inbox-writer'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(archived.is_none(), "peer bot conversation stays unarchived");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn operator_direct_turn_uses_unified_prompt_recall_hint_and_usage_metrics() {
    let pool = make_pool().await;
    let temp_dir =
        std::env::temp_dir().join(format!("inbox-direct-op-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    seed_agent(&pool, &temp_dir, "writer", true).await;
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('m1','global','memory','zephyr','convention','global','positive','zephyr_protocol uses cargo test','active','now','now')",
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
            "writer",
            "Check zephyr_protocol status please",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    dispatcher.poll_once().await.unwrap();

    let req = captured.lock().unwrap()[0].clone();
    assert!(!req.contains("You received an inter-agent inbox message."));
    assert!(req.contains("## Core Rules"));
    assert!(req.contains("## Peer Bots"));
    assert!(req.contains("zephyr_protocol"));

    let metric_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM usage_metrics WHERE conversation_id='inbox-writer'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(metric_count, 1);

    let _ = fs::remove_dir_all(&temp_dir);
}
