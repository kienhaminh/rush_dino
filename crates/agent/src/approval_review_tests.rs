use std::{sync::Arc, time::Duration};

use axum::{extract::State, http::header, routing::post, Json, Router};
use rushdino_providers::{types::ProviderConfig, Provider};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{ReviewInput, ReviewOutcome, Reviewer};

async fn endpoint(
    State((sender, reply, delay)): State<(mpsc::Sender<Value>, String, Duration)>,
    Json(request): Json<Value>,
) -> ([(axum::http::HeaderName, &'static str); 1], String) {
    let _ = sender.send(request).await;
    tokio::time::sleep(delay).await;
    let delta = json!({"choices": [{"delta": {"content": reply}, "finish_reason": null}]});
    let done = json!({"choices": [{"delta": {}, "finish_reason": "stop"}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {delta}\n\ndata: {done}\n\ndata: [DONE]\n\n"),
    )
}

async fn fixture(reply: &str, delay: Duration) -> (Reviewer, mpsc::Receiver<Value>) {
    let (sender, receiver) = mpsc::channel(1);
    let app = Router::new()
        .route("/v1/chat/completions", post(endpoint))
        .with_state((sender, reply.to_owned(), delay));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = Provider::from_config(&ProviderConfig::OpenRouter {
        model: "test".into(),
        api_key: "test".into(),
        base_url: Some(base_url),
    })
    .unwrap();
    (
        Reviewer::new(Arc::new(provider), vec!["my-secret-value".into()]),
        receiver,
    )
}

fn input() -> ReviewInput<'static> {
    ReviewInput {
        task: "Inspect project",
        command: "echo my-secret-value",
        workspace: "/project",
        cwd: "/tmp",
        scope: "workspace",
        reason: "needs review",
    }
}

#[tokio::test]
async fn reviews_in_a_fresh_redacted_tool_free_request() {
    let (reviewer, mut requests) =
        fixture(r#"{"decision":"allow","reason":"safe"}"#, Duration::ZERO).await;
    assert!(matches!(
        reviewer.review(&input()).await,
        ReviewOutcome::Allow { .. }
    ));
    let request = requests.recv().await.unwrap();
    let text = request.to_string();
    assert!(!text.contains("my-secret-value"));
    assert!(text.contains("REDACTED"));
    assert!(request.get("tools").is_none());
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["role"], "user");
}

#[tokio::test]
async fn redacts_credentials_before_serializing_and_from_the_reason() {
    let (mut reviewer, mut requests) = fixture(
        r#"{"decision":"deny","reason":"my-secret-value"}"#,
        Duration::ZERO,
    )
    .await;
    reviewer.redactor = super::ExcerptRedactor::new(
        vec!["quoted\"secret".into(), "my-secret-value".into()],
        super::CONTEXT_LIMIT,
    );
    let outcome = reviewer
        .review(&ReviewInput {
            command: "echo 'quoted\"secret'",
            ..input()
        })
        .await;
    let ReviewOutcome::Deny { reason } = outcome else {
        panic!("expected denial")
    };
    assert!(!reason.contains("my-secret-value"));
    assert!(reason.contains("REDACTED"));
    let request = requests.recv().await.unwrap().to_string();
    assert!(!request.contains("quoted\\\"secret"));
    assert!(request.contains("REDACTED"));
}

#[tokio::test]
async fn denial_and_invalid_responses_never_allow() {
    for (response, denied) in [
        (r#"{"decision":"deny","reason":"unsafe"}"#, true),
        (r#"{"decision":"allow","reason":"ok","extra":true}"#, false),
        ("allow", false),
        (r#"{"decision":"unknown","reason":"ok"}"#, false),
        (r#"{"decision":"allow","reason":""}"#, false),
    ] {
        let (reviewer, _requests) = fixture(response, Duration::ZERO).await;
        let outcome = reviewer.review(&input()).await;
        if denied {
            assert!(matches!(outcome, ReviewOutcome::Deny { .. }), "{outcome:?}");
        } else {
            assert_eq!(outcome, ReviewOutcome::Unavailable);
        }
    }
}

#[tokio::test]
async fn timeout_and_oversized_input_fail_closed() {
    let (mut reviewer, mut requests) = fixture(
        r#"{"decision":"allow","reason":"safe"}"#,
        Duration::from_millis(200),
    )
    .await;
    reviewer.timeout = Duration::from_millis(20);
    assert_eq!(reviewer.review(&input()).await, ReviewOutcome::Unavailable);
    assert!(requests.recv().await.is_some());
    let long = "a".repeat(20_000);
    let input = ReviewInput {
        command: &long,
        ..input()
    };
    assert_eq!(reviewer.review(&input).await, ReviewOutcome::Unavailable);
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn missing_essential_context_never_reaches_provider() {
    let (reviewer, mut requests) =
        fixture(r#"{"decision":"allow","reason":"safe"}"#, Duration::ZERO).await;
    for missing in [
        ReviewInput {
            task: " ",
            ..input()
        },
        ReviewInput {
            command: "",
            ..input()
        },
        ReviewInput {
            workspace: "\n",
            ..input()
        },
    ] {
        assert_eq!(reviewer.review(&missing).await, ReviewOutcome::Unavailable);
    }
    assert!(requests.try_recv().is_err());
}
