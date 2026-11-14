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
        ws_event_tx: None,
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
