use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::tool_llm::ToolHarness;

async fn snapshot(h: &ToolHarness) -> Value {
    h.api.get("/api/conversations/desktop/updates").await
}

async fn delta(h: &ToolHarness, cursor: &Value) -> Value {
    h.api
        .get(&format!(
            "/api/conversations/desktop/updates?cursor={}",
            cursor.as_str().unwrap()
        ))
        .await
}

fn ids(entries: &Value) -> Vec<String> {
    entries
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["message"]["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn bounded_pages_preserve_exact_display_order_and_idle_polls_are_empty() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for n in 0..1203 {
        // IDs sort against insertion order; fractional seconds must not collapse.
        let stamp = match n % 3 {
            0 => "2026-11-14T00:00:00.000002+00:00",
            1 => "2026-11-14T00:00:00.000001+00:00",
            _ => "2026-11-14T00:00:00.000003+00:00",
        };
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES(?,'desktop','user',?,?)")
            .bind(format!("m-{:04}", 1500-n)).bind(format!("body-{n}")).bind(stamp)
            .execute(&mut *tx).await.unwrap();
    }
    for n in 0..4 {
        sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?,'desktop','unlinked','progress','same text','2026-11-14T00:00:00.000002+00:00')")
            .bind(format!("n-{}", 10-n)).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let expected = h.api.get("/api/conversations/desktop").await;
    let expected_ids: Vec<_> = expected["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_owned())
        .collect();
    let first = snapshot(&h).await;
    assert_eq!(first["kind"], "snapshot");
    assert_eq!(first["messages"].as_array().unwrap().len(), 100);
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            first["olderCursor"].as_str().unwrap()
        ),
    )
    .await;
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/messages?before={}",
            first["cursor"].as_str().unwrap()
        ),
    )
    .await;
    let mut all = ids(&first["messages"]);
    let mut older = first["olderCursor"].clone();
    while let Some(cursor) = older.as_str() {
        let page = h
            .api
            .get(&format!(
                "/api/conversations/desktop/messages?before={cursor}&limit=400"
            ))
            .await;
        assert!(page["messages"].as_array().unwrap().len() <= 200);
        let mut page_ids = ids(&page["messages"]);
        page_ids.extend(all);
        all = page_ids;
        older = page["olderCursor"].clone();
    }
    assert_eq!(all, expected_ids);
    for _ in 0..3 {
        let idle = delta(&h, &first["cursor"]).await;
        assert_eq!(idle["upserts"], json!([]));
        assert_eq!(idle["removedMessageIds"], json!([]));
        assert_eq!(idle["runUpserts"], json!([]));
        assert!(idle.get("state").is_none(), "{idle}");
        assert_eq!(idle["cursor"], first["cursor"]);
    }
    h.stop().await;
}

#[tokio::test]
async fn deltas_cover_late_traces_final_linking_unlinking_and_deletion() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES('note','desktop','run','progress','Done','2026-11-14T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let first = snapshot(&h).await;
    assert_eq!(ids(&first["messages"]), ["notification:note"]);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('final','desktop','assistant','Done','2026-11-14T00:00:01Z')")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE user_notifications SET final_message_id='final' WHERE id='note'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let linked = delta(&h, &first["cursor"]).await;
    assert_eq!(ids(&linked["upserts"]), ["notification:note"]);
    assert_eq!(linked["removedMessageIds"], json!(["final"]));
    sqlx::query("INSERT INTO trace_message_links(message_id,conversation_id,trace_id,created_at) VALUES('notification:note','desktop','late-trace','now')")
        .execute(&*pool).await.unwrap();
    let traced = delta(&h, &linked["cursor"]).await;
    assert_eq!(traced["upserts"][0]["message"]["traceId"], "late-trace");
    sqlx::query("DELETE FROM trace_message_links WHERE message_id='notification:note'")
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("UPDATE user_notifications SET final_message_id=NULL WHERE id='note'")
        .execute(&*pool)
        .await
        .unwrap();
    let unlinked = delta(&h, &traced["cursor"]).await;
    assert_eq!(ids(&unlinked["upserts"]), ["notification:note", "final"]);
    assert!(unlinked["upserts"][0]["message"]["traceId"].is_null());
    sqlx::query("UPDATE user_notifications SET final_message_id='final' WHERE id='note'")
        .execute(&*pool)
        .await
        .unwrap();
    let relinked = delta(&h, &unlinked["cursor"]).await;
    sqlx::query("DELETE FROM user_notifications WHERE id='note'")
        .execute(&*pool)
        .await
        .unwrap();
    let deleted = delta(&h, &relinked["cursor"]).await;
    assert_eq!(deleted["removedMessageIds"], json!(["notification:note"]));
    assert_eq!(ids(&deleted["upserts"]), ["final"]);
    h.stop().await;
}

