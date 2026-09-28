//! Failure cases: explicit Gemini calls enter Codex, auto falls back after a
//! Codex failure, invalid inputs launch a worker, or legacy Gemini output is lost.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use async_trait::async_trait;
use axum::{extract::State, routing::post, Json, Router};
use rushdino_agent::{
    system_broker::ImageGenerationRequest, tools::image::ImageTool, InputRequest,
    InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker, Tool,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

struct Broker {
    calls: AtomicUsize,
}

#[async_trait]
impl SystemBroker for Broker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }
    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        unreachable!()
    }
    async fn resolve_secrets(&self, value: String) -> String {
        value
    }
    async fn codex_image_available(&self) -> Result<bool> {
        Ok(true)
    }
    async fn generate_codex_image(&self, _: ImageGenerationRequest) -> Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(AppError::Agent("Codex quota exhausted".to_owned()))
    }
}

async fn gemini(State(calls): State<Arc<AtomicUsize>>, Json(body): Json<Value>) -> Json<Value> {
    assert_eq!(body["contents"][0]["parts"][0]["text"], "orange dinosaur");
    calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({"candidates":[{"content":{"parts":[{"inlineData":{
        "mimeType":"image/png", "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jYZkAAAAASUVORK5CYII="
    }}]}}]}))
}

#[tokio::test]
async fn explicit_gemini_stays_available_and_codex_failure_does_not_switch_backends() {
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/images", post(gemini))
        .with_state(calls.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let broker = Arc::new(Broker {
        calls: AtomicUsize::new(0),
    });
    let tool = ImageTool::new(Some("fixture-key".into()), dir.path().to_owned())
        .with_endpoint(format!("http://{address}/images"))
        .with_image_broker(broker.clone());
    let result = tool
        .execute(json!({"provider":"gemini", "prompt":"orange dinosaur", "filename":"gemini"}))
        .await
        .unwrap();
    let path = result
        .lines()
        .find_map(|line| line.strip_prefix("Image saved: "))
        .unwrap();
    assert_eq!(&std::fs::read(path).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(broker.calls.load(Ordering::SeqCst), 0);
    let error = tool
        .execute(json!({"prompt":"orange dinosaur", "filename":"codex"}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Codex quota"));
    assert_eq!(broker.calls.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    for args in [
        json!({"prompt":"orange dinosaur", "filename":"../escape"}),
        json!({"provider":"other", "prompt":"orange dinosaur", "filename":"test"}),
    ] {
        assert!(tool.execute(args).await.is_err());
    }
    assert_eq!(broker.calls.load(Ordering::SeqCst), 1);
    server.abort();
}

struct AntigravityBroker {
    calls: AtomicUsize,
}

#[async_trait]
impl SystemBroker for AntigravityBroker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }
    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        unreachable!()
    }
    async fn resolve_secrets(&self, value: String) -> String {
        value
    }
    async fn codex_image_available(&self) -> Result<bool> {
        Ok(false)
    }
    async fn generate_antigravity_image(
        &self,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        assert_eq!(request.prompt, "orange dinosaur");
        assert_eq!(request.aspect_ratio.as_deref(), Some("1:1"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(AppError::Agent("Antigravity quota exhausted".into()))
    }
}

#[tokio::test]
async fn explicit_antigravity_errors_keep_provider_and_invalid_arguments_do_not_launch() {
    let dir = tempfile::tempdir().unwrap();
    let broker = Arc::new(AntigravityBroker {
        calls: AtomicUsize::new(0),
    });
    let tool = ImageTool::new(Some("fixture-key".into()), dir.path().to_owned())
        .with_endpoint("http://127.0.0.1:1/images")
        .with_image_broker(broker.clone());
    let error = tool.execute(json!({"provider":"antigravity", "prompt":"orange dinosaur", "filename":"dino", "aspect_ratio":"1:1"})).await.unwrap_err();
    assert!(error.to_string().contains("Antigravity quota"));
    assert_eq!(broker.calls.load(Ordering::SeqCst), 1);
    for args in [
        json!({"provider":"antigravity", "prompt":"orange dinosaur", "filename":"../escape"}),
        json!({"provider":"antigravity", "prompt":"orange dinosaur", "filename":"dino", "resolution":"8K"}),
    ] {
        assert!(tool.execute(args).await.is_err());
    }
    assert_eq!(broker.calls.load(Ordering::SeqCst), 1);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
