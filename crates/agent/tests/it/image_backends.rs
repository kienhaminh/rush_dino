//! Failure cases: wrong order, repeated generation, lost parameters, explicit
//! provider switches, unsafe fallback, invalid inputs launching workers, missing skill,
//! and an exhausted fallback that does not say whether a backend is rate-limited or
//! none is connected.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{extract::State, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_agent::{
    images::{GeneratedImage, ImageGenerator, ImageRequest},
    system_broker::ImageGenerationRequest,
    InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
};
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, HaltReason, RefusalKind, Result,
};
use serde_json::{json, Value};

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jYZkAAAAASUVORK5CYII=";

#[derive(Clone, Copy)]
enum Outcome {
    Success,
    Missing,
    Auth,
    Quota,
    Halted,
    Refused,
    Timeout,
    InvalidOutput,
    Rejected,
}

impl Outcome {
    fn result(self) -> Result<Vec<u8>> {
        let (kind, http_status, message) = match self {
            Self::Success => return Ok(STANDARD.decode(PNG).unwrap()),
            Self::Missing => (ProviderErrorKind::Unavailable, None, "CLI unavailable"),
            Self::Auth => (ProviderErrorKind::Rejected, Some(401), "sign-in required"),
            Self::Quota => (ProviderErrorKind::RateLimited, Some(429), "quota exhausted"),
            Self::Timeout => (ProviderErrorKind::Timeout, None, "request timed out"),
            Self::Rejected => (ProviderErrorKind::Rejected, Some(400), "request rejected"),
            Self::InvalidOutput => {
                return Err(AppError::Agent(
                    "invalid image or tool guard failure".into(),
                ))
            }
            Self::Halted => return Err(AppError::Halted(HaltReason::KillSwitch, "stopped".into())),
            Self::Refused => {
                return Err(AppError::Refused {
                    kind: RefusalKind::Invalid,
                    code: "blocked",
                    message: "denied".into(),
                })
            }
        };
        Err(AppError::ProviderFailed(ProviderFailure {
            kind,
            http_status,
            message: message.into(),
        }))
    }
}

struct Broker {
    codex_connected: bool,
    codex: Outcome,
    antigravity: Outcome,
    calls: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl SystemBroker for Broker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }
    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        unreachable!()
    }
    async fn codex_image_available(&self) -> Result<bool> {
        Ok(self.codex_connected)
    }
    async fn generate_codex_image(&self, request: ImageGenerationRequest) -> Result<Vec<u8>> {
        self.record("codex", request);
        self.codex.result()
    }
    async fn generate_antigravity_image(&self, request: ImageGenerationRequest) -> Result<Vec<u8>> {
        self.record("antigravity", request);
        self.antigravity.result()
    }
}

impl Broker {
    fn record(&self, backend: &str, request: ImageGenerationRequest) {
        assert_eq!(request.prompt, "orange dinosaur");
        assert_eq!(request.resolution, "2K");
        assert_eq!(request.aspect_ratio.as_deref(), Some("16:9"));
        self.calls.lock().unwrap().push(backend.into());
    }
}

async fn gemini(
    State(calls): State<Arc<Mutex<Vec<String>>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(body["contents"][0]["parts"][0]["text"], "orange dinosaur");
    assert_eq!(body["generationConfig"]["imageConfig"]["imageSize"], "2K");
    assert_eq!(
        body["generationConfig"]["imageConfig"]["aspectRatio"],
        "16:9"
    );
    calls.lock().unwrap().push("gemini".into());
    Json(json!({"candidates":[{"content":{"parts":[{"inlineData":{
        "mimeType":"image/png", "data":PNG
    }}]}}]}))
}