fn question_payload() -> rushdino_agent::InputRequestPayload {
    serde_json::from_value(json!({
        "spec": {"version":1,"columns":1,"kind":"question","title":"Choose a target","fields":[{"name":"reply","label":"Reply","type":"text"}],"sections":[]}
    })).unwrap()
}

async fn wait_until_pending(
    gate: &rushdino_server::input_request_gate::InputRequestGate,
    id: &str,
) {
    for _ in 0..2000 {
        if gate.has_pending(id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("timed out waiting for pending input request '{id}'");
}

#[tokio::test]
async fn input_only_changes_and_cancelled_waiters_replace_pending_state() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let gate = h.state.input_gate.clone();
    let mut cursor = snapshot(&h).await["cursor"].clone();
    for abort in [false, true] {
        let requester = gate.clone();
        let request_id = uuid::Uuid::new_v4().to_string();
        let waiter = tokio::spawn({
            let request_id = request_id.clone();
            async move {
                requester
                    .request_input_as(
                        request_id,
                        "poll-questions",
                        "desktop",
                        None,
                        question_payload(),
                    )
                    .await
            }
        });
        wait_until_pending(&gate, &request_id).await;
        let opened = delta(&h, &cursor).await;
        assert_eq!(
            opened["state"]["pendingInputRequests"][0]["requestId"],
            request_id
        );
        assert_eq!(opened["upserts"], json!([]));
        cursor = opened["cursor"].clone();
        if abort {
            waiter.abort();
            assert!(waiter.await.unwrap_err().is_cancelled());
        } else {
            gate.resolve(&request_id, rushdino_agent::InputRequestResult::cancelled())
                .unwrap();
            waiter.await.unwrap().unwrap();
        }
        let closed = delta(&h, &cursor).await;
        assert_eq!(closed["state"]["pendingInputRequests"], json!([]));
        assert_ne!(closed["cursor"], cursor);
        cursor = closed["cursor"].clone();
    }
    h.stop().await;
}

#[tokio::test]
async fn run_approval_and_metrics_state_stays_current_without_a_closing_message() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    let gate = h.state.input_gate.clone();
    let first = snapshot(&h).await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at,started_at,trace_id) VALUES('r','assistant','awaiting_input','desktop','Work','openai','gpt-6.1-terra','2026-11-14T00:00:00Z','2026-11-14T00:00:00Z','2026-11-14T00:00:00Z','root-trace')")
        .execute(&*pool).await.unwrap();
    let requester = gate.clone();
    let waiter = tokio::spawn(async move {
        requester
            .request_input_as(
                "approval".into(),
                "desktop",
                "desktop",
                Some("r"),
                question_payload(),
            )
            .await
    });
    wait_until_pending(&gate, "approval").await;
    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES('p','desktop','r','progress','Working','2026-11-14T00:00:01Z')")
        .execute(&*pool).await.unwrap();
    let running = delta(&h, &first["cursor"]).await;
    assert_eq!(running["runUpserts"][0]["state"], "awaiting_input");
    assert_eq!(running["state"]["activeRun"]["id"], "r");
    assert_eq!(
        running["state"]["pendingInputRequests"][0]["requestId"],
        "approval"
    );
    assert_eq!(running["upserts"][0]["message"]["traceId"], "root-trace");
    gate.resolve(
        "approval",
        rushdino_agent::InputRequestResult::submitted(json!({})),
    )
    .unwrap();
    let _ = waiter.await.unwrap().unwrap();
    let answered = delta(&h, &running["cursor"]).await;
    assert_eq!(answered["state"]["pendingInputRequests"], json!([]));
    sqlx::query("INSERT INTO usage_metrics(id,conversation_id,provider,model,prompt_tokens,completion_tokens,total_tokens,cache_read_tokens,cache_write_tokens,context_tokens,created_at) VALUES('u','desktop','openai','gpt-6.1-terra',713,29,742,513,17,997,'2026-11-14T00:00:02Z')")
        .execute(&*pool).await.unwrap();
    sqlx::query("UPDATE runtime_runs SET state='completed',completed_at='2026-11-14T00:00:03.125Z',trace_id='changed-trace' WHERE id='r'")
        .execute(&*pool).await.unwrap();
    let completed = delta(&h, &answered["cursor"]).await;
    assert_eq!(completed["runUpserts"][0]["state"], "completed");
    assert!(completed["state"]["activeRun"].is_null());
    assert_eq!(completed["state"]["latestMetrics"]["responseTimeMs"], 3125);
    assert_eq!(completed["state"]["latestMetrics"]["promptTokens"], 713);
    assert_eq!(completed["state"]["latestMetrics"]["cacheReadTokens"], 513);
    assert_eq!(completed["state"]["latestMetrics"]["cacheWriteTokens"], 17);
    assert_eq!(completed["state"]["latestMetrics"]["contextTokens"], 997);
    assert_eq!(ids(&completed["upserts"]), ["notification:p"]);
    assert_eq!(
        completed["upserts"][0]["message"]["traceId"],
        "changed-trace"
    );
    sqlx::query(
        "UPDATE conversations SET context_compacted_at='2026-11-14T00:00:03.5Z' WHERE id='desktop'",
    )
    .execute(&*pool)
    .await
    .unwrap();
    let compacted = delta(&h, &completed["cursor"]).await;
    assert_eq!(
        compacted["state"]["latestMetrics"]["compactedAt"],
        "2026-11-14T00:00:03.5Z"
    );
    assert_eq!(compacted["upserts"], json!([]));
    sqlx::query("DELETE FROM runtime_runs WHERE id='r'")
        .execute(&*pool)
        .await
        .unwrap();
    let deleted = delta(&h, &compacted["cursor"]).await;
    assert_eq!(deleted["removedRunIds"], json!(["r"]));
    assert!(deleted["upserts"][0]["message"]["traceId"].is_null());
    assert!(deleted["state"]["latestMetrics"]["responseTimeMs"].is_null());
    sqlx::query("DELETE FROM usage_metrics WHERE id='u'")
        .execute(&*pool)
        .await
        .unwrap();
    let no_usage = delta(&h, &deleted["cursor"]).await;
    assert!(no_usage["state"]["latestMetrics"].is_null());
    h.stop().await;
}

