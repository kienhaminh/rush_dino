use std::sync::Arc;

use crate::common::{MockModel, text_chunk};
use chrono::Utc;
use rushdino_agent::{
    constants::MEMORY_SHARED_OWNER,
    memory::{MemoryItem, MemoryKind, MemoryStore, MemoryTier, format_memory_block},
    prompt::BotIdentity,
    react_loop::{LoopConfig, ToolExecutor},
    session::Session,
    tool_registry::ToolRegistry,
    tools::MemoryTool,
};
use rushdino_common::models::{Role, ToolCall};
use serde_json::{Value, json};

fn mem_call(args: Value) -> ToolCall {
    ToolCall {
        id: "tc1".into(),
        name: "memory".into(),
        arguments: args,
    }
}

#[tokio::test]
async fn unified_memory_tool_supports_cross_bot_notes_edits_search_delete_and_errors() {
    let store = MemoryStore::connect("sqlite::memory:").await.unwrap();
    let mut main_reg = ToolRegistry::new();
    main_reg.register(Arc::new(MemoryTool::new(store.clone(), "main")));
    let mut coder_reg = ToolRegistry::new();
    coder_reg.register(Arc::new(MemoryTool::new(store.clone(), "coder")));

    // Main leaves a rule targeted to coder
    let saved = main_reg
        .execute(&mem_call(json!({
            "action": "save",
            "owner": "coder",
            "tier": "rule",
            "kind": "strategy",
            "title": "Desktop Cargo workspace",
            "content": "Run cargo commands inside crates/desktop"
        })))
        .await;
    assert!(!saved.is_error, "save failed: {}", saved.content);

    let coder_rules = store.list_rules_for_bot("coder", 10).await.unwrap();
    assert_eq!(coder_rules.len(), 1);
    assert_eq!(coder_rules[0].owner, "coder");
    assert_eq!(coder_rules[0].author, "main");
    let id = coder_rules[0].id.clone();

    // Coder updates Main's note by id
    let updated = coder_reg
        .execute(&mem_call(json!({
            "action": "save",
            "id": id,
            "content": "Run cargo fmt and cargo test inside crates/desktop"
        })))
        .await;
    assert!(!updated.is_error, "update failed: {}", updated.content);
    let after_edit = store.get(&id).await.unwrap().unwrap();
    assert_eq!(after_edit.author, "coder");
    assert_eq!(after_edit.evidence_count, 2);
    assert!(after_edit.content.contains("cargo fmt"));

    // Main can search across the shared table (even coder's rules)
    let found = main_reg
        .execute(&mem_call(json!({ "action": "search", "query": "desktop" })))
        .await;
    assert!(!found.is_error);
    assert!(found.content.contains(&id));
    assert_eq!(store.get(&id).await.unwrap().unwrap().use_count, 1);

    // Default save without tier creates an episode owned by shared
    let ep_res = main_reg
        .execute(&mem_call(json!({
            "action": "save",
            "title": "Session note",
            "content": "Discussed recursive memory design"
        })))
        .await;
    assert!(!ep_res.is_error, "episode save failed: {}", ep_res.content);
    let episodes = store
        .list_active(None, Some(MemoryTier::Episode), None, 10)
        .await
        .unwrap();
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0].owner, "shared");

    // Main deletes coder's rule by id
    let deleted = main_reg
        .execute(&mem_call(json!({ "action": "delete", "id": id })))
        .await;
    assert!(!deleted.is_error, "delete failed: {}", deleted.content);
    assert!(store.get(&id).await.unwrap().is_none());

    // Recoverable tool errors
    assert!(
        main_reg
            .execute(&mem_call(json!({ "action": "save" })))
            .await
            .is_error
    );
    assert!(
        main_reg
            .execute(&mem_call(json!({ "action": "delete" })))
            .await
            .is_error
    );
    assert!(
        main_reg
            .execute(&mem_call(json!({ "action": "delete", "id": "missing" })))
            .await
            .is_error
    );
}

#[tokio::test]
async fn session_injects_memory_block_after_system_prompt_without_persisting_it() {
    let now = Utc::now();
    let item = MemoryItem {
        id: "mem-concise".into(),
        owner: MEMORY_SHARED_OWNER.into(),
        author: "main".into(),
        tier: MemoryTier::Rule,
        kind: MemoryKind::Profile,
        title: "Concise".into(),
        content: "Always answer briefly".into(),
        session_id: None,
        source_seq: None,
        evidence_count: 1,
        use_count: 0,
        last_used_at: None,
        superseded_by: None,
        created_at: now,
        updated_at: now,
    };
    let block = format_memory_block(&[item]);

    let identity = BotIdentity {
        name: "Main",
        instructions: None,
        tone: None,
    };
    let mut session = Session::new("s1", &identity).with_memory_context(block);
    let (model, seen) = MockModel::new(vec![text_chunk("Got it.")]);
    let tools = ToolRegistry::new();

    session
        .send("hello", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();

    let recorded = seen.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let sent = &recorded[0].messages;
    assert_eq!(sent[0].role, Role::System);
    assert!(!sent[0].content.contains("Always answer briefly"));
    assert_eq!(sent[1].role, Role::User);
    assert!(sent[1].content.contains("[Long-term memory]"));
    assert!(sent[1].content.contains("Always answer briefly"));
    assert_eq!(sent[1].cache_breakpoint, Some(true));
    assert_eq!(sent[2].role, Role::User);
    assert_eq!(sent[2].content, "hello");

    // Memory block is ephemeral prompt context, not persisted in chat history
    assert_eq!(session.history().len(), 2);
    assert_eq!(session.history()[0].content, "hello");
    assert_eq!(session.history()[1].content, "Got it.");
}
