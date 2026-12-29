use super::*;
use crate::{caller::TurnAuthority, runtime_context::ToolExecutionContext};
use rushdino_providers::{types::ProviderConfig, ProviderService};

#[tokio::test]
async fn stop_closes_provider_transport_before_headers_and_during_idle_streams() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    for headers_sent in [false, true] {
        for stop_parent in [false, true] {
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
            let cancellation_token = runtime.cancellation_token(&run.id).await;
            let context = ToolExecutionContext {
                actor_id: "main".into(),
                actor_is_main: true,
                session_id: None,
                conversation_id: Some("desktop".into()),
                run_id: Some(run.id.clone()),
                delegation_depth: 0,
                workspace_override: None,
                space_binding: crate::space_binding::SpaceBinding::None,
                root_run_id: None,
                root_chat: None,
                trigger: Default::default(),
                turn: TurnAuthority::Operator,
                run_pool: Some(pool),
                cancellation_token: Some(cancellation_token),
                ..Default::default()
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
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            };
            let call = crate::tracing::LlmCall::start(&request, crate::tracing::Purpose::Chat);
            let mut turns = ModelTurns {
                provider: &provider,
                exec_ctx: &context,
                trace_id: None,
                trace: None,
                total_usage: None,
                event_tx: None,
                sent_reply: Default::default(),
            };
            let work = turns.call(request, &call);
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

#[tokio::test]
async fn model_turns_call_streams_deltas_and_resets_draft_when_tool_calls_arrive() {
    use rushdino_common::models::ToolCall;

    let (tx, rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(32);

    // 1. Pure text + thinking stream emits deltas and collects identical response.
    tx.send(ChatChunk::thinking("ponder ")).await.unwrap();
    tx.send(ChatChunk::text("Hello ")).await.unwrap();
    tx.send(ChatChunk::text("world!")).await.unwrap();
    tx.send(ChatChunk {
        finish_reason: Some("stop".to_owned()),
        total_ms: Some(42),
        ttft_ms: Some(12),
        ..ChatChunk::end()
    })
    .await
    .unwrap();
    drop(tx);

    let response = collect_and_stream_chunks(rx, Some(&event_tx), &Default::default())
        .await
        .unwrap();
    assert_eq!(response.content, "Hello world!");
    assert_eq!(response.thinking.as_deref(), Some("ponder "));
    assert_eq!(response.finish_reason, "stop");
    assert_eq!(response.ttft_ms, Some(12));
    assert_eq!(response.total_ms, Some(42));

    let mut streamed_text = String::new();
    let mut streamed_thinking = String::new();
    let mut saw_reset = false;
    while let Ok(ev) = event_rx.try_recv() {
        match ev {
            StreamingEvent::TextDelta { text } => streamed_text.push_str(&text),
            StreamingEvent::ThinkingDelta { thinking } => streamed_thinking.push_str(&thinking),
            StreamingEvent::DraftReset => saw_reset = true,
            _ => {}
        }
    }
    assert_eq!(streamed_text, "Hello world!");
    assert_eq!(streamed_thinking, "ponder ");
    assert!(!saw_reset);

    // 2. Tool call chunk triggers DraftReset and suppresses further text deltas.
    let (tx2, rx2) = mpsc::channel(16);
    tx2.send(ChatChunk::text("Internal preamble"))
        .await
        .unwrap();
    tx2.send(ChatChunk::calls(vec![ToolCall {
        id: "tc-1".to_owned(),
        name: "read".to_owned(),
        arguments: serde_json::json!({"path": "Cargo.toml"}),
    }]))
    .await
    .unwrap();
    tx2.send(ChatChunk::text(" trailing")).await.unwrap();
    tx2.send(ChatChunk::end()).await.unwrap();
    drop(tx2);

    let response2 = collect_and_stream_chunks(rx2, Some(&event_tx), &Default::default())
        .await
        .unwrap();
    assert_eq!(response2.tool_calls.len(), 1);
    assert_eq!(response2.content, "Internal preamble trailing");

    let mut events2 = Vec::new();
    while let Ok(ev) = event_rx.try_recv() {
        events2.push(ev);
    }
    assert!(
        events2
            .iter()
            .any(|e| matches!(e, StreamingEvent::DraftReset)),
        "expected DraftReset when tool call arrived: {events2:?}"
    );
    assert!(
        !events2
            .iter()
            .any(|e| matches!(e, StreamingEvent::TextDelta { text } if text.contains("trailing"))),
        "trailing text after tool call must be suppressed: {events2:?}"
    );
}

/// What a coding CLI's stream leaves as the answer, and the draft the user watched.
async fn after_asides(sent: Option<&str>, chunks: Vec<ChatChunk>) -> (String, String) {
    let (tx, rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(32);
    for chunk in chunks {
        tx.send(chunk).await.unwrap();
    }
    tx.send(ChatChunk::end()).await.unwrap();
    let sent_reply = SentReply::default();
    if let Some(text) = sent {
        note_send_user(&sent_reply, &RichContent::from_markdown(text), false);
    }
    let response = collect_and_stream_chunks(rx, Some(&event_tx), &sent_reply)
        .await
        .unwrap();
    let mut draft = String::new();
    while let Ok(event) = event_rx.try_recv() {
        match event {
            StreamingEvent::TextDelta { text } => draft.push_str(&text),
            StreamingEvent::DraftReset => draft.clear(),
            _ => {}
        }
    }
    (response.content, draft)
}

#[tokio::test]
async fn text_beside_a_cli_tool_call_is_not_the_answer() {
    let (content, draft) = after_asides(
        None,
        vec![
            ChatChunk::text("Now writing the page."),
            ChatChunk::aside(),
            ChatChunk::text("The page "),
            ChatChunk::text("is done."),
        ],
    )
    .await;
    assert_eq!(content, "The page is done.");
    assert_eq!(draft, content);

    // Nothing after the last tool call: what came with it was the answer, unless the bot sent
    // one with send_user.
    let last_words = || vec![ChatChunk::text("The page is done."), ChatChunk::aside()];
    assert_eq!(after_asides(None, last_words()).await.0, content);
    assert_eq!(after_asides(Some("Done."), last_words()).await.0, "");
}

async fn stream_after_send_user(sent: serde_json::Value, chunks: &[&str]) -> (String, String) {
    let (tx, rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(32);
    for chunk in chunks {
        tx.send(ChatChunk::text(*chunk)).await.unwrap();
    }
    tx.send(ChatChunk::end()).await.unwrap();
    drop(tx);
    let sent_reply = SentReply::default();
    note_send_user(
        &sent_reply,
        &RichContent::from_markdown(sent["text"].as_str().unwrap()),
        is_final_send(&sent),
    );
    let response = collect_and_stream_chunks(rx, Some(&event_tx), &sent_reply)
        .await
        .unwrap();
    let mut streamed = String::new();
    while let Ok(ev) = event_rx.try_recv() {
        if let StreamingEvent::TextDelta { text } = ev {
            streamed.push_str(&text);
        }
    }
    (response.content, streamed)
}

#[tokio::test]
async fn streaming_after_send_user_deduplicates_final_and_exact_repeats() {
    for (sent, chunks, expected_content, expected_streamed) in [
        (
            serde_json::json!({"text": "Here is the answer.", "final": true}),
            &["Here is ", "the answer ", "again."][..],
            Some("Here is the answer again."),
            "",
        ),
        (
            serde_json::json!({"text": "On it, reading the code."}),
            &["On it", ", the bug is ", "in feed.rs."][..],
            None,
            "On it, the bug is in feed.rs.",
        ),
        (
            serde_json::json!({"text": "On it, reading the code."}),
            &["On it, ", "reading the code."][..],
            None,
            "",
        ),
    ] {
        let (content, streamed) = stream_after_send_user(sent, chunks).await;
        if let Some(expected) = expected_content {
            assert_eq!(content, expected);
        }
        assert_eq!(streamed, expected_streamed, "{chunks:?}");
    }
}

#[tokio::test]
async fn no_reply_is_held_and_not_streamed_while_diverging_prefix_flushes() {
    let (tx, rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(32);
    for chunk in ["[NO_", "REPLY]"] {
        tx.send(ChatChunk::text(chunk)).await.unwrap();
    }
    tx.send(ChatChunk::end()).await.unwrap();
    drop(tx);
    let response = collect_and_stream_chunks(rx, Some(&event_tx), &Default::default())
        .await
        .unwrap();
    assert_eq!(response.content, "[NO_REPLY]");
    let mut streamed = String::new();
    while let Ok(ev) = event_rx.try_recv() {
        if let StreamingEvent::TextDelta { text } = ev {
            streamed.push_str(&text);
        }
    }
    assert!(
        streamed.is_empty(),
        "NO_REPLY must not stream: {streamed:?}"
    );

    let (tx2, rx2) = mpsc::channel(16);
    for chunk in ["[No", "te] ready"] {
        tx2.send(ChatChunk::text(chunk)).await.unwrap();
    }
    tx2.send(ChatChunk::end()).await.unwrap();
    drop(tx2);
    let response2 = collect_and_stream_chunks(rx2, Some(&event_tx), &Default::default())
        .await
        .unwrap();
    assert_eq!(response2.content, "[Note] ready");
    let mut streamed2 = String::new();
    while let Ok(ev) = event_rx.try_recv() {
        if let StreamingEvent::TextDelta { text } = ev {
            streamed2.push_str(&text);
        }
    }
    assert_eq!(streamed2, "[Note] ready");
}

#[test]
fn sent_reply_tracks_file_markdown_and_widget_only_sends() {
    let sent = SentReply::default();
    let widget = rushdino_common::rich_content::RichContentBlock::UiWidget {
        id: "ui:progress".into(),
        title: "Results".into(),
        summary: "Ready".into(),
        spec: serde_json::json!({"blocks":[{"type":"divider"}]}),
    };
    let mut content = RichContent::from_markdown("See [report](rushdino://space/demo/report.pdf)");
    content.blocks.push(widget.clone());
    note_send_user(&sent, &content, false);
    let latest = current_sent_reply(&sent).unwrap();
    assert_eq!(
        latest.text,
        "See [report](rushdino://space/demo/report.pdf)"
    );

    let only_widget = RichContent {
        fallback_text: "Ready".into(),
        blocks: vec![widget],
    };
    note_send_user(&sent, &only_widget, true);
    let latest = current_sent_reply(&sent).unwrap();
    assert_eq!(latest.text, "Ready");
    assert!(closing_text_is_silent(Some(&latest), "another answer"));
}