async fn resync(h: &ToolHarness, path: &str) {
    let (status, body) = h.api.call(Method::GET, path, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conversation_resync_required");
}

#[tokio::test]
async fn cursors_are_owned_expire_and_reset_even_without_messages() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/conversations",
            Some(json!({"source": "mobile"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"],
        "validation error: operator conversations must use the desktop or session source"
    );
    let first = snapshot(&h).await;
    let cursor = first["cursor"].as_str().unwrap();
    let (body, _) = cursor.rsplit_once('.').unwrap();
    let mut future: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).unwrap()).unwrap();
    future["db_sequence"] = json!(i64::MAX);
    let future_body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&future).unwrap());
    let signature = rushdino_security::auth_hmac::compute_hmac(
        h.state.hmac_secret_for_tests(),
        &format!("conversation_cursor.{future_body}"),
    );
    resync(
        &h,
        &format!("/api/conversations/desktop/updates?cursor={future_body}.{signature}"),
    )
    .await;
    let mut tampered = cursor.to_owned();
    let last = tampered.pop().unwrap();
    tampered.push(if last == 'A' { 'B' } else { 'A' });
    resync(
        &h,
        &format!("/api/conversations/desktop/updates?cursor={tampered}"),
    )
    .await;
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    resync(
        &h,
        &format!(
            "/api/conversations/{}/updates?cursor={cursor}",
            other["id"].as_str().unwrap()
        ),
    )
    .await;
    sqlx::query("INSERT INTO conversations(id,title,source,owner_id,created_at,updated_at) VALUES('foreign','Private','session','another-owner','now','now')")
        .execute(&*h.state.pool()).await.unwrap();
    let (status, _) = h
        .api
        .call(
            Method::GET,
            &format!("/api/conversations/foreign/updates?cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = h
        .api
        .call(Method::POST, "/api/conversations/desktop/reset", None)
        .await;
    assert!(status.is_success());
    resync(
        &h,
        &format!("/api/conversations/desktop/updates?cursor={cursor}"),
    )
    .await;
    let before_overflow = snapshot(&h).await;
    sqlx::query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<501) INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT 'desktop','state','' FROM n")
        .execute(&*h.state.pool()).await.unwrap();
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            before_overflow["cursor"].as_str().unwrap()
        ),
    )
    .await;
    let before_expiry = snapshot(&h).await;
    let mut events = Events::open(&h, "desktop").await;
    // Exercise actual pruning rather than manually forging the floor.
    sqlx::query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<65537) INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT 'other','state','' FROM n")
        .execute(&*h.state.pool()).await.unwrap();
    // A missed journal window closes instead of fabricating a conversation change.
    events.closed().await;
    drop(events);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM conversation_changes")
        .fetch_one(&*h.state.pool())
        .await
        .unwrap();
    assert_eq!(count, 65536);
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            before_expiry["cursor"].as_str().unwrap()
        ),
    )
    .await;
    let before_restart = snapshot(&h).await;
    h.stop().await;
    let h = ToolHarness::start(home.path(), |_| {}).await;
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            before_restart["cursor"].as_str().unwrap()
        ),
    )
    .await;
    h.stop().await;
}

