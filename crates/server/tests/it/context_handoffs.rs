//! Silent handoffs persist across server restart and enter a real model turn only on request.
use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use serde_json::json;

#[tokio::test]
async fn operator_note_remains_silent_until_a_real_turn_after_restart() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    sqlx::query("UPDATE heartbeat_settings SET enabled = 0")
        .execute(h.state.pool().as_ref())
        .await
        .unwrap();
    let main_id = h.api.get("/api/bots/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = json!({"operation_id":"write-1", "handoff_id":null, "parent_revision":null,
        "recipient":main_id, "scope_kind":"chat", "scope_id":"desktop", "target_conversation":"desktop",
        "content":"Mix version one", "source_ids":[]});
    let (status, first) = h
        .api
        .call(Method::POST, "/api/context-handoffs", Some(body.clone()))
        .await;
    assert!(status.is_success(), "{status}: {first}");
    let (status, retry) = h
        .api
        .call(Method::POST, "/api/context-handoffs", Some(body))
        .await;
    assert!(status.is_success());
    assert_eq!(first, retry);
    let (status, second) = h.api.call(Method::POST, "/api/context-handoffs", Some(json!({"operation_id":"write-2", "handoff_id":first["handoff_id"], "parent_revision":first["revision"],
        "recipient":main_id, "scope_kind":"chat", "scope_id":"desktop", "target_conversation":"desktop", "content":"Mix version two", "source_ids":[]}))).await;
    assert!(status.is_success(), "{status}: {second}");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(h.requests.lock().unwrap().len(), 0);
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM bot_messages")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(queued, 0);
    h.stop().await;
    let h = ToolHarness::start(home.path(), |_| {}).await;
    assert_eq!(h.requests.lock().unwrap().len(), 0);
    let (_, request) = h
        .tool_request("desktop", "skill_search", json!({"query":"unused"}))
        .await;
    let text = request.to_string();
    assert!(text.contains("Mix version two"), "{text}");
    assert!(!text.contains("Mix version one"), "{text}");
    h.stop().await;
}

#[tokio::test]
async fn peer_handoff_waits_for_a_real_assignment_and_then_delivers_once() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    sqlx::query("UPDATE heartbeat_settings SET enabled = 0")
        .execute(h.state.pool().as_ref())
        .await
        .unwrap();
    let (status, bot) = h.api.call(Method::POST, "/api/bots", Some(json!({"name":"mix-editor", "description":"editor", "systemPrompt":"Edit the mix.", "inboxEnabled":true, "greet":false, "create":true}))).await;
    assert!(status.is_success(), "{status}: {bot}");
    let (result, _) = h.tool_request("desktop", "context_handoff_write", json!({"operation_id":"peer-1", "handoff_id":null, "parent_revision":null, "recipient":"mix-editor", "scope":"chat", "content":"Use the third mix", "source_ids":[]})).await;
    assert!(result.contains("revision"), "{result}");
    let peers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM bot_messages WHERE to_agent=(SELECT id FROM bots WHERE slug='mix-editor')")
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(peers, 0);
    let before = h.requests.lock().unwrap().len();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(h.requests.lock().unwrap().len(), before);
    let (result, _) = h
        .tool_request(
            "desktop",
            "message_bot",
            json!({"to":"mix-editor", "kind":"request", "content":"Please finish the mix."}),
        )
        .await;
    assert!(result.contains("message_id"), "{result}");
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let replies: i64 = sqlx::query_scalar("SELECT count(*) FROM bot_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='mix-editor') AND kind='deliverable'").fetch_one(h.state.pool().as_ref()).await.unwrap();
            if replies == 1 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }).await.expect("one peer reply");
    let requests = h.requests.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .any(|request| request.to_string().contains("Use the third mix")
                && request.to_string().contains("Please finish the mix.")),
        "peer prompt did not receive the note"
    );
    h.stop().await;
}

