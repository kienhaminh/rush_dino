use super::*;
use axum::{extract::Json, routing::post, Router};
use tokio::sync::oneshot;

async fn server(reply: Value) -> (String, oneshot::Receiver<Value>) {
    let (sender, receiver) = oneshot::channel();
    let sender = std::sync::Arc::new(std::sync::Mutex::new(Some(sender)));
    let app = Router::new().route(
        "/decisions",
        post(move |Json(body): Json<Value>| {
            let sender = sender.clone();
            let reply = reply.clone();
            async move {
                if let Some(sender) = sender.lock().unwrap().take() {
                    let _ = sender.send(body);
                }
                Json(reply)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}/decisions"), receiver)
}

fn questions() -> BTreeMap<String, Value> {
    BTreeMap::from([(
        "faithful".into(),
        json!({"instructions":"Faithful?", "criteria":{"true":"yes", "false":"no"}}),
    )])
}

#[tokio::test]
async fn a_model_outage_is_bounded_and_the_next_dream_tries_again() {
    use axum::http::StatusCode;
    use rushdino_providers::CompletionsProvider;
    use std::sync::{atomic::AtomicUsize, Arc};

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move || {
            let index = counter.fetch_add(1, Ordering::Relaxed);
            async move {
                if index == 1 {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::UNAUTHORIZED
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        format!("http://{addr}"),
        "test".into(),
        None,
        None,
    ));
    let judge = DreamJudge::new(None, None, &provider, "test");
    // One rejected input resets the outage streak. Only consecutive service failures suppress it.
    for expected_calls in [1, 2, 3, 4, 4] {
        assert!(judge.feedback_chance("reply", "follow-up").await.is_err());
        assert_eq!(calls.load(Ordering::Relaxed), expected_calls);
    }
    let next_dream = DreamJudge::new(None, None, &provider, "test");
    assert!(next_dream
        .feedback_chance("reply", "follow-up")
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::Relaxed), 5);
}

#[tokio::test]
async fn decisions_handles_a_judgment_jev_could_not_score() {
    use rushdino_providers::CompletionsProvider;
    let (jev_endpoint, jev_request) = server(json!({"answers": {}})).await;
    let (decisions_endpoint, decisions_request) = server(json!({"answers": [
        {"name": "complied", "type": "predicate", "probability": 0.25},
        {"name": "opportunity", "type": "predicate", "probability": 0.9}
    ]}))
    .await;
    let jev = JevClient::with_endpoint("test-key", jev_endpoint).unwrap();
    let decisions = DecisionsClient::with_endpoint("test-key", decisions_endpoint).unwrap();
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".into(),
        "test".into(),
        None,
        None,
    ));
    let judge = DreamJudge::new(Some(&jev), Some(&decisions), &provider, "test");
    let scores = judge
        .guidance_use_chances("When asked, include units.", "How long?", "Five.")
        .await
        .unwrap();
    assert_eq!(scores, (0.9, 0.25));
    let first = jev_request.await.unwrap();
    let second = decisions_request.await.unwrap();
    assert_eq!(first["state"], second["input"][0]["content"][0]["data"]);
}

#[tokio::test]
async fn decisions_sends_evidence_and_rejects_unscored_answers() {
    for (answer, expected) in [
        (
            json!({"type":"predicate","name":"faithful","probability":0.7}),
            Some(0.7),
        ),
        (json!({"type":"refusal","name":"faithful"}), None),
        (
            json!({"type":"predicate","name":"faithful","probability":1.1}),
            None,
        ),
        (
            json!({"type":"predicate","name":"other","probability":0.7}),
            None,
        ),
    ] {
        let (endpoint, request) = server(json!({"answers":[answer]})).await;
        let client = DecisionsClient::with_endpoint("test-key", endpoint).unwrap();
        let result = client
            .evaluate(&json!({"text":"source"}), &questions())
            .await;
        assert_eq!(result.ok().map(|v| v["faithful"]), expected);
        let body = request.await.unwrap();
        assert_eq!(body["model"], "gpt-6-luna");
        assert_eq!(body["input"][0]["content"][0]["data"]["text"], "source");
        assert_eq!(body["questions"][0]["type"], "predicate");
    }
}
