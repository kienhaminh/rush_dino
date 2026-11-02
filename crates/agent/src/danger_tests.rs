use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};

use super::{Guard, GuardPolicy};
use crate::system_broker::{
    InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
};

struct NoChat;

#[async_trait]
impl SystemBroker for NoChat {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }

    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        panic!("no chat may be contacted")
    }
}

#[tokio::test]
async fn unverified_policies_cannot_authorize_even_plain_commands() {
    let guard = Guard::new(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
    );
    for policy in [
        GuardPolicy::AutoReview { task: None },
        GuardPolicy::AutoReview {
            task: Some("inspect the project"),
        },
    ] {
        assert!(guard
            .authorize_with_policy(policy, "main", None, "ls", None)
            .await
            .is_err());
    }
    assert!(guard
        .authorize_with_policy(GuardPolicy::FullAccess, "main", None, "rm -rf folder", None)
        .await
        .is_ok());
    assert!(guard
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "ls", None)
        .await
        .is_ok());
}

#[tokio::test]
async fn standard_risky_command_without_chat_keeps_its_existing_error() {
    let guard = Guard::new(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        false,
    );
    let error = guard
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "rm -rf folder", None)
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Agent(message) if message.contains("no chat")));
}

#[tokio::test]
async fn review_decisions_do_not_ask_or_claim_the_user_decided() {
    use super::{Chat, REVIEW_REJECTED};
    use axum::{http::header, routing::post, Json, Router};
    use rushdino_providers::{types::ProviderConfig, Provider};
    use serde_json::{json, Value};

    for (response, expected) in [
        (r#"{"decision":"allow","reason":"authorized"}"#, "allow"),
        (r#"{"decision":"deny","reason":"unauthorized"}"#, "deny"),
        ("invalid", "unavailable"),
    ] {
        let response = response.to_owned();
        let app = Router::new().route("/v1/chat/completions", post(move |Json(_): Json<Value>| {
            let response = response.clone();
            async move {
                let delta = json!({"choices": [{"delta": {"content": response}, "finish_reason": null}]});
                let done = json!({"choices": [{"delta": {}, "finish_reason": "stop"}]});
                ([(header::CONTENT_TYPE, "text/event-stream")], format!("data: {delta}\n\ndata: {done}\n\ndata: [DONE]\n\n"))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let provider = Provider::from_config(&ProviderConfig::OpenRouter {
            model: "test".into(),
            api_key: "test".into(),
            base_url: Some(base_url),
        })
        .unwrap();
        let reviewer = Arc::new(crate::approval_review::Reviewer::new(
            Arc::new(provider),
            Vec::new(),
        ));
        let guard = Guard::new_with_reviewer(
            Arc::new(NoChat),
            None,
            Vec::new(),
            PathBuf::from("/tmp"),
            false,
            Some(reviewer),
        );
        let chat = Chat {
            session_id: "s".into(),
            conversation_id: "c".into(),
            run_id: Some("r".into()),
        };
        let result = guard
            .authorize_with_policy(
                GuardPolicy::AutoReview {
                    task: Some("remove generated files"),
                },
                "main",
                Some(&chat),
                "rm -rf generated",
                None,
            )
            .await;
        match expected {
            "allow" => assert!(result.is_ok()),
            "deny" => assert!(
                matches!(result, Err(AppError::Refused { code: REVIEW_REJECTED, message, .. }) if !message.contains("user"))
            ),
            _ => assert!(matches!(result, Err(AppError::Validation(_)))),
        }
        server.abort();
    }
}