async fn event_response(h: &ToolHarness, id: &str) -> reqwest::Response {
    let path = format!("/api/conversations/{id}/events");
    tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .get(format!("{}{path}", h.api.base))
            .header("authorization", h.api.authorization("GET", &path, &[]))
            .send(),
    )
    .await
    .expect("SSE admission timed out")
    .unwrap()
}

struct Events {
    response: reqwest::Response,
    buffered: String,
}

impl Events {
    async fn open(h: &ToolHarness, id: &str) -> Self {
        let response = event_response(h, id).await;
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers["content-type"], "text/event-stream");
        assert_eq!(headers["cache-control"], "no-cache, no-transform");
        assert_eq!(headers["x-accel-buffering"], "no");
        let mut events = Self {
            response,
            buffered: String::new(),
        };
        events.changed().await;
        events
    }

    async fn frame(&mut self) -> Option<String> {
        // A keepalive can arrive during any wait. Keep the caller's original deadline
        // and surface all other frames, including unexpected data.
        loop {
            let frame = self.raw_frame().await?;
            if frame != ": keepalive" {
                return Some(frame);
            }
        }
    }

    async fn raw_frame(&mut self) -> Option<String> {
        loop {
            if let Some(end) = self.buffered.find("\n\n") {
                let frame = self.buffered[..end].to_owned();
                self.buffered.drain(..end + 2);
                return Some(frame);
            }
            let Some(chunk) = self.response.chunk().await.unwrap() else {
                assert!(self.buffered.is_empty(), "incomplete SSE frame");
                return None;
            };
            self.buffered.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }

    async fn changed(&mut self) {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.frame())
            .await
            .expect("missing changed event")
            .expect("stream closed before changed event");
        let fields: Vec<_> = frame
            .lines()
            .map(|line| {
                let (field, value) = line.split_once(':').expect("SSE field");
                (field, value.trim_start())
            })
            .collect();
        assert_eq!(fields, [("event", "changed"), ("data", "{}")]);
    }

    async fn quiet(&mut self) {
        let result = tokio::time::timeout(Duration::from_millis(650), self.frame()).await;
        assert!(result.is_err(), "unexpected SSE frame: {result:?}");
    }

    async fn closed(&mut self) {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), self.frame())
                .await
                .expect("stream did not close"),
            None
        );
    }
}

