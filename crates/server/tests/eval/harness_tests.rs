use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use axum::{routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use super::Eval;

pub(crate) fn fixture_source(base: &str) -> tempfile::TempDir {
    let source = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(source.path()).unwrap();
    let mut config = AppConfig::load_from_path(&source.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "eval-mock".into(),
        name: "OpenAI Codex".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{}/v1", base)),
    }];
    config.chat_model_choice = Some(crate::support::chat_on("eval-mock", "gpt-6.2-astra"));
    config
        .save_to_path(&source.path().join("config.toml"))
        .unwrap();
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "eval-mock".into(),
        ProfileSecrets {
            access_token: Some("mock-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&source.path().join("credentials.toml"))
        .unwrap();
    source
}

#[tokio::test]
async fn turns_wait_for_completion_with_multiple_bubbles_or_no_bubble() {
    for bubbles in [true, false] {
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let upstream = crate::support::signed::OwnedServer::start(Router::new().merge(
            crate::support::responses_mock::routes(post(move |Json(_): Json<Value>| {
                let counter = counter.clone();
                async move {
                    let index = counter.fetch_add(1, Ordering::SeqCst);
                    let delta = if bubbles && index < 2 {
                        json!({"tool_calls": [{"index": 0, "id": format!("bubble-{index}"), "type": "function", "function": {"name": "send_user", "arguments": "{\"text\":\"Delivered message\"}"}}]})
                    } else if index == if bubbles { 3 } else { 1 } {
                        json!({"tool_calls": [{"index": 0, "id": "question", "type": "function", "function": {"name": "request_user_input", "arguments": json!({"kind":"form", "title":"Continue?", "fields":[{"name":"decision", "label":"Decision", "type":"text"}]}).to_string()}}]})
                    } else {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        json!({"content": ""})
                    };
                    let chunk = json!({"choices": [{"index": 0, "finish_reason": if delta.get("tool_calls").is_some() {"tool_calls"} else {"stop"}, "delta": delta}]});
                    format!("data: {chunk}\n\ndata: [DONE]\n\n")
                }
            })),
        )).await;
        let source = fixture_source(&upstream.base);
        let (eval, _) = Eval::start(source.path()).await;
        let result =
            tokio::time::timeout(Duration::from_secs(10), eval.desktop_turn("Hello")).await;
        let turn = result.expect("a completed run needs no closing bubble");
        assert_eq!(turn.end, "reply");
        assert_eq!(
            turn.reply(),
            if bubbles {
                "Delivered message\n\nDelivered message"
            } else {
                ""
            },
            "{}",
            turn.transcript()
        );
        let snapshot = eval
            .server
            .api
            .get(&format!("/api/runs/{}", turn.run.as_deref().unwrap()))
            .await;
        assert_eq!(
            snapshot["snapshot"]["state"], "completed",
            "a delivered bubble does not complete a run"
        );
        assert_eq!(
            eval.server.api.get("/api/agents").await["items"],
            json!([]),
            "Main evals must not seed a team"
        );
        let question = eval.desktop_turn("Ask me a question").await;
        assert_eq!(question.end, "input_request");
        let question = eval
            .approve_commands(
                question,
                &[("python3 calc.py".to_owned(), eval.home.clone())],
            )
            .await;
        assert_eq!(
            question.end, "input_request",
            "a fixture command allowlist cannot answer a question"
        );
        let cancelled =
            tokio::time::timeout(Duration::from_secs(10), eval.respond(question, false))
                .await
                .unwrap();
        assert_eq!(
            cancelled.end, "reply",
            "cancelling input resumes the same run"
        );
        eval.stop().await;
        let mut upstream = upstream;
        upstream.stop().await;
    }
}