struct Fixture {
    dir: tempfile::TempDir,
    images: ImageGenerator,
    calls: Arc<Mutex<Vec<String>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new(connected: bool, codex: Outcome, antigravity: Outcome, api_key: bool) -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/images", post(gemini))
            .with_state(calls.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let images = ImageGenerator::new(
            api_key.then(|| "fixture-key".into()),
            dir.path().join("images"),
        )
        .with_endpoint(format!("http://{address}/images"))
        .with_image_broker(Arc::new(Broker {
            codex_connected: connected,
            codex,
            antigravity,
            calls: calls.clone(),
        }));
        Self {
            dir,
            images,
            calls,
            server,
        }
    }
    async fn execute(&self, provider: Option<&str>) -> Result<GeneratedImage> {
        let mut args = json!({"prompt":"orange dinosaur","name":"dino","resolution":"2K","aspectRatio":"16:9"});
        if let Some(provider) = provider {
            args["provider"] = json!(provider);
        }
        self.generate(args).await
    }
    async fn generate(&self, args: Value) -> Result<GeneratedImage> {
        let request: ImageRequest = serde_json::from_value(args).unwrap();
        self.images.generate(request, None).await
    }
    fn assert_calls(&self, expected: &[&str]) {
        assert_eq!(*self.calls.lock().unwrap(), expected);
    }
    fn assert_no_image(&self) {
        assert!(!self.dir.path().join("images").exists());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

#[tokio::test]
async fn auto_uses_the_first_successful_backend_once_and_preserves_parameters() {
    let cases = [
        (
            true,
            Outcome::Success,
            Outcome::Success,
            "codex",
            vec!["codex"],
        ),
        (
            false,
            Outcome::Success,
            Outcome::Success,
            "antigravity",
            vec!["antigravity"],
        ),
        (
            true,
            Outcome::Quota,
            Outcome::Success,
            "antigravity",
            vec!["codex", "antigravity"],
        ),
        (
            true,
            Outcome::Auth,
            Outcome::Quota,
            "gemini",
            vec!["codex", "antigravity", "gemini"],
        ),
        (
            false,
            Outcome::Missing,
            Outcome::Missing,
            "gemini",
            vec!["antigravity", "gemini"],
        ),
    ];
    let mut observations = Vec::new();
    for (index, (connected, codex, antigravity, provider, expected)) in
        cases.into_iter().enumerate()
    {
        let fixture = Fixture::new(connected, codex, antigravity, true).await;
        let result = fixture
            .execute((index % 2 == 0).then_some("auto"))
            .await
            .unwrap();
        assert_eq!(result.provider, provider, "{result:?}");
        fixture.assert_calls(&expected);
        let path = &result.path;
        assert!(path.starts_with(fixture.dir.path().join("images")));
        let png = std::fs::read(path).unwrap();
        assert_eq!(png, STANDARD.decode(PNG).unwrap());
        assert_eq!(
            std::fs::read_dir(fixture.dir.path().join("images"))
                .unwrap()
                .count(),
            1
        );
        if index == 2 {
            assert!(
                result
                    .fallback
                    .iter()
                    .any(|reason| reason.contains("quota")),
                "{result:?}"
            );
        }
        observations
            .push(json!({"case":index,"provider":provider,"calls":expected,"bytes":png.len()}));
        let artifact_dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::create_dir_all(artifact_dir).unwrap();
        std::fs::write(
            artifact_dir.join(format!("image_fallback_{index}.png")),
            png,
        )
        .unwrap();
    }
    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("image_fallback.json"),
        serde_json::to_vec_pretty(&observations).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn explicit_providers_never_switch_and_success_names_the_backend() {
    for provider in ["codex", "antigravity", "gemini"] {
        let fixture = Fixture::new(true, Outcome::Quota, Outcome::Quota, true).await;
        let result = fixture.execute(Some(provider)).await;
        fixture.assert_calls(&[provider]);
        if provider == "gemini" {
            assert_eq!(result.unwrap().provider, "gemini");
        } else {
            assert!(result.unwrap_err().to_string().contains("quota"));
            fixture.assert_no_image();
        }
    }
}

#[tokio::test]
async fn auto_stops_on_halts_refusals_timeouts_rejections_and_invalid_output() {
    for outcome in [
        Outcome::Halted,
        Outcome::Refused,
        Outcome::Timeout,
        Outcome::Rejected,
        Outcome::InvalidOutput,
    ] {
        for failing_codex in [true, false] {
            let fixture = Fixture::new(failing_codex, outcome, outcome, true).await;
            assert!(fixture.execute(None).await.is_err());
            fixture.assert_calls(&[if failing_codex {
                "codex"
            } else {
                "antigravity"
            }]);
            fixture.assert_no_image();
        }
    }
}

#[tokio::test]
async fn invalid_arguments_do_not_attempt_a_backend_and_exhaustion_reports_connections() {
    let fixture = Fixture::new(true, Outcome::Auth, Outcome::Quota, false).await;
    for patch in [
        json!({"name":"../escape"}),
        json!({"provider":"other"}),
        json!({"prompt":" "}),
        json!({"resolution":"8K"}),
        json!({"aspectRatio":"22:9"}),
    ] {
        let mut args = json!({"prompt":"orange dinosaur","name":"dino","resolution":"2K","aspectRatio":"16:9"});
        args.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(fixture.generate(args).await.is_err());
    }
    fixture.assert_calls(&[]);
    let error = fixture.execute(None).await.unwrap_err().to_string();
    for text in ["Codex", "Antigravity", "Gemini", "key"] {
        assert!(error.contains(text), "{error}");
    }
    fixture.assert_calls(&["codex", "antigravity"]);
    fixture.assert_no_image();
}

#[tokio::test]
async fn exhausted_backends_say_whether_to_wait_or_connect_one() {
    let limited = Fixture::new(true, Outcome::Auth, Outcome::Quota, false).await;
    match limited.execute(None).await {
        Err(AppError::ProviderFailed(failure)) => {
            assert_eq!(failure.kind, ProviderErrorKind::RateLimited);
            assert!(failure.message.contains("No image backend succeeded"));
        }
        other => panic!("a rate-limited backend makes the whole call rate-limited: {other:?}"),
    }

    let unconnected = Fixture::new(false, Outcome::Missing, Outcome::Missing, false).await;
    match unconnected.execute(None).await {
        Err(AppError::Refused { code, message, .. }) => {
            assert_eq!(code, "not_configured");
            assert!(message.contains("set a Gemini API key"), "{message}");
        }
        other => panic!("no connected backend is not_configured: {other:?}"),
    }
    match unconnected.execute(Some("gemini")).await {
        Err(AppError::Refused { code, .. }) => assert_eq!(code, "not_configured"),
        other => panic!("gemini without a key is not_configured: {other:?}"),
    }
    unconnected.assert_no_image();
}

#[tokio::test]
async fn image_skill_is_installed_offline_with_its_evaluation_suite() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let skill = home.path().join("skills/image-generator/SKILL.md");
    let installed = std::fs::read_to_string(&skill).unwrap();
    assert_eq!(
        installed,
        include_str!("../../../common/src/skills/image-generator/SKILL.md")
    );
    rushdino_common::skill_format::parse_installed("image-generator", &installed).unwrap();
    let suite: Value = serde_json::from_slice(
        &std::fs::read(home.path().join("skills/image-generator/evals/suite.json")).unwrap(),
    )
    .unwrap();
    assert!(suite["inputs"].as_array().unwrap().len() >= 3);
    let artifact =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("image_generator_installed.md");
    std::fs::write(artifact, installed).unwrap();
}
