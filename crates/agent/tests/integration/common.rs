#![allow(dead_code)]

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use rushdino_agent::provider::types::{ChatChunk, ChatRequest, Usage};
use rushdino_agent::{prompt::BotIdentity, react_loop::ModelClient};
use rushdino_common::{
    Result,
    models::{Message, Role, ToolCall},
};
use serde_json::Value;
use tokio::sync::mpsc;

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("rushdino-agent-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct MockModel {
    replies: Mutex<VecDeque<ChatChunk>>,
    seen: Arc<Mutex<Vec<ChatRequest>>>,
}

impl MockModel {
    pub(crate) fn new(replies: Vec<ChatChunk>) -> (Self, Arc<Mutex<Vec<ChatRequest>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                replies: Mutex::new(replies.into()),
                seen: Arc::clone(&seen),
            },
            seen,
        )
    }
}

#[async_trait]
impl ModelClient for MockModel {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.seen.lock().unwrap().push(request);
        let chunk = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected model call");
        let (tx, rx) = mpsc::channel(1);
        tx.send(chunk).await.unwrap();
        Ok(rx)
    }
}

pub(crate) fn text_chunk(text: &str) -> ChatChunk {
    ChatChunk {
        delta: text.into(),
        usage: Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
            ..Default::default()
        }),
        finish_reason: Some("stop".into()),
        ..ChatChunk::end()
    }
}

pub(crate) fn tool_chunk(id: &str, name: &str, args: Value) -> ChatChunk {
    ChatChunk {
        tool_calls: vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        }],
        usage: Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
            ..Default::default()
        }),
        finish_reason: Some("tool_calls".into()),
        ..ChatChunk::end()
    }
}

pub(crate) fn user(text: &str) -> Vec<Message> {
    vec![Message::new("u1", Role::User, text)]
}

pub(crate) fn dino() -> BotIdentity<'static> {
    BotIdentity {
        name: "Dino",
        instructions: None,
        tone: None,
    }
}