#[tokio::test]
async fn events_follow_commits_not_rollbacks_and_reconnect_uses_last_applied_cursor() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    let mut events = Events::open(&h, "desktop").await;
    let initial = snapshot(&h).await;
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    assert_ne!(other["id"], "desktop");
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('other-message',?,'user','private','now')")
        .bind(other["id"].as_str().unwrap()).execute(&*pool).await.unwrap();
    events.quiet().await;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('rolled-back','desktop','user','never committed','now')")
        .execute(&mut *tx).await.unwrap();
    events.quiet().await;
    tx.rollback().await.unwrap();
    events.quiet().await;

    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('committed','desktop','user','visible','2026-11-14T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    events.changed().await;
    let message = delta(&h, &initial["cursor"]).await;
    assert_eq!(ids(&message["upserts"]), ["committed"]);

    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES('sse-progress','desktop','sse-run','progress','Working','2026-11-14T00:00:01Z')")
        .execute(&*pool).await.unwrap();
    events.changed().await;
    let progress = delta(&h, &message["cursor"]).await;
    assert_eq!(ids(&progress["upserts"]), ["notification:sse-progress"]);

    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('sse-run','assistant','awaiting_input','desktop','Work','openai','gpt-6.1-terra','2026-11-14T00:00:01Z','2026-11-14T00:00:01Z')")
        .execute(&*pool).await.unwrap();
    events.changed().await;
    let running = delta(&h, &progress["cursor"]).await;
    assert_eq!(running["runUpserts"][0]["id"], "sse-run");

    let gate = h.state.input_gate.clone();
    let requester = gate.clone();
    let waiter = tokio::spawn(async move {
        requester
            .request_input_as(
                "sse-approval".into(),
                "desktop",
                "desktop",
                Some("sse-run"),
                question_payload(),
            )
            .await
    });
    wait_until_pending(&gate, "sse-approval").await;
    events.changed().await;
    let approval = delta(&h, &running["cursor"]).await;
    assert_eq!(
        approval["state"]["pendingInputRequests"][0]["requestId"],
        "sse-approval"
    );
    gate.resolve(
        "sse-approval",
        rushdino_agent::InputRequestResult::submitted(json!({})),
    )
    .unwrap();
    let _ = waiter.await.unwrap().unwrap();
    events.changed().await;
    let cleaned = delta(&h, &approval["cursor"]).await;
    assert_eq!(cleaned["state"]["pendingInputRequests"], json!([]));

    sqlx::query("UPDATE runtime_runs SET state='completed',completed_at='2026-11-14T00:00:03Z' WHERE id='sse-run'")
        .execute(&*pool).await.unwrap();
    events.changed().await;
    let completed = delta(&h, &cleaned["cursor"]).await;
    assert_eq!(completed["runUpserts"][0]["state"], "completed");
    assert!(completed["state"]["activeRun"].is_null());
    assert_eq!(ids(&completed["upserts"]), ["notification:sse-progress"]);
    sqlx::query("INSERT INTO trace_message_links(message_id,conversation_id,trace_id,created_at) VALUES('committed','desktop','sse-trace','now')")
        .execute(&*pool).await.unwrap();
    events.changed().await;
    // Receiving an SSE event does not mean the corresponding delta was applied.
    drop(events);
    let mut events = Events::open(&h, "desktop").await;
    let reconciled = delta(&h, &completed["cursor"]).await;
    assert_eq!(reconciled["upserts"][0]["message"]["traceId"], "sse-trace");
    events.quiet().await;
    drop(events);
    sqlx::query("UPDATE messages SET content='changed while disconnected' WHERE id='committed'")
        .execute(&*pool)
        .await
        .unwrap();
    let mut events = Events::open(&h, "desktop").await;
    let missed = delta(&h, &reconciled["cursor"]).await;
    assert_eq!(
        missed["upserts"][0]["message"]["content"],
        "changed while disconnected"
    );

    let (status, _) = h
        .api
        .call(Method::POST, "/api/conversations/desktop/reset", None)
        .await;
    assert!(status.is_success());
    events.changed().await;
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            missed["cursor"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(snapshot(&h).await["messages"], json!([]));
    let before_config = snapshot(&h).await;
    let (status, _) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"agent":{"max_context_tokens":16384}})),
        )
        .await;
    assert!(status.is_success());
    events.changed().await;
    resync(
        &h,
        &format!(
            "/api/conversations/desktop/updates?cursor={}",
            before_config["cursor"].as_str().unwrap()
        ),
    )
    .await;
    drop(events);
    h.stop().await;
}

#[tokio::test]
async fn events_keepalive_and_question_cleanup_are_conversation_scoped() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let gate = h.state.input_gate.clone();
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    assert_ne!(other["id"], "desktop");
    let other_id = other["id"].as_str().unwrap().to_owned();
    let mut events = Events::open(&h, "desktop").await;
    let initial = snapshot(&h).await;
    let requester = gate.clone();
    let other_request_id = uuid::Uuid::new_v4().to_string();
    let other_waiter = tokio::spawn({
        let other_request_id = other_request_id.clone();
        async move {
            requester
                .request_input_as(
                    other_request_id,
                    "sse-questions",
                    &other_id,
                    None,
                    question_payload(),
                )
                .await
        }
    });
    wait_until_pending(&gate, &other_request_id).await;
    events.quiet().await;
    other_waiter.abort();
    assert!(other_waiter.await.unwrap_err().is_cancelled());
    events.quiet().await;

    let requester = gate.clone();
    let request_id = uuid::Uuid::new_v4().to_string();
    let waiter = tokio::spawn({
        let request_id = request_id.clone();
        async move {
            requester
                .request_input_as(
                    request_id,
                    "sse-questions",
                    "desktop",
                    None,
                    question_payload(),
                )
                .await
        }
    });
    wait_until_pending(&gate, &request_id).await;
    events.changed().await;
    let opened = delta(&h, &initial["cursor"]).await;
    assert_eq!(
        opened["state"]["pendingInputRequests"][0]["requestId"],
        request_id
    );
    let mut replacement = question_payload();
    replacement.spec.title = "Revised question under the same identity".into();
    // A duplicate must leave the original waiter and its conversation untouched.
    let duplicate = tokio::time::timeout(
        Duration::from_secs(5),
        gate.request_input_as(
            request_id.clone(),
            "sse-questions",
            "desktop",
            None,
            replacement.clone(),
        ),
    )
    .await
    .expect("duplicate question was not rejected promptly");
    assert!(matches!(
        duplicate,
        Err(rushdino_common::AppError::Conflict(_))
    ));
    events.quiet().await;
    assert_eq!(
        delta(&h, &opened["cursor"]).await["cursor"],
        opened["cursor"]
    );
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    events.changed().await;

    // Reuse the ID after cleanup, keeping the cursor from the original question.
    let requester = gate.clone();
    let replacement_waiter = tokio::spawn({
        let request_id = request_id.clone();
        async move {
            requester
                .request_input_as(request_id, "sse-questions", "desktop", None, replacement)
                .await
        }
    });
    wait_until_pending(&gate, &request_id).await;
    events.changed().await;
    let revised = delta(&h, &opened["cursor"]).await;
    assert_eq!(
        revised["state"]["pendingInputRequests"][0]["payload"]["spec"]["title"],
        "Revised question under the same identity"
    );
    let waiter = replacement_waiter;
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    events.changed().await;
    let closed = delta(&h, &revised["cursor"]).await;
    assert_eq!(closed["state"]["pendingInputRequests"], json!([]));

    let started = tokio::time::Instant::now();
    let heartbeat = tokio::time::timeout(Duration::from_secs(20), events.raw_frame())
        .await
        .expect("missing heartbeat")
        .expect("stream closed");
    assert!(
        started.elapsed() >= Duration::from_secs(13),
        "heartbeat arrived too early"
    );
    assert!(!heartbeat.is_empty());
    assert!(
        heartbeat.lines().all(|line| line.starts_with(':')),
        "heartbeat must not be changed data: {heartbeat}"
    );
    assert!(heartbeat.contains("keepalive"));
    assert_eq!(
        delta(&h, &closed["cursor"]).await["cursor"],
        closed["cursor"]
    );
    drop(events);
    h.stop().await;
}

