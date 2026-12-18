use rushdino_providers::{
    types::{ChatRequest, OpenAIAuth, ProviderConfig, ThinkingLevel},
    ProviderService,
};
use std::time::Duration;

#[tokio::test]
async fn streaming_gpt6_sends_effort_to_responses_and_default_omits_it() {
    for effort in [Some(ThinkingLevel::Max), None] {
        let (base, task, received) =
            super::openrouter_transport::spawn_sse_server("data: [DONE]\n\n").await;
        let provider = ProviderService::from_config(&ProviderConfig::OpenAI {
            model: "gpt-6.1-sol".into(),
            auth: OpenAIAuth::Codex {
                access_token: "test-key".into(),
            },
            base_url: Some(format!("{base}/v1")),
        })
        .unwrap();
        let request = ChatRequest {
            messages: vec![],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: effort.clone(),
            prompt_cache_key: None,
            system_layers: None,
            mcp_bridge: None,
            cli_sandbox: Default::default(),
            tools_off: false,
        };
        let mut stream = provider.stream_chat(request).await.unwrap();
        let raw = tokio::time::timeout(Duration::from_secs(5), received)
            .await
            .unwrap()
            .unwrap();
        let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /v1/responses "));
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        if effort.is_some() {
            assert_eq!(body["reasoning"]["effort"], "max");
        } else {
            assert!(body.get("reasoning").is_none());
        }
        while stream.recv().await.is_some() {}
        task.await.unwrap();
    }
}
