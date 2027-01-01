use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rushdino_agent::provider::types::{ChatChunk, ChatRequest};
use rushdino_agent::{
    bootstrap::{context_if_needed, seed_if_fresh},
    constants::BOOTSTRAP_MAX_USER_TURNS,
    memory::{MemoryKind, MemoryStore, NewMemory},
    prompt::BotIdentity,
    react_loop::{LoopConfig, ModelClient},
    session::{Session, SessionStore},
    tool_registry::ToolRegistry,
};
use rushdino_common::{
    Result, db,
    models::{Message, Role},
};
use tokio::sync::mpsc;

#[derive(Clone, Default)]
struct RecordingModel {
    requests: Arc<Mutex<Vec<ChatRequest>>>,
}

impl RecordingModel {
    fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelClient for RecordingModel {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.requests.lock().unwrap().push(request);
        let (tx, rx) = mpsc::channel(2);
        let _ = tx
            .send(ChatChunk {
                delta: "Nice to meet you.".into(),
                finish_reason: Some("stop".into()),
                ..ChatChunk::end()
            })
            .await;
        Ok(rx)
    }
}

#[tokio::test]
async fn seeds_welcome_messages_once_and_skips_when_profile_exists() {
    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let store = SessionStore::from_pool(pool.clone()).await.unwrap();
    let memory = MemoryStore::from_pool(pool).await.unwrap();
    store
        .ensure_bot_session("desktop", "main", "Main")
        .await
        .unwrap();

    // Fresh DB + empty session seeds 2 opening assistant bubbles.
    assert!(
        seed_if_fresh(&store, &memory, "desktop", "main", "Dino")
            .await
            .unwrap()
    );
    let loaded = store.load("desktop").await.unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert!(loaded.messages.iter().all(|m| m.role == Role::Assistant));
    assert!(loaded.messages[0].content.contains("Dino"));

    // Repeating on restart is a no-op (never duplicates greetings).
    assert!(
        !seed_if_fresh(&store, &memory, "desktop", "main", "Dino")
            .await
            .unwrap()
    );
    assert_eq!(store.load("desktop").await.unwrap().messages.len(), 2);

    // After a shared profile exists, clearing the session does not re-seed welcome messages.
    memory
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "User",
            "Name is Kien; speaks Vietnamese",
        ))
        .await
        .unwrap();
    store.clear("desktop").await.unwrap();
    store
        .ensure_bot_session("desktop", "main", "Main")
        .await
        .unwrap();
    assert!(
        !seed_if_fresh(&store, &memory, "desktop", "main", "Dino")
            .await
            .unwrap()
    );
    assert!(store.load("desktop").await.unwrap().messages.is_empty());
}

#[tokio::test]
async fn session_skips_leading_welcome_and_drops_bootstrap_context_once_done() {
    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let store = SessionStore::from_pool(pool.clone()).await.unwrap();
    let memory = MemoryStore::from_pool(pool).await.unwrap();
    store
        .ensure_bot_session("desktop", "main", "Main")
        .await
        .unwrap();
    seed_if_fresh(&store, &memory, "desktop", "main", "Dino")
        .await
        .unwrap();

    let identity = BotIdentity {
        name: "Dino",
        instructions: None,
        tone: None,
    };
    let model = RecordingModel::default();
    let registry = ToolRegistry::new();

    // First user turn receives ephemeral [Bootstrap] and omits leading assistant welcome bubbles
    // so providers that reject assistant-first histories never fail.
    let mut session = Session::open("desktop", &identity, store.clone())
        .await
        .unwrap();
    session
        .push_user_message("Chào Dino, mình là Kiên")
        .await
        .unwrap();
    let bootstrap = context_if_needed(&memory, session.history()).await.unwrap();
    assert!(
        bootstrap
            .as_deref()
            .is_some_and(|b| b.contains("[Bootstrap]"))
    );

    session = session.with_bootstrap_context(bootstrap);
    session
        .respond(&model, &registry, &LoopConfig::default(), None, None)
        .await
        .unwrap();

    let req = &model.requests()[0];
    assert_eq!(req.messages[0].role, Role::System);
    assert!(!req.messages[0].content.contains("[Bootstrap]"));
    let first_non_system = req
        .messages
        .iter()
        .find(|m| m.role != Role::System)
        .expect("should have non-system message");
    assert_eq!(first_non_system.role, Role::User);
    assert!(
        req.messages
            .iter()
            .any(|m| m.content.contains("[Bootstrap]"))
    );
    // Persisted history still keeps the 2 welcome bubbles + user + assistant reply, never [Bootstrap].
    let stored = store.load("desktop").await.unwrap().messages;
    assert_eq!(stored.len(), 4);
    assert!(stored.iter().all(|m| !m.content.contains("[Bootstrap]")));

    // Exceeding BOOTSTRAP_MAX_USER_TURNS retires bootstrap automatically even without a profile.
    let many_turns: Vec<Message> = (0..=BOOTSTRAP_MAX_USER_TURNS)
        .map(|i| Message::new(format!("u{i}"), Role::User, "task"))
        .collect();
    assert!(
        context_if_needed(&memory, &many_turns)
            .await
            .unwrap()
            .is_none()
    );

    // Saving a shared profile immediately retires bootstrap even on turn 1.
    memory
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "User",
            "Kien, Rust developer",
        ))
        .await
        .unwrap();
    let one_turn = vec![Message::new("u1", Role::User, "hi")];
    assert!(
        context_if_needed(&memory, &one_turn)
            .await
            .unwrap()
            .is_none()
    );
}