#[tokio::test]
async fn events_require_operator_ownership_and_release_bounded_capacity_on_close() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let path = "/api/conversations/desktop/events";
    let unsigned = reqwest::Client::new()
        .get(format!("{}{path}", h.api.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
    let rejected = reqwest::Client::new()
        .get(format!("{}{path}", h.api.base))
        .header(
            "x-rushdino-caller-token",
            "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    sqlx::query("INSERT INTO conversations(id,title,source,owner_id,created_at,updated_at) VALUES('sse-foreign','Private','session','another-owner','now','now')")
        .execute(&*h.state.pool()).await.unwrap();
    for id in ["sse-foreign", "sse-missing"] {
        let response = event_response(&h, id).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()["content-type"], "application/json");
    }

    let mut streams = Vec::new();
    for _ in 0..32 {
        streams.push(Events::open(&h, "desktop").await);
    }
    let full = event_response(&h, "desktop").await;
    assert_eq!(full.status(), StatusCode::CONFLICT);
    assert_eq!(
        full.json::<Value>().await.unwrap()["code"],
        "conversation_event_capacity"
    );
    assert_eq!(
        event_response(&h, "sse-foreign").await.status(),
        StatusCode::NOT_FOUND
    );
    drop(streams.pop());
    let replacement = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response = event_response(&h, "desktop").await;
            if response.status() != StatusCode::CONFLICT {
                break response;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("disconnect did not release stream capacity");
    assert_eq!(replacement.status(), StatusCode::OK);
    let mut replacement = Events {
        response: replacement,
        buffered: String::new(),
    };
    replacement.changed().await;

    sqlx::query("UPDATE conversations SET owner_id='another-owner' WHERE id='desktop'")
        .execute(&*h.state.pool())
        .await
        .unwrap();
    replacement.closed().await;
    for events in &mut streams {
        events.closed().await;
    }
    assert_eq!(
        event_response(&h, "desktop").await.status(),
        StatusCode::NOT_FOUND
    );
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let id = other["id"].as_str().unwrap();
    let mut events = Events::open(&h, id).await;
    sqlx::query("DELETE FROM conversations WHERE id=?")
        .bind(id)
        .execute(&*h.state.pool())
        .await
        .unwrap();
    events.closed().await;
    assert_eq!(event_response(&h, id).await.status(), StatusCode::NOT_FOUND);
    drop(events);
    drop(replacement);
    drop(streams);
    h.stop().await;
}

#[tokio::test]
async fn events_wake_on_app_commits_below_200ms_and_ignore_other_conversations() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut events = Events::open(&h, "desktop").await;
    let other = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let other_id = other["id"].as_str().unwrap().to_owned();

    // Commit in another conversation through ConversationManager + notifier must stay quiet on desktop.
    let manager = rushdino_agent::conversation::ConversationManager::new(h.state.pool())
        .with_commit_notifier(h.state.runtime.conversation_commit_notifier());
    let mut other_msg = rushdino_common::models::Message::new(
        "other-app-msg",
        rushdino_common::models::Role::User,
        "other",
    );
    other_msg.created_at = chrono::DateTime::parse_from_rfc3339("2026-11-14T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    manager.save_message(&other_id, &other_msg).await.unwrap();
    events.quiet().await;

    // Commit in desktop through ConversationManager wakes SSE immediately (< 200ms).
    let mut desktop_msg = rushdino_common::models::Message::new(
        "desktop-app-msg",
        rushdino_common::models::Role::User,
        "hello fast sse",
    );
    desktop_msg.created_at = chrono::DateTime::parse_from_rfc3339("2026-11-14T00:00:01Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let started = std::time::Instant::now();
    manager.save_message("desktop", &desktop_msg).await.unwrap();
    let frame = tokio::time::timeout(Duration::from_millis(200), events.frame())
        .await
        .expect("app-driven commit did not wake SSE within 200ms")
        .expect("stream closed");
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(frame.contains("event: changed"), "{frame}");

    drop(events);
    h.stop().await;
}

#[tokio::test]
async fn events_stream_ephemeral_deltas_replay_on_reconnect_and_clear_on_completion() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bus = h.state.runtime.live_stream_bus();
    let mut events = Events::open(&h, "desktop").await;

    bus.publish_thinking("desktop", "run-stream-1", "checking");
    let frame1 = tokio::time::timeout(Duration::from_millis(200), events.frame())
        .await
        .expect("thinking delta")
        .expect("stream open");
    assert!(frame1.contains("event: delta"), "{frame1}");
    assert!(frame1.contains("\"runId\":\"run-stream-1\""), "{frame1}");
    assert!(
        frame1.contains("\"thinkingDelta\":\"checking\""),
        "{frame1}"
    );
    assert!(frame1.contains("\"reset\":false"), "{frame1}");

    bus.publish_text("desktop", "run-stream-1", "Hello ");
    let frame2 = tokio::time::timeout(Duration::from_millis(200), events.frame())
        .await
        .expect("text delta")
        .expect("stream open");
    assert!(frame2.contains("event: delta"), "{frame2}");
    assert!(frame2.contains("\"textDelta\":\"Hello \""), "{frame2}");

    // Late-joining / reconnecting SSE subscriber receives accumulated draft immediately as reset=true.
    let mut reconnected = Events::open(&h, "desktop").await;
    let replay = tokio::time::timeout(Duration::from_millis(200), reconnected.frame())
        .await
        .expect("replay delta")
        .expect("stream open");
    assert!(replay.contains("event: delta"), "{replay}");
    assert!(replay.contains("\"reset\":true"), "{replay}");
    assert!(replay.contains("\"textDelta\":\"Hello \""), "{replay}");
    assert!(
        replay.contains("\"thinkingDelta\":\"checking\""),
        "{replay}"
    );

    // Clearing on completion removes snapshot so a subsequent connect has no stale delta.
    bus.clear_completed("desktop", "run-stream-1");
    drop(events);
    drop(reconnected);
    let mut after_clear = Events::open(&h, "desktop").await;
    after_clear.quiet().await;

    drop(after_clear);
    h.stop().await;
}

#[tokio::test]
async fn space_chat_cannot_request_arbitrary_client_commands() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let space = crate::personal_space::local_space(&h.api, &[("notes.txt", "text")]).await;
    let prompt =
        json!({"steps":[[{"tool":"bash","args":{"command":"codex exec summarize notes"}}]]});
    let sent = h
        .api
        .post(
            &format!("/api/spaces/{space}/files/messages"),
            json!({"path":"notes.txt","message":prompt.to_string()}),
        )
        .await;
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert!(chat["round"].is_null(), "{chat}");
    let requests = h.api.get("/api/input-requests").await;
    assert_eq!(requests["items"], json!([]), "{requests}");
    assert!(h
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|request| request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "tool")));
    h.stop().await;
}

