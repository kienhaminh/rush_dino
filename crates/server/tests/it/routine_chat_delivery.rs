use std::sync::Arc;

use serde_json::{json, Value};

use crate::support::{server::wait_until, tool_llm::ToolHarness};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn routines_deliver_only_useful_results_to_the_original_chat() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let scout = h.api.post("/api/bots", json!({"name":"scout", "description":"Scout", "systemPrompt":"Report findings", "inboxEnabled":true, "greet":false, "create":true})).await;
    let scout_id = scout["id"].as_str().expect("created bot UUID").to_owned();
    let chat = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let chat_id = chat["id"].as_str().unwrap().to_owned();
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let other_id = other["id"].as_str().unwrap().to_owned();
    let mut ids = Vec::new();
    let mut probe_ids = Vec::new();
    // The harness submits session turns as Main. Use Scout's own operator turn
    // for its routines, keeping the same session as the delivery destination.
    let routines = h
        .state
        .engine()
        .unwrap()
        .tool_registry()
        .get("routines")
        .unwrap();
    let scout_turn = rushdino_agent::ToolExecutionContext {
        actor_id: scout_id.clone(),
        conversation_id: Some(chat_id.clone()),
        turn: rushdino_agent::caller::TurnAuthority::Operator,
        desktop_turn: true,
        ..Default::default()
    };
    for agent in ["main", "scout"] {
        for (name, prompt, targets) in [
            ("check", "Check the marker.".to_owned(), &mut ids),
            ("provisional", format!("probe-{agent}"), &mut probe_ids),
        ] {
            let args = json!({
                "action":"create", "name":format!("{agent} {name}"),
                "prompt":prompt, "interval_secs":3600, "quiet_if_empty":true
            });
            let result = if agent == "main" {
                h.tool(&chat_id, "routines", args).await
            } else {
                routines
                    .execute_with_context(&scout_turn, args)
                    .await
                    .unwrap()
            };
            let item: Value = serde_json::from_str(&result)
                .unwrap_or_else(|err| panic!("{agent} routine creation failed: {err}: {result}"));
            assert_eq!(item["origin_chat_id"], chat_id);
            if agent == "scout" {
                assert_eq!(item["agent_id"], scout_id);
            }
            targets.push(item["id"].as_str().unwrap().to_owned());
        }
    }
    let pool = h.state.pool();
    let other_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=?")
            .bind(&other_id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|_| Some("Useful routine finding".into())));
    for id in &ids {
        h.api
            .post(&format!("/api/routines/{id}/run"), json!({}))
            .await;
        wait_until("useful routine", || async {
            let row: Option<(String, Option<String>)> = sqlx::query_as("SELECT status,error FROM routine_runs WHERE loop_id=? ORDER BY started_at DESC LIMIT 1").bind(id).fetch_optional(pool.as_ref()).await.unwrap();
            if let Some((status, error)) = row {
                assert_ne!(status, "failed", "routine failed: {error:?}");
                assert_ne!(status, "blocked", "routine blocked: {error:?}");
                (status == "completed").then_some(())
            } else { None }
        }).await;
    }
    let useful: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=? AND content='Useful routine finding'").bind(&chat_id).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(useful, 2);
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|_| Some("[NO_UPDATE]".into())));
    let bus = h.state.runtime.live_stream_bus();
    let (mut origin_stream, _) = bus.subscribe(&chat_id);
    let (mut other_stream, _) = bus.subscribe(&other_id);
    for id in &ids {
        let barrier = h.llm.pause_request_containing("Check the marker.");
        let dispatched = h
            .api
            .post(&format!("/api/routines/{id}/run"), json!({}))
            .await;
        barrier.wait_for_request().await;
        let receipt = dispatched["message"]["id"].as_str().unwrap();
        let (mut source_stream, _) = bus.subscribe(&format!("routine:{receipt}"));
        sqlx::query("UPDATE routines SET quiet_if_empty=0 WHERE id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        barrier.release();
        wait_until("quiet routine", || async {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM routine_runs WHERE loop_id=? AND status='quiet'",
            )
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            (count == 1).then_some(())
        })
        .await;
        sqlx::query("UPDATE routines SET quiet_if_empty=1 WHERE id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        assert!(
            matches!(
                source_stream.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ),
            "quiet run streamed from its execution conversation"
        );
    }
    for id in &ids {
        let runs = wait_until("routine run history usage and traces", || async {
            let history = h.api.get(&format!("/api/routines/{id}/runs")).await;
            let runs = history["items"].as_array()?;
            (runs.len() == 2
                && runs.iter().all(|run| {
                    run["runId"].is_string()
                        && run["traceId"].is_string()
                        && run["usage"].is_object()
                }))
            .then_some(runs.clone())
        })
        .await;
        assert!(runs.iter().any(|run| run["status"] == "completed"));
        assert!(runs.iter().any(|run| run["status"] == "quiet"));
        for run in runs {
            let receipt = run["messageId"].as_str().unwrap();
            let run_id = run["runId"].as_str().unwrap();
            let trace_id = run["traceId"].as_str().unwrap();
            let conversation = format!("routine:{receipt}");
            let actual_run: String = sqlx::query_scalar(
                "SELECT id FROM runtime_runs WHERE id=? AND conversation_id=? AND source='routine'",
            )
            .bind(run_id)
            .bind(&conversation)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            assert_eq!(run_id, actual_run);
            let actual_trace: String = sqlx::query_scalar("SELECT trace_id FROM trace_spans WHERE conversation_id=? AND trace_id=? AND parent_span_id IS NULL AND kind='request' LIMIT 1")
                .bind(&conversation).bind(trace_id).fetch_one(pool.as_ref()).await.unwrap();
            assert_eq!(trace_id, actual_trace);
            assert_eq!(
                run["usage"],
                json!({"promptTokens":12,"completionTokens":3,"totalTokens":15})
            );
        }
    }
    // Stored metrics may be estimates. If the trace says a call had no provider-reported
    // usage, history must not present those metric numbers as reported usage.
    let history = h.api.get(&format!("/api/routines/{}/runs", ids[0])).await;
    let first = &history["items"][0];
    let receipt = first["messageId"].as_str().unwrap().to_owned();
    let trace = first["traceId"].as_str().unwrap();
    let changed = sqlx::query("UPDATE trace_spans SET attributes_json=json_set(attributes_json, '$.breakdownScaled', json('false')) WHERE trace_id=? AND kind='llm_call' AND status='ok'")
        .bind(trace).execute(pool.as_ref()).await.unwrap();
    assert!(changed.rows_affected() > 0);
    let history = h.api.get(&format!("/api/routines/{}/runs", ids[0])).await;
    let run = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["messageId"] == receipt)
        .unwrap();
    assert!(
        run["usage"].is_null(),
        "estimated usage must stay unavailable: {run}"
    );
    assert!(
        matches!(
            origin_stream.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ),
        "quiet result streamed to the originating chat"
    );
    assert!(
        matches!(
            other_stream.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ),
        "quiet result streamed to a different chat"
    );
    let leaked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id IN (?,?) AND content LIKE '%[NO_UPDATE]%'").bind(&chat_id).bind(&other_id).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(leaked, 0);
    let other_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=?")
            .bind(&other_id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(other_before, other_after);
    let notifications: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_notifications WHERE run_id IN (SELECT id FROM runtime_runs WHERE source='routine')").fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(notifications, 0);
    // Provisional turns cannot escape by waking another bot, starting a process,
    // dispatching Board work, publishing a channel message or prompting the operator.
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let messages = request["messages"].as_array()?;
        let text = messages
            .iter()
            .filter_map(|m| m["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let target = if text.contains("probe-main") {
            "scout"
        } else if text.contains("probe-scout") {
            "main"
        } else {
            return None;
        };
        let prior = messages.iter().filter(|m| m["role"] == "tool").count();
        let calls = [
            json!({"tool":"message_bot", "args":{"to":target, "content":"provisional escape"}}),
            json!({"tool":"group_chat", "args":{"action":"create", "title":"escape", "members":[target]}}),
            json!({"tool":"bash", "args":{"process":{"action":"start"}, "command":"true"}}),
            json!({"tool":"bash", "args":{"async_after_ms":1, "command":"true"}}),
            json!({"tool":"channel_send", "args":{"channel_id":"missing", "text":"provisional escape"}}),
            json!({"tool":"send_user", "args":{"text":"provisional escape"}}),
            json!({"tool":"request_user_input", "args":{"prompt":"provisional escape", "choices":["Yes", "No"]}}),
        ];
        calls.get(prior).cloned()
    }));
    for id in &probe_ids {
        h.api
            .post(&format!("/api/routines/{id}/run"), json!({}))
            .await;
        wait_until("quiet routine with rejected handoffs", || async {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM routine_runs WHERE loop_id=? AND status='quiet'",
            )
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            (count == 1).then_some(())
        })
        .await;
    }
    *h.llm.tool_responder.lock().unwrap() = None;
    let escaped: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bot_messages WHERE content='provisional escape'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(escaped, 0);
    let notifications: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM user_notifications WHERE text='provisional escape'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(notifications, 0);
    {
        let requests = h.llm.requests.lock().unwrap();
        for marker in ["probe-main", "probe-scout"] {
            let last = requests
                .iter()
                .rev()
                .find(|request| request.to_string().contains(marker))
                .unwrap();
            let tools = last["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "tool")
                .collect::<Vec<_>>();
            assert_eq!(tools.len(), 7, "{marker}: {last}");
            for tool in tools {
                assert!(
                    tool["content"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("unavailable"),
                    "{tool}"
                );
            }
        }
    }
    // Losing the origin while the model fails is blocked, too, without a fallback.
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|_| Some("Result after deletion".into())));
    let barrier = h.llm.pause_request_containing("Check the marker.");
    let failed_run = h
        .api
        .post(&format!("/api/routines/{}/run", ids[0]), json!({}))
        .await;
    let failed_receipt = failed_run["message"]["id"].as_str().unwrap().to_owned();
    barrier.wait_for_request().await;
    let system_marker = {
        let requests = h.llm.requests.lock().unwrap();
        let request = requests
            .iter()
            .rev()
            .find(|request| request.to_string().contains("Check the marker."))
            .unwrap();
        let system = request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
            .and_then(|message| message["content"].as_str())
            .unwrap();
        system.chars().take(40).collect::<String>()
    };
    *h.llm.rate_limit_system_with.lock().unwrap() = Some(system_marker);
    sqlx::query("DELETE FROM conversations WHERE id=?")
        .bind(&chat_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    h.llm
        .fail_next_reply
        .store(true, std::sync::atomic::Ordering::SeqCst);
    barrier.release();
    for (index, id) in ids.iter().enumerate() {
        if index != 0 {
            h.api
                .post(&format!("/api/routines/{id}/run"), json!({}))
                .await;
        }
        wait_until("blocked routine", || async {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM routine_runs WHERE loop_id=? AND status='blocked'",
            )
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            (count == 1).then_some(())
        })
        .await;
    }
    let failed_state: String = sqlx::query_scalar(
        "SELECT state FROM runtime_runs WHERE conversation_id=? ORDER BY created_at DESC LIMIT 1",
    )
    .bind(format!("routine:{failed_receipt}"))
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        failed_state, "failed",
        "the disappearing-origin case must exercise a model failure"
    );
    for (index, id) in ids.iter().enumerate() {
        let history = h.api.get(&format!("/api/routines/{id}/runs")).await;
        let blocked = history["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|run| run["status"] == "blocked")
            .unwrap();
        assert!(
            blocked["usage"].is_null(),
            "failed or unstarted runs have no invented usage: {blocked}"
        );
        if index == 0 {
            assert!(
                blocked["runId"].is_string(),
                "the model was started: {blocked}"
            );
        } else {
            assert!(
                blocked["runId"].is_null() && blocked["traceId"].is_null(),
                "the peer was blocked before execution: {blocked}"
            );
        }
    }
    *h.llm.rate_limit_system_with.lock().unwrap() = None;
    let misdelivered: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE content='Result after deletion'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    // The isolated routine transcript can contain the model output; no public chat can.
    let public: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.content='Result after deletion' AND c.source IN ('desktop','session','desktop_peer')").fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(
        public, 0,
        "{misdelivered} total copies including private transcripts"
    );
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let messages = request["messages"].as_array()?;
        if messages.iter().any(|m| {
            m["content"]
                .as_str()
                .is_some_and(|s| s.contains("Legacy check"))
        }) && !messages.iter().any(|m| m["role"] == "tool")
        {
            Some(json!({"tool":"send_user", "args":{"text":"legacy progress"}}))
        } else {
            None
        }
    }));
    // With no origin, both bots return a deliverable to the operator inbox.
    // Neither bot can infer a public chat from its identity.
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    for (bot, prompt) in [(&main_id, "Legacy check"), (&scout_id, "Legacy peer check")] {
        let legacy = h
            .api
            .post(
                "/api/routines",
                json!({
                    "agentId":bot, "name":prompt, "prompt":prompt,
                    "intervalSecs":3600, "quietIfEmpty":false
                }),
            )
            .await;
        let id = legacy["id"].as_str().unwrap();
        let dispatched = h
            .api
            .post(&format!("/api/routines/{id}/run"), json!({}))
            .await;
        let receipt = dispatched["message"]["id"].as_str().unwrap();
        wait_until("originless routine operator delivery", || async {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM bot_messages WHERE from_agent=? AND to_agent='operator' \
                 AND reply_to_message_id=? AND root_chat_conversation_id IS NULL \
                 AND content='Result after deletion'",
            )
            .bind(bot)
            .bind(receipt)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            (count == 1).then_some(())
        })
        .await;
        if bot == &main_id {
            let progress: Vec<String> = sqlx::query_scalar(
                "SELECT conversation_id FROM user_notifications WHERE text='legacy progress'",
            )
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
            assert_eq!(progress, vec![format!("routine:{receipt}")]);
        }
    }
    *h.llm.tool_responder.lock().unwrap() = None;
    let leaked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages m JOIN conversations c ON c.id=m.conversation_id \
         WHERE m.content='Result after deletion' AND c.source IN ('desktop','session','desktop_peer')",
    ).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(
        leaked, 0,
        "originless routines must not fall back to a public chat"
    );
    h.stop().await;
}