#[tokio::test]
async fn peer_source_grant_allows_exact_revision_then_revocation_denies_it() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, bot) = h.api.call(Method::POST, "/api/bots", Some(json!({"name":"grant-editor", "description":"source reader", "systemPrompt":"GRANT_EDITOR_SOURCE_TEST", "inboxEnabled":true, "greet":false, "create":true}))).await;
    assert!(status.is_success(), "{status}: {bot}");
    let main_id = h.api.get("/api/bots/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let peer_id = bot["id"].as_str().unwrap().to_owned();
    let source_conversation = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let source_chat = source_conversation["id"].as_str().unwrap();
    let id = "a".repeat(64);
    let pool = h.state.pool();
    let bytes = b"Private mix revision 731";
    sqlx::query("INSERT INTO context_sources(id,conversation_id,name,size,sha256,written,ready,updated_at) VALUES(?,?,?,?,?,?,1,0)")
        .bind(&id).bind(source_chat).bind("mix.txt").bind(bytes.len() as i64).bind("b".repeat(64)).bind(bytes.len() as i64).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO context_source_pieces(source_id,offset,bytes) VALUES(?,0,?)")
        .bind(&id)
        .bind(bytes.as_slice())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let mut peer_grant = String::new();
    let mut main_grant = String::new();
    for recipient in [&main_id, &peer_id] {
        let (status, grant) = h.api.call(Method::POST, "/api/context/source-grants", Some(json!({"sourceId":id, "sourceConversation":source_chat, "recipientAgent":recipient, "targetConversation":"desktop"}))).await;
        assert!(status.is_success(), "{status}: {grant}");
        if recipient == &peer_id {
            peer_grant = grant["id"].as_str().unwrap().to_owned();
        } else {
            main_grant = grant["id"].as_str().unwrap().to_owned();
        }
    }
    let (note, _) = h.tool_request("desktop", "context_handoff_write", json!({"operation_id":"peer-grant", "handoff_id":null, "parent_revision":null, "recipient":"grant-editor", "scope":"chat", "content":"Read the linked revision", "source_ids":[id]})).await;
    assert!(note.contains("revision"), "{note}");
    let source_id = id.clone();
    let main_inbox_header = format!("From: {main_id}\nKind: request");
    let tool_inbox_header = main_inbox_header.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |request| {
        let messages = request["messages"].as_array()?;
        let last_user = messages.iter().rposition(|m| m["role"] == "user")?;
        let task = messages[last_user]["content"].as_str()?;
        if !task.contains("Read revision attempt") || !task.contains(&tool_inbox_header) {
            return None;
        }
        if messages[last_user..].iter().any(|m| m["role"] == "tool") {
            return None;
        }
        Some(json!({"tool":"context_source", "args":{"source_id":source_id}}))
    }));
    for (index, expected) in [(1_i64, true), (2, false)] {
        if index == 2 {
            let (status, result) = h
                .api
                .call(
                    Method::DELETE,
                    &format!("/api/context/source-grants/{peer_grant}"),
                    None,
                )
                .await;
            assert!(status.is_success(), "{status}: {result}");
        }
        let before = h.requests.lock().unwrap().len();
        let (result, _) = h.tool_request("desktop", "message_bot", json!({"to":"grant-editor", "kind":"request", "content":format!("Read revision attempt {index}")})).await;
        assert!(result.contains("message_id"), "{result}");
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let replies: i64 = sqlx::query_scalar("SELECT count(*) FROM bot_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='grant-editor') AND kind='deliverable'").fetch_one(pool.as_ref()).await.unwrap();
                if replies >= index { break; }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }).await.expect("peer reply");
        let requests = h.requests.lock().unwrap();
        let peer_tool = requests[before..]
            .iter()
            .filter_map(|r| r["messages"].as_array())
            .find_map(|messages| {
                let last_user = messages.iter().rposition(|m| m["role"] == "user")?;
                let task = messages[last_user]["content"].as_str()?;
                if !task.contains("Read revision attempt") || !task.contains(&main_inbox_header) {
                    return None;
                }
                messages[last_user..]
                    .iter()
                    .find(|m| m["role"] == "tool")
                    .map(|m| m.to_string())
            })
            .expect("peer tool result missing");
        assert_eq!(
            peer_tool.contains("Private mix revision 731"),
            expected,
            "{peer_tool}"
        );
    }
    let (status, result) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/context/source-grants/{main_grant}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{status}: {result}");
    let (retry, _) = h.tool_request("desktop", "context_handoff_write", json!({"operation_id":"peer-grant", "handoff_id":null, "parent_revision":null, "recipient":"grant-editor", "scope":"chat", "content":"Read the linked revision", "source_ids":[id]})).await;
    assert_eq!(
        retry, note,
        "retry should return its durable receipt after grant revocation"
    );
    h.stop().await;
}
