use super::*;
use crate::{
    caller::{PermissionPolicy, Turn},
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};
use axum::{routing::post, Router};
use rushdino_providers::{types::ProviderConfig, ProviderService};

async fn run_stream(
    conversation: &str,
    turn: Turn,
    tool_call: bool,
) -> (ChatResponse, Vec<StreamingEvent>) {
    let body = if tool_call {
        concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Let me check.\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"type\":\"function\",\"function\":{\"name\":\"read\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        )
    } else {
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Final answer.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route("/v1/chat/completions", post(move || async move { body })),
        )
        .await
        .unwrap();
    });
    let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "test".into(),
        api_key: "fixture-key".to_owned(),
        base_url: Some(format!("http://{address}/v1")),
    })
    .unwrap();
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some(conversation.into()),
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        turn,
        permission_policy: PermissionPolicy::Standard,
        permission_task: None,
    };
    let request = ChatRequest {
        messages: vec![],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: None,
        prompt_cache_key: None,
        system_layers: None,
    };
    let (tx, mut rx) = mpsc::channel(16);
    let response = with_tool_execution_context(context, stream_reply(&provider, request, &tx))
        .await
        .unwrap();
    drop(tx);
    let mut events = vec![];
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    server.abort();
    (response, events)
}

#[tokio::test]
async fn main_defers_plain_text_publication_until_the_run_commits() {
    let (tool_response, events) = run_stream("desktop", Turn::Main, true).await;
    assert_eq!(tool_response.content, "Let me check.");
    assert_eq!(tool_response.tool_calls.len(), 1);
    assert!(events.iter().all(
        |event| !matches!(event, StreamingEvent::ChatChunk(chunk) if !chunk.delta.is_empty())
    ));
    assert!(events
        .iter()
        .all(|event| !matches!(event, StreamingEvent::AssistantReset)));

    let (_, events) = run_stream("desktop", Turn::Main, false).await;
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            StreamingEvent::ChatChunk(chunk) => Some(chunk.delta.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        text.is_empty(),
        "the run owner publishes only after the abort/steering check"
    );

    let (response, events) = run_stream("mobile", Turn::Main, false).await;
    assert_eq!(response.content, "Final answer.");
    assert!(events.is_empty());

    let (_, events) = run_stream("desktop", Turn::Agent, true).await;
    assert!(events.iter().any(
        |event| matches!(event, StreamingEvent::ChatChunk(chunk) if chunk.delta == "Let me check.")
    ));
    assert!(events
        .iter()
        .any(|event| matches!(event, StreamingEvent::AssistantReset)));
}

#[tokio::test]
async fn stop_closes_provider_transport_before_headers_and_during_idle_streams() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    for headers_sent in [false, true] {
        for stop_parent in [false, true] {
            for streaming in [false, true] {
            let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
            let (parent, _) = runtime
                .submit_assistant_run("parent", "parent", "parent", "parent", "test", "test")
                .await
                .unwrap();
            let (run, _) = runtime
                .submit_assistant_run("main", "desktop", "stop", "stop", "test", "test")
                .await
                .unwrap();
            sqlx::query("UPDATE runtime_runs SET parent_run_id=? WHERE id=?")
                .bind(&parent.id)
                .bind(&run.id)
                .execute(&*pool)
                .await
                .unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let (ready, arrived) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert_ne!(n, 0, "provider request must arrive before Stop");
                    request.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length: usize = text[..end]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse().unwrap())
                            })
                            .unwrap();
                        if request.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                if headers_sent {
                    socket.write_all(concat!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 1000000\r\n\r\n",
                            "data: {\"choices\":[{\"delta\":{\"content\":\"unfinished\"}}]}\n\n"
                        ).as_bytes()).await.unwrap();
                }
                ready.send(()).unwrap();
                match tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buffer)).await {
                    Ok(Ok(0)) => {}
                    Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
                    other => panic!("Stop must close the provider connection: {other:?}"),
                }
            });
            let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
                model: "test".into(),
                api_key: "fixture-key".into(),
                base_url: Some(format!("http://{address}/v1")),
            })
            .unwrap();
            let context = ToolExecutionContext {
                actor_id: "main".into(),
                session_id: None,
                conversation_id: Some("desktop".into()),
                run_id: Some(run.id.clone()),
                delegation_depth: 0,
                workspace_override: None,
                root_run_id: None,
                root_chat: None,
                parent_context: None,
                turn: Turn::Main,
                permission_policy: PermissionPolicy::Standard,
                permission_task: None,
            };
            let request = ChatRequest {
                messages: vec![Message::new("user", Role::User, "stop")],
                tools: None,
                temperature: None,
                max_tokens: None,
                model: None,
                thinking_level: None,
                prompt_cache_key: None,
                system_layers: None,
            };
            let call = crate::tracing::LlmCall::start(&request, crate::tracing::Purpose::Chat);
            let (events, _events_rx) = mpsc::channel(16);
            let mut turns = ModelTurns {
                provider: &provider,
                delivery: if streaming { Delivery::Streaming(&events) } else { Delivery::Blocking },
                trace_id: None,
                trace: None,
                total_usage: None,
            };
            let work = crate::approval_checkpoint::bind_pool(
                pool,
                with_tool_execution_context(context, turns.call(request, &call, &[])),
            );
            let stop = async {
                arrived.await.unwrap();
                runtime
                    .abort_run(if stop_parent { &parent.id } else { &run.id })
                    .await
                    .unwrap();
            };
            let (result, _) =
                tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(work, stop) })
                    .await
                    .expect("provider cancellation must not wait for data");
            assert!(
                result.is_err(),
                "a partial provider response cannot complete the run"
            );
            server.await.unwrap();
            if !stop_parent {
                assert!(!runtime.get_run(&parent.id).await.unwrap().abort_requested);
            }
        }
    }
    }
}
