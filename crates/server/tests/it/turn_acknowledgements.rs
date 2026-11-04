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
async fn main_waits_for_its_final_answer_and_does_not_offer_the_message_tool() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start_with_credentials(
        home.path(),
        |config| {
            config.agent.acknowledge_tool_work = true;
            config.profiles[0].provider_kind = rushdino_common::config::Provider::OpenAI;
            config.profiles[0].auth_method = rushdino_common::config::AuthMethod::ApiKey;
            config.profiles[0].base_url = config.profiles[0]
                .base_url
                .as_ref()
                .map(|base| format!("{base}/v1"));
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".into(),
                rushdino_common::config::ProfileSecrets {
                    api_key: Some("test-key".into()),
                    ..Default::default()
                },
            );
        },
    )
    .await;
    *h.llm.no_tools_reply.lock().unwrap() = Some(ACK.to_owned());
    *h.llm.call_id.lock().unwrap() = Some("call_ack_probe".to_owned());
    let follow_up = h.llm.pause_request_containing("call_ack_probe");

    let turn = h.tool("desktop", "glob", json!({"pattern": "*"}));
    let watch = async {
        follow_up.wait_for_request().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let shown = acknowledged_steps(&h).await;
        follow_up.release();
        shown
    };
    let (_, shown) = tokio::join!(turn, watch);

    assert!(
        shown.is_empty(),
        "no acknowledgement while the turn is running"
    );
    assert!(acknowledged_steps(&h).await.is_empty());
    {
        let requests = h.requests.lock().unwrap();
        let tools = requests
            .iter()
            .find_map(|request| request["tools"].as_array())
            .expect("model tools");
        assert!(!tools
            .iter()
            .any(|tool| tool["function"]["name"] == "message"));
    }
    h.stop().await;
}
