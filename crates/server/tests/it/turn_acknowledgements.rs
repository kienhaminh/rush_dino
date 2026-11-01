use std::time::Duration;

use serde_json::json;

use crate::support::tool_llm::ToolHarness;

const ACK: &str = "Để mình xem danh sách spec nhé.";

async fn acknowledged_steps(h: &ToolHarness) -> Vec<(String, Option<String>)> {
    sqlx::query_as(
        "SELECT content, tool_calls FROM messages WHERE conversation_id='desktop' AND role='assistant' AND content=?",
    )
    .bind(ACK)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("assistant messages")
}

#[tokio::test]
async fn dino_says_what_it_is_doing_before_its_tools_finish() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |config| {
        config.agent.acknowledge_tool_work = true;
    })
    .await;
    *h.llm.no_tools_reply.lock().unwrap() = Some(ACK.to_owned());
    *h.llm.call_id.lock().unwrap() = Some("call_ack_probe".to_owned());
    let follow_up = h.llm.pause_request_containing("call_ack_probe");

    let turn = h.tool("desktop", "spec", json!({"action": "list"}));
    let watch = async {
        follow_up.wait_for_request().await;
        let shown = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let steps = acknowledged_steps(&h).await;
                if !steps.is_empty() {
                    return steps;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the acknowledgement is shown while the turn is still working");
        follow_up.release();
        shown
    };
    let (_, shown) = tokio::join!(turn, watch);

    assert_eq!(shown.len(), 1);
    assert!(
        shown[0]
            .1
            .as_deref()
            .is_some_and(|calls| calls.contains("spec")),
        "the acknowledgement is the tool step itself: {shown:?}"
    );
    assert_eq!(
        acknowledged_steps(&h).await.len(),
        1,
        "the turn's final save keeps one copy"
    );
    h.stop().await;
}
