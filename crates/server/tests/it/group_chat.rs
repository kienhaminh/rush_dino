//! Group chat contract over the signed API and the real inbox/model boundary.
use std::time::{Duration, Instant};

use reqwest::Method;
use rushdino_common::chat_prompt;
use serde_json::{json, Value};

use crate::support::tool_llm::ToolHarness;

async fn bot(h: &ToolHarness, name: &str) -> String {
    let result = h
        .api
        .post(
            "/api/agents",
            json!({
                "name": name, "description": "group test bot",
                "systemPrompt": format!("You are {name}, a group test bot."),
                "inboxEnabled": true, "greet": false, "create": true
            }),
        )
        .await;
    result["id"].as_str().expect("bot id").to_owned()
}

/// The answer of the quick read that picks who a message concerns, or `None` for any other request.
fn picks(request: &Value, members: &[&str]) -> Option<String> {
    request["messages"]
        .to_string()
        .contains("open_parts")
        .then(|| json!({ "members": members }).to_string())
}

async fn group(h: &ToolHarness, lead: &str, members: &[&str]) -> Value {
    h.api
        .post(
            "/api/groups",
            json!({"title":"Test group", "lead":lead, "members":members}),
        )
        .await
}

async fn wait_for_reply(h: &ToolHarness, path: &str, parent: &str, author: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let view = h.api.get(path).await;
        if let Some(reply) = view["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["parentId"] == parent && m["author"] == author)
        {
            return reply.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no group reply from {author}: {view}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn group_history_membership_tasks_and_retries() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let lead = bot(&h, "group-lead").await;
    let peer = bot(&h, "group-peer").await;
    let g = group(&h, &lead, &[&lead, &peer]).await;
    let id = g["id"].as_str().unwrap();
    let path = format!("/api/groups/{id}");
    assert_eq!(g["lead"], lead);
    assert!(h.api.get("/api/groups").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == id));

    let request = json!({"body":"first", "silent":true, "requestId":"group-retry-1"});
    let first = h
        .api
        .post(&format!("{path}/messages"), request.clone())
        .await;
    let retry = h.api.post(&format!("{path}/messages"), request).await;
    assert_eq!(first["id"], retry["id"]);
    assert_eq!(first["author"], "operator");
    assert_eq!(first["silent"], true);
    assert_eq!(first["deliveries"].as_array().unwrap().len(), 0);
    let second = h
        .api
        .post(
            &format!("{path}/messages"),
            json!({"body":"second", "silent":true, "parentId":first["id"]}),
        )
        .await;
    assert_eq!(second["parentId"], first["id"]);
    assert!(second["seq"].as_i64().unwrap() > first["seq"].as_i64().unwrap());

    let page = h.api.get(&format!("{path}?limit=1")).await;
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    assert_eq!(page["messages"][0]["id"], second["id"]);
    assert_eq!(page["hasMore"], true);
    let previous = h
        .api
        .get(&format!("{path}?limit=1&before={}", second["seq"]))
        .await;
    assert_eq!(previous["messages"][0]["id"], first["id"]);
    assert_eq!(previous["messages"][0]["silent"], true);
    assert_eq!(previous["hasMore"], false);

    let task = h
        .api
        .post(&format!("{path}/tasks"), json!({"title":"Follow up"}))
        .await;
    let view = h.api.get(&path).await;
    assert!(view["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == task["id"] && t["title"] == "Follow up"));
    assert!(view.get("rooms").is_none());
    let (status, response) = h
        .api
        .call(
            Method::POST,
            "/api/groups/nonexistent-group/tasks",
            Some(json!({"title":"Orphan"})),
        )
        .await;
    assert!(!status.is_success(), "task for missing group: {response}");

    let (status, body) = h
        .api
        .call(Method::PATCH, &path, Some(json!({"remove":[lead]})))
        .await;
    assert!(
        !status.is_success(),
        "removing the lead must be rejected: {body}"
    );
    let updated = h
        .api
        .send(
            Method::PATCH,
            &path,
            json!({"lead":peer, "remove":[lead], "title":"Renamed"}),
        )
        .await;
    assert_eq!(updated["lead"], peer);
    assert_eq!(updated["title"], "Renamed");
    assert!(!updated["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == lead));
    h.stop().await;
}

#[tokio::test]
async fn open_messages_invite_members_and_mentions_target_one_without_dm_leak() {
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let lead = h.api.get("/api/agents/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let peer = bot(&h, "group-peer").await;
    let g = group(&h, &lead, &[&lead, &peer]).await;
    let path = format!("/api/groups/{}", g["id"].as_str().unwrap());
    h.api.turn("desktop", "private-dm-only-secret").await;
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|request| {
        picks(request, &["main"]).or_else(|| {
            request["messages"]
                .to_string()
                .contains("group-only")
                .then(|| "group-only-reply-marker".to_owned())
        })
    }));

    let plain = h
        .api
        .post(
            &format!("{path}/messages"),
            json!({"body":"group-only plain marker"}),
        )
        .await;
    let plain_id = plain["id"].as_str().unwrap();
    let reply = wait_for_reply(&h, &path, plain_id, &lead).await;
    assert_eq!(reply["body"], "group-only-reply-marker");
    let mention = h
        .api
        .post(
            &format!("{path}/messages"),
            json!({"body":"@group-peer group-only mention marker"}),
        )
        .await;
    let mention_id = mention["id"].as_str().unwrap();
    wait_for_reply(&h, &path, mention_id, &peer).await;
    let view = h.api.get(&path).await;
    for (id, target) in [(plain_id, &lead), (mention_id, &peer)] {
        let post = view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap();
        let deliveries = post["deliveries"].as_array().unwrap();
        assert_eq!(deliveries.len(), 1, "{post}");
        assert!(deliveries.iter().any(|d| d["botId"] == *target));
    }
    let leaked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id NOT LIKE 'group:%' AND content LIKE '%group-only % marker%'")
        .fetch_one(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(leaked, 0, "group posts must not enter private transcripts");
    let reply_leaked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id NOT LIKE 'group:%' AND content LIKE '%group-only-reply-marker%'")
        .fetch_one(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(
        reply_leaked, 0,
        "group replies must not enter private transcripts"
    );
    {
        let requests = h.requests.lock().unwrap();
        let group_requests: Vec<_> = requests
            .iter()
            .filter(|r| {
                r["tools"].as_array().is_some_and(|tools| !tools.is_empty())
                    && r["messages"].to_string().contains("group-only")
            })
            .collect();
        assert!(
            group_requests.len() >= 2,
            "both Main and peer must reach the model"
        );
        assert!(
            group_requests
                .iter()
                .all(|r| !r["messages"].to_string().contains("private-dm-only-secret")),
            "private context leaked into group turn"
        );
        for request in group_requests {
            let instructions = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| matches!(m["role"].as_str(), Some("system" | "developer")))
                .filter_map(|m| m["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!instructions.contains("look them up early"));
            assert!(!instructions.contains("Use team_room"));
            assert!(!instructions.contains("When asking the operator to approve"));
            assert!(!instructions.contains("search installed skills"));
            for shared in [chat_prompt!(core.rules), chat_prompt!(core.chat_style)] {
                assert_eq!(
                    instructions.matches(shared).count(),
                    1,
                    "shared rules for Main and peers"
                );
            }
            let hints = instructions
                .matches(rushdino_agent::reply_surface::GROUP_CHAT_HINT)
                .count();
            assert_eq!(hints, 1, "each group turn gets one chat delivery hint");
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn group_tool_respects_membership_and_manage_permissions() {
    use rushdino_agent::runtime_context::ToolExecutionContext;

    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let main = h.api.get("/api/agents/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let peer = bot(&h, "group-peer").await;
    let outsider = bot(&h, "group-outsider").await;
    let g = group(&h, &main, &[&main, &peer]).await;
    let id = g["id"].as_str().unwrap();

    // Exercise the registered tool through the model provider and ordinary Main turn.
    let result = h
        .tool(
            "desktop",
            "group_chat",
            json!({"action":"get", "group_id":id}),
        )
        .await;
    assert!(result.contains("Test group"), "{result}");
    let engine = h.state.engine().unwrap();
    let tool = engine
        .tool_registry()
        .get("group_chat")
        .expect("group_chat tool");
    let ctx = |actor: &str| ToolExecutionContext {
        actor_id: actor.to_owned(),
        desktop_turn: true,
        conversation_id: Some(format!("desktop-peer:{actor}")),
        operator_chat_id: Some(format!("desktop-peer:{actor}")),
        turn: rushdino_agent::caller::Turn::Agent,
        ..Default::default()
    };
    let member = tool
        .execute_with_context(&ctx(&peer), json!({"action":"get", "group_id":id}))
        .await;
    assert!(member.is_ok(), "member should read group: {member:?}");
    let denied = tool
        .execute_with_context(&ctx(&outsider), json!({"action":"get", "group_id":id}))
        .await;
    assert!(denied.is_err(), "non-member read must fail: {denied:?}");
    let denied = tool
        .execute_with_context(
            &ctx(&peer),
            json!({"action":"update", "group_id":id, "title":"Unauthorized"}),
        )
        .await;
    assert!(denied.is_err(), "non-lead update must fail: {denied:?}");
    let mut assignment = ToolExecutionContext {
        actor_id: peer.clone(),
        conversation_id: Some("inbox:peer".into()),
        ..Default::default()
    };
    let create = json!({"action":"create","title":"Shared work","members":[main]});
    assert!(tool
        .execute_with_context(&assignment, create.clone())
        .await
        .is_err());
    assignment.internal_peer_assignment = true;
    assert!(tool
        .execute_with_context(&assignment, create.clone())
        .await
        .is_ok());
    assert!(tool
        .execute_with_context(
            &assignment,
            json!({"action":"create_task","group_id":id,"title":"not allowed"})
        )
        .await
        .is_err());
    assignment.delegation_depth = 1;
    assert!(tool
        .execute_with_context(&assignment, create)
        .await
        .is_err());
    let other = group(&h, &main, &[&main, &peer]).await;
    let group_ctx = ToolExecutionContext {
        actor_id: peer.clone(),
        conversation_id: Some(format!("group:{id}:{peer}")),
        turn: rushdino_agent::caller::Turn::Agent,
        ..Default::default()
    };
    let denied = tool
        .execute_with_context(&group_ctx, json!({"action":"get", "group_id":other["id"]}))
        .await;
    assert!(
        denied.is_err(),
        "group turn must not access another group: {denied:?}"
    );
    assert_eq!(
        h.api.get(&format!("/api/groups/{id}")).await["group"]["title"],
        "Test group"
    );
    h.stop().await;
}

#[tokio::test]
async fn main_can_create_manage_post_and_add_task_with_group_tool() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let peer = bot(&h, "group-peer").await;
    let result = h
        .tool(
            "desktop",
            "group_chat",
            json!({
                "action":"create", "title":"Tool group", "members":[peer]
            }),
        )
        .await;
    assert!(result.contains("Tool group"), "{result}");
    let groups = h.api.get("/api/groups").await;
    let id = groups["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["title"] == "Tool group")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let update = h
        .tool(
            "desktop",
            "group_chat",
            json!({"action":"update", "group_id":id, "title":"Tool renamed"}),
        )
        .await;
    assert!(update.contains("Tool renamed"), "{update}");
    let post = h
        .tool(
            "desktop",
            "group_chat",
            json!({"action":"send_message", "group_id":id, "body":"tool note"}),
        )
        .await;
    assert!(post.contains("tool note"), "{post}");
    let task = h
        .tool(
            "desktop",
            "group_chat",
            json!({"action":"create_task", "group_id":id, "title":"Tool task"}),
        )
        .await;
    assert!(task.contains("Tool task"), "{task}");
    let view = h.api.get(&format!("/api/groups/{id}")).await;
    assert_eq!(view["group"]["title"], "Tool renamed");
    let note = view["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["body"] == "tool note")
        .unwrap();
    assert_eq!(note["deliveries"][0]["botId"], peer);
    assert!(view["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["title"] == "Tool task"));
    h.stop().await;
}

#[tokio::test]
async fn assigned_member_can_consult_a_peer_without_an_operator_post() {
    use crate::support::text_of;
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let author = bot(&h, "card-author").await;
    let author_marker = format!("(member ID {author})");
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |request| {
        request["messages"]
            .to_string()
            .contains(&author_marker)
            .then(|| "[NO_REPLY]".to_owned())
    }));
    let peer = bot(&h, "card-reviewer").await;
    let g = group(&h, &author, &[&author, &peer]).await;
    let path = format!("/api/groups/{}", g["id"].as_str().unwrap());
    let task = h
        .api
        .post(
            &format!("{path}/tasks"),
            json!({"title":"card-consultation-trigger"}),
        )
        .await;
    assert_eq!(h.api.get(&path).await["messages"], json!([]));
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let messages = request["messages"].as_array()?;
        let tools = request["tools"].as_array()?;
        let user = messages.iter().rposition(|m| m["role"] == "user")?;
        if tools.is_empty() || !text_of(&messages[user]).contains("card-consultation-trigger") {
            return None;
        }
        if messages[user + 1..]
            .iter()
            .any(|m| m["tool_calls"][0]["function"]["name"] == "group_chat")
        {
            return None;
        }
        if tools.iter().any(|t| t["function"]["name"] == "group_chat") {
            return Some(
                json!({"tool":"group_chat","args":{"action":"send_message","body":"@card-reviewer Can you check the layout?"}}),
            );
        }
        (user + 1 == messages.len())
            .then(|| json!({"tool":"tool_search","args":{"query":"group_chat"}}))
    }));
    let outsider = bot(&h, "other-reviewer").await;
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{}/dispatch", task["id"].as_str().unwrap()),
            Some(json!({"agentId":outsider})),
        )
        .await;
    assert!(!status.is_success());
    let leaked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE to_agent=? AND content LIKE '%card-consultation-trigger%'")
        .bind(&outsider).fetch_one(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(leaked, 0, "rejected dispatch must not queue a brief");
    let dispatched = h
        .api
        .post(
            &format!("/api/tasks/{}/dispatch", task["id"].as_str().unwrap()),
            json!({"agentId":author}),
        )
        .await;
    let receipt = dispatched["messageId"].as_str().expect("inbox delivery");
    let dms: i64 = sqlx::query_scalar("SELECT count(*) FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.source IN ('desktop','desktop_peer') AND m.content LIKE '%card-consultation-trigger%'")
        .fetch_one(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(dms, 0, "group assignment must not appear as an operator DM");
    let deadline = Instant::now() + Duration::from_secs(30);
    let post = loop {
        let view = h.api.get(&path).await;
        if let Some(post) = view["messages"].as_array().unwrap().first() {
            break post.clone();
        }
        if Instant::now() >= deadline {
            let status: String = sqlx::query_scalar("SELECT state FROM agent_messages WHERE id=?")
                .bind(receipt)
                .fetch_one(h.state.pool().as_ref())
                .await
                .unwrap();
            let diagnostics: Vec<_> = h
                .requests
                .lock()
                .unwrap()
                .iter()
                .map(|req| {
                    let text = req["messages"].to_string();
                    (
                        text.contains("card-consultation-trigger"),
                        text.contains("Omit group_id"),
                        req["tools"].as_array().is_some_and(|ts| {
                            ts.iter().any(|t| t["function"]["name"] == "group_chat")
                        }),
                        req["messages"]
                            .as_array()
                            .and_then(|ms| ms.last())
                            .filter(|m| m["role"] == "tool")
                            .map(text_of),
                    )
                })
                .collect();
            panic!("card delivery {status}, provider input (card, guidance, tool, result) {diagnostics:?}");
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    assert_eq!(post["author"], author);
    assert_eq!(post["body"], "@card-reviewer Can you check the layout?");
    assert_eq!(post["deliveries"][0]["botId"], peer);
    let reply = wait_for_reply(&h, &path, post["id"].as_str().unwrap(), &peer).await;
    assert_eq!(reply["body"], "done");
    assert_eq!(
        h.api.get(&path).await["messages"].as_array().unwrap().len(),
        2
    );
    let tool = h
        .state
        .engine()
        .unwrap()
        .tool_registry()
        .get("group_chat")
        .unwrap();
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: peer.clone(),
        conversation_id: Some(format!("group:{}:{peer}", g["id"].as_str().unwrap())),
        turn: rushdino_agent::caller::Turn::Agent,
        ..Default::default()
    };
    // A group turn speaks in its own group only.
    let other = group(&h, &peer, &[&author, &peer]).await;
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"action":"send_message","group_id":other["id"],"body":"@card-author restart"})
        )
        .await
        .is_err());
    h.stop().await;
}

#[tokio::test]
async fn completion_is_limited_to_the_active_group_card_and_assignee() {
    use rushdino_agent::{
        agent_message_store::SendMessageOptions, runtime_context::ToolExecutionContext,
        AgentMessageState, AgentMessageStore, BotTaskStore,
    };

    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let worker = bot(&h, "card-worker").await;
    let peer = bot(&h, "card-peer").await;
    let g = group(&h, &worker, &[&worker, &peer]).await;
    let other = group(&h, &worker, &[&worker, &peer]).await;
    let card = h
        .api
        .post(
            &format!("/api/groups/{}/tasks", g["id"].as_str().unwrap()),
            json!({"title":"Check the result"}),
        )
        .await;
    let id = card["id"].as_str().unwrap();
    let delivery = AgentMessageStore::new(h.state.pool())
        .send_board_task(
            id,
            SendMessageOptions {
                from: "operator".into(),
                to: worker.clone(),
                content: "Check the result".into(),
                state: AgentMessageState::Processing,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let tool = h
        .state
        .engine()
        .unwrap()
        .tool_registry()
        .get("group_chat")
        .unwrap();
    let ctx = |actor: &str| ToolExecutionContext {
        actor_id: actor.into(),
        group_task_receipt: Some(delivery.id.clone()),
        turn: rushdino_agent::caller::Turn::Agent,
        ..Default::default()
    };
    let args = json!({"action":"complete_task","status":"done","body":"Checked the result"});
    let mut wrong_group = args.clone();
    wrong_group["group_id"] = other["id"].clone();
    assert!(tool
        .execute_with_context(&ctx(&worker), wrong_group)
        .await
        .is_err());
    assert!(tool
        .execute_with_context(&ctx(&peer), args.clone())
        .await
        .is_err());
    let tasks = BotTaskStore::new(h.state.pool());
    assert!(tasks.notes(id).await.unwrap().is_empty());
    // Nothing was said of what was checked: it comes back once, then the word is enough.
    let back = tool.execute_with_context(&ctx(&worker), args.clone()).await;
    assert!(back.unwrap_err().to_string().contains("`checked`"));
    assert!(tasks.notes(id).await.unwrap().is_empty());
    let mut args = args;
    args["checked"] = json!("Added the column up again: 420, as in the source");
    tool.execute_with_context(&ctx(&worker), args.clone())
        .await
        .unwrap();
    assert!(tool
        .execute_with_context(&ctx(&worker), args)
        .await
        .is_err());
    let notes = tasks.notes(id).await.unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0]
        .body
        .ends_with("Checked: Added the column up again: 420, as in the source"));
    assert_eq!(
        tasks.get(id).await.unwrap().unwrap().status.as_str(),
        "completed"
    );
    h.stop().await;
}

#[tokio::test]
async fn member_opens_chat_and_peers_can_answer_or_pass_without_an_operator_post_or_task() {
    use rushdino_agent::runtime_context::ToolExecutionContext;
    use std::sync::Arc;
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let owner = bot(&h, "ops").await;
    let analyst = bot(&h, "stock").await;
    let writer = bot(&h, "comms").await;
    let marker = format!("(member ID {analyst})");
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |request| {
        if let Some(picked) = picks(request, &["stock", "comms"]) {
            return Some(picked);
        }
        let messages = request["messages"].to_string();
        messages.contains("(member ID ").then(|| {
            if messages.contains(&marker) {
                "We have 12 available."
            } else {
                "[NO_REPLY]"
            }
            .to_owned()
        })
    }));
    let engine = h.state.engine().unwrap();
    let tool = engine.tool_registry().get("group_chat").unwrap();
    let ctx = ToolExecutionContext {
        actor_id: owner.clone(),
        conversation_id: Some("inbox:ops".into()),
        internal_peer_assignment: true,
        tool_call_id: Some("opening".into()),
        ..Default::default()
    };
    tool.execute_with_context(
        &ctx,
        json!({"action":"create","title":"Stock check","members":[analyst,writer]}),
    )
    .await
    .unwrap();
    let groups = h.api.get("/api/groups").await;
    let id = groups["items"][0]["id"].as_str().unwrap();
    let path = format!("/api/groups/{id}");
    let send = json!({"action":"send_message","group_id":id,"body":"What is available?"});
    tool.execute_with_context(&ctx, send.clone()).await.unwrap();
    tool.execute_with_context(&ctx, send).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let view = loop {
        let view = h.api.get(&path).await;
        let messages = view["messages"].as_array().unwrap();
        let deliveries: Vec<_> = messages
            .iter()
            .flat_map(|m| m["deliveries"].as_array().unwrap())
            .collect();
        if deliveries.len() >= 3 && deliveries.iter().all(|d| d["state"] == "processed") {
            break view;
        }
        assert!(Instant::now() < deadline, "incomplete deliveries: {view}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(view["tasks"], json!([]));
    let messages = view["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{view}");
    assert_eq!(messages[0]["author"], owner);
    assert_eq!(messages[1]["author"], analyst);
    assert_eq!(messages[1]["body"], "We have 12 available.");
    assert_eq!(messages[1]["parentId"], messages[0]["id"]);
    h.stop().await;
}
