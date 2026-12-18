//! A plain-words trigger condition is checked by a tool-free call on the bot's own model: an
//! event that misses it never wakes the bot, one that meets it wakes the bot with the condition
//! in the trusted card, and the condition can be tested on past events without waking anyone.

use std::sync::Arc;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{
    server::{open_db, wait_until},
    text_of,
    tool_llm::ToolHarness,
};

const CHECK_PROMPT: &str = "You decide whether one incoming event should wake a bot.";

fn is_check(body: &Value) -> bool {
    text_of(&body["messages"][0]).contains(CHECK_PROMPT)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_events_that_meet_the_condition_wake_the_bot() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/agents",
            json!({"name":"support", "description":"Answers customers", "systemPrompt":"Help customers",
                   "inboxEnabled":true, "greet":false}),
        )
        .await;
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body: &Value| {
        if !is_check(body) {
            return None;
        }
        let input: Value = serde_json::from_str(&text_of(&body["messages"][1])).ok()?;
        let payload = input["event"]["payload"].as_str().unwrap_or_default();
        let wake = if input["condition"] == "only thank-you notes" {
            payload.contains("thanks")
        } else {
            payload.contains("complaint")
        };
        Some(
            json!({"wake": wake, "reason": if wake {"It matches."} else {"It does not match."}})
                .to_string(),
        )
    }));
    *h.llm.no_tools_reply.lock().unwrap() = Some("Handled the ticket.".to_owned());

    let (status, trigger) = h
        .api
        .call(
            Method::POST,
            "/api/event-triggers",
            Some(json!({
                "name": "Helpdesk", "targetBotId": "support", "source": "helpdesk",
                "eventFilter": "ticket.*", "condition": "only customer complaints",
                "promptTemplate": "New ticket {{event}}: {{payload}}"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{trigger}");
    assert_eq!(trigger["condition"], "only customer complaints");
    let id = trigger["id"].as_str().unwrap().to_owned();
    let fire = |text: &str| json!({"eventType": "ticket.created", "payload": {"text": text}});

    // 1. A thank-you note costs one check and wakes nobody.
    let (status, skipped) = h
        .api
        .call(
            Method::POST,
            &format!("/api/event-triggers/{id}/fire"),
            Some(fire("thanks a lot")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{skipped}");
    assert_eq!(skipped["delivery"]["status"], "skipped");
    assert_eq!(
        skipped["delivery"]["detail"],
        "condition not met: It does not match."
    );
    assert!(skipped["message"].is_null());
    let requests = h.llm.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "only the check ran");
    assert!(is_check(&requests[0]));
    assert!(requests[0]["tools"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(requests[0]["temperature"], 0.0);
    let check_input: Value = serde_json::from_str(&text_of(&requests[0]["messages"][1])).unwrap();
    assert_eq!(check_input["condition"], "only customer complaints");
    assert_eq!(check_input["event"]["type"], "ticket.created");

    // 2. A complaint wakes the bot, which sees the condition as trusted metadata.
    let (status, woken) = h
        .api
        .call(
            Method::POST,
            &format!("/api/event-triggers/{id}/fire"),
            Some(fire("a complaint about my refund")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{woken}");
    assert_eq!(woken["delivery"]["status"], "dispatched");
    assert_eq!(woken["delivery"]["detail"], "condition met: It matches.");
    let message_id = woken["message"]["id"].as_str().unwrap().to_owned();
    let pool = open_db(home.path()).await;
    wait_until("the wake turn to finish", || {
        let pool = pool.clone();
        let message_id = message_id.clone();
        async move {
            let state: String =
                sqlx::query_scalar("SELECT state FROM agent_messages WHERE id = ?1")
                    .bind(&message_id)
                    .fetch_one(&pool)
                    .await
                    .ok()?;
            (state == "processed").then_some(())
        }
    })
    .await;
    let requests = h.llm.requests.lock().unwrap().clone();
    let wake = requests
        .iter()
        .find(|body| !is_check(body) && body.to_string().contains("a complaint about my refund"))
        .expect("the wake turn");
    let wake_text = wake.to_string();
    assert!(wake_text.contains("Only when: only customer complaints"));
    assert!(wake_text.contains("Condition check: met"));
    assert!(
        !wake_text.contains("It matches."),
        "the model's reason stays out of the card"
    );
    assert!(wake_text.contains("SECURITY BOUNDARY"));

    // 3. Another condition can be tried on those two events; nothing wakes.
    let before = h.llm.requests.lock().unwrap().len();
    let (status, tested) = h
        .api
        .call(
            Method::POST,
            &format!("/api/event-triggers/{id}/test"),
            Some(json!({"condition": "only thank-you notes"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["condition"], "only thank-you notes");
    let results: Vec<(String, Value)> = tested["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["status"].as_str().unwrap().to_owned(),
                item["wake"].clone(),
            )
        })
        .collect();
    assert_eq!(
        results,
        [
            ("dispatched".to_owned(), json!(false)),
            ("skipped".to_owned(), json!(true)),
        ]
    );
    let after = h.llm.requests.lock().unwrap().clone();
    assert_eq!(after.len(), before + 2);
    assert!(after[before..].iter().all(is_check));
    let trigger = h.api.get("/api/event-triggers").await;
    assert_eq!(trigger["items"][0]["condition"], "only customer complaints");

    // The Test route is operator-only like the rest.
    let unauth = reqwest::Client::new()
        .post(format!("{}/api/event-triggers/{id}/test", h.api.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
}