#[tokio::test]
async fn direct_chat_retry_keeps_the_first_answer_and_rejects_ambiguous_replies() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let gate = h.state.input_gate.clone();
    let ask = |id: &'static str| {
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.request_input_as(
                id.to_owned(),
                "session",
                "desktop",
                None,
                question_payload(),
            )
            .await
        })
    };
    let a = ask("q1");
    let b = ask("q2");
    wait_until_pending(&gate, "q1").await;
    wait_until_pending(&gate, "q2").await;
    let reply = json!({"message":"ok","requestId":"send-1"});
    let (status, _) = h
        .api
        .call(Method::POST, "/api/runs", Some(reply.clone()))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(gate.has_pending("q1") && gate.has_pending("q2"));
    let explicit = json!({"message":"ok","requestId":"send-1","questionId":"q1"});
    let first = h.api.post("/api/runs", explicit.clone()).await;
    assert_eq!(
        a.await.unwrap().unwrap().values,
        Some(json!({"reply":"ok"}))
    );
    let retry = h.api.post("/api/runs", explicit).await;
    assert_eq!(retry["id"], first["id"]);
    let (status, _) = h.api.call(Method::POST, "/api/runs", Some(reply)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(gate.has_pending("q2"));
    let message = json!({"message":"ok","requestId":"send-2"});
    h.api.post("/api/runs", message.clone()).await;
    b.await.unwrap().unwrap();
    let c = ask("q3");
    wait_until_pending(&gate, "q3").await;
    h.api.post("/api/runs", message).await;
    assert!(gate.has_pending("q3"));
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id='desktop' AND content='ok'",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(count, 2);
    c.abort();
    h.stop().await;
}

#[tokio::test]
async fn direct_chat_task_answer_and_transcript_commit_together() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    for id in ["first", "second"] {
        let origin = json!({"channel":"desktop","conversationId":"desktop","sourceMessageId":"root","replyBotId":main,"requesterId":"local"});
        sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,execution_conversation_id,goal,status,question_id) VALUES(?1,'root',?1,?2,'local',?3,?1,?1,'waiting',?1)")
            .bind(id).bind(origin.to_string()).bind(&main).execute(&*pool).await.unwrap();
    }
    let (status, _) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message":"ok","requestId":"ambiguous"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let body = json!({"message":"ok","requestId":"task-reply","questionId":"second"});
    sqlx::query("CREATE TRIGGER prevent_task_reply BEFORE INSERT ON messages WHEN NEW.content='ok' BEGIN SELECT RAISE(ABORT,'injected'); END").execute(&*pool).await.unwrap();
    let (status, _) = h
        .api
        .call(Method::POST, "/api/runs", Some(body.clone()))
        .await;
    assert!(!status.is_success());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE status='waiting'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
    sqlx::query("DROP TRIGGER prevent_task_reply")
        .execute(&*pool)
        .await
        .unwrap();
    let first = h.api.post("/api/runs", body.clone()).await;
    let replay = h.api.post("/api/runs", body).await;
    assert_eq!(first["id"], replay["id"]);
    let ids: Vec<String> = sqlx::query_scalar("SELECT question_id FROM task_answers")
        .fetch_all(&*pool)
        .await
        .unwrap();
    assert_eq!(ids, ["second"]);
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE role='user' AND content='ok'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    h.stop().await;
}

#[tokio::test]
async fn direct_chat_peer_replay_does_not_take_a_later_question_or_queue_a_turn() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bot = h.api.post("/api/bots",json!({
        "name":"reply-bot","description":"test","systemPrompt":"test","inboxEnabled":true,"greet":false,"create":true
    })).await;
    let id = bot["id"].as_str().unwrap();
    let conversation = rushdino_agent::operator_chat::home_id(id);
    let gate = h.state.input_gate.clone();
    let ask = |question: &'static str| {
        let gate = gate.clone();
        let conversation = conversation.clone();
        tokio::spawn(async move {
            gate.request_input_as(
                question.into(),
                "session",
                &conversation,
                None,
                question_payload(),
            )
            .await
        })
    };
    let first = ask("peer-first");
    wait_until_pending(&gate, "peer-first").await;
    let body = json!({"message":"ok","requestId":"peer-answer"});
    let route = "/api/bots/reply-bot/messages";
    let sent = h.api.post(route, body.clone()).await;
    first.await.unwrap().unwrap();
    let second = ask("peer-second");
    wait_until_pending(&gate, "peer-second").await;
    assert_eq!(sent, h.api.post(route, body).await);
    assert!(gate.has_pending("peer-second"));
    let states: Vec<String> =
        sqlx::query_scalar("SELECT state FROM bot_messages WHERE to_agent=? AND content='ok'")
            .bind(id)
            .fetch_all(&*h.state.pool())
            .await
            .unwrap();
    assert_eq!(states, ["processed"]);
    second.abort();
    h.stop().await;
}

#[tokio::test]
async fn direct_chat_steering_checks_eligibility_before_resolving_input() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at,steering_closed) VALUES('closed','assistant','awaiting_input','desktop','Work','openai','model','2026-11-14T00:00:00Z','2026-11-14T00:00:00Z',1)")
        .execute(&*pool).await.unwrap();
    let gate = h.state.input_gate.clone();
    let requester = gate.clone();
    let waiter = tokio::spawn(async move {
        requester
            .request_input_as(
                "pending".into(),
                "session",
                "desktop",
                Some("closed"),
                question_payload(),
            )
            .await
    });
    wait_until_pending(&gate, "pending").await;
    let (status, _) = h
        .api
        .call(
            Method::POST,
            "/api/runs/closed/steer",
            Some(json!({"requestId":"attempt","message":"ok"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(gate.has_pending("pending"));
    waiter.abort();
    h.stop().await;
}
