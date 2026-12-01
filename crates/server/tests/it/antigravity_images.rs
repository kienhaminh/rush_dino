//! Failure modes: inherited credentials/settings, extra tool calls, false success,
//! corrupt or escaped artifacts, quota/auth errors and workers surviving cancellation.
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_agent::{
    images::{GeneratedImage, ImageGenerator, ImageRequest},
    system_broker::ImageGenerationRequest,
    InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig, Result,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::io::AsyncReadExt;

use crate::support;

const SECRET: &str = "fixture-antigravity-oauth-never-log";
struct Broker {
    binary: PathBuf,
    auth: PathBuf,
}
#[async_trait]
impl SystemBroker for Broker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }
    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        unreachable!()
    }
    async fn generate_antigravity_image(&self, request: ImageGenerationRequest) -> Result<Vec<u8>> {
        rushdino_server::antigravity_images::generate(&self.binary, &self.auth, &request).await
    }
}
struct Fixture {
    dir: tempfile::TempDir,
    images: Arc<ImageGenerator>,
    listener: tokio::net::TcpListener,
    auth: PathBuf,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let private = bin.join("private.txt");
        std::fs::write(&private, "private content").unwrap();
        let auth = dir.path().join("auth-cache");
        std::fs::write(&auth, SECRET).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpg)
            .encode(
                &[255, 128, 32, 255, 128, 32, 255, 128, 32, 255, 128, 32],
                2,
                2,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        let script = include_str!("antigravity_image_fixture.py")
            .replace("__MODE__", mode)
            .replace(
                "__PORT__",
                &listener.local_addr().unwrap().port().to_string(),
            )
            .replace("__PRIVATE__", private.to_str().unwrap())
            .replace("__JPEG__", &STANDARD.encode(jpg));
        let binary = support::fake_cli::install(&bin, "agy", &script);
        let images = Arc::new(
            ImageGenerator::new(Some("must-not-fallback".into()), dir.path().join("images"))
                .with_endpoint("http://127.0.0.1:1/images")
                .with_image_broker(Arc::new(Broker {
                    binary,
                    auth: auth.clone(),
                })),
        );
        Self {
            dir,
            images,
            listener,
            auth,
        }
    }
    async fn observe(&self) -> Value {
        tokio::time::timeout(Duration::from_secs(10), async {
            let (socket, _) = self.listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            socket.take(8192).read_to_end(&mut bytes).await.unwrap();
            serde_json::from_slice(&bytes).unwrap()
        })
        .await
        .expect("fixture did not launch")
    }
    async fn execute(&self) -> Result<GeneratedImage> {
        self.images.generate(request(json!({"provider":"antigravity","prompt":"orange dinosaur","name":"antigravity_dino","resolution":"2K","aspectRatio":"16:9"})), None).await
    }
    fn unchanged(&self) {
        assert_eq!(std::fs::read_to_string(&self.auth).unwrap(), SECRET)
    }
}
fn saved(result: &GeneratedImage) -> &Path {
    &result.path
}
fn request(args: Value) -> ImageRequest {
    serde_json::from_value(args).unwrap()
}

#[tokio::test]
async fn image_generation_uses_private_sign_in_snapshot_and_normalizes_png_and_jpeg() {
    for mode in ["success", "jpeg"] {
        let fixture = Fixture::new(mode).await;
        let result = fixture.execute().await.unwrap();
        assert_eq!(result.provider, "antigravity");
        assert!(saved(&result).starts_with(fixture.dir.path().join("images")));
        let png = std::fs::read(saved(&result)).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
        let observed = fixture.observe().await;
        for field in ["authCopied", "readDenied", "writeDenied"] {
            assert_eq!(observed[field], true, "{field}")
        }
        for field in [
            "credentialInArgv",
            "credentialInEnvironment",
            "geminiKeyInherited",
        ] {
            assert_eq!(observed[field], false, "{field}")
        }
        assert_eq!(observed["authMode"], 0o600);
        for value in ["orange dinosaur", "2K", "16:9"] {
            assert!(observed["prompt"].as_str().unwrap().contains(value))
        }
        assert!(!Path::new(observed["scratch"].as_str().unwrap()).exists());
        fixture.unchanged();
        let artifacts = Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::create_dir_all(artifacts).unwrap();
        std::fs::write(artifacts.join(format!("antigravity_image_{mode}.png")), png).unwrap();
        std::fs::write(
            artifacts.join(format!("antigravity_image_{mode}.json")),
            serde_json::to_vec_pretty(&observed).unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn failures_never_save_text_or_switch_to_an_api_key() {
    for mode in [
        "text_only",
        "missing_image",
        "corrupt",
        "truncated",
        "symlink",
        "wrong_conversation",
        "duplicate_generation",
        "duplicate_artifact",
        "oversized",
        "oversized_dimensions",
        "missing_guard",
        "other_tool",
        "auth",
        "quota",
        "image_then_quota",
        "image_then_stderr_quota",
    ] {
        let fixture = Fixture::new(mode).await;
        let error = fixture.execute().await.unwrap_err();
        if matches!(mode, "quota" | "auth") {
            assert!(
                matches!(&error, rushdino_common::AppError::ProviderFailed(failure)
                if failure.kind == if mode == "quota" { rushdino_common::provider_failure::ProviderErrorKind::RateLimited }
                else { rushdino_common::provider_failure::ProviderErrorKind::Rejected }),
                "{error}"
            );
        } else {
            assert!(
                !matches!(&error, rushdino_common::AppError::ProviderFailed(_)),
                "{error}"
            );
        }
        let error = error.to_string();
        assert!(error.contains("Antigravity"), "{mode}: {error}");
        assert!(!error.contains(SECRET), "{mode}: leaked auth");
        if mode == "auth" {
            assert!(error.contains("authentication required"), "{error}")
        }
        if mode == "quota" {
            assert!(error.contains("quota exhausted"), "{error}")
        }
        assert!(!fixture.dir.path().join("images").exists());
        fixture.unchanged();
    }
}

#[tokio::test]
async fn mandatory_hook_denies_file_reads_before_image_generation() {
    let fixture = Fixture::new("guard_probe").await;
    let error = fixture.execute().await.unwrap_err().to_string();
    let observed = fixture.observe().await;
    assert_eq!(observed["deniedOtherTool"], true);
    assert!(error.contains("tool guard"), "{error}");
    fixture.unchanged();
}
fn terminated(pid: i32) -> bool {
    let result = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&result.stdout);
    state.trim().is_empty() || state.trim().starts_with('Z')
}
#[tokio::test]
async fn cancellation_stops_process_group_and_removes_credential_snapshot() {
    let fixture = Fixture::new("cancel").await;
    let images = fixture.images.clone();
    let task = tokio::spawn(async move {
        images
            .generate(
                request(json!({"provider":"antigravity","prompt":"dinosaur","name":"cancel"})),
                None,
            )
            .await
    });
    let observed = fixture.observe().await;
    let scratch = PathBuf::from(observed["scratch"].as_str().unwrap());
    assert!(scratch.exists());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    for _ in 0..40 {
        if !scratch.exists()
            && terminated(observed["pid"].as_i64().unwrap() as i32)
            && terminated(observed["childPid"].as_i64().unwrap() as i32)
        {
            fixture.unchanged();
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("image worker survived cancellation")
}

#[tokio::test]
#[ignore = "live Google sign-in: consumes one image from the Antigravity account"]
async fn live_image_generation_uses_antigravity_google_sign_in() {
    assert_eq!(
        std::env::var("RUSHDINO_ANTIGRAVITY_LIVE").as_deref(),
        Ok("1")
    );
    let operator = dirs::home_dir().unwrap();
    let cache = operator.join(".gemini/antigravity-cli/antigravity-oauth-token");
    let settings = operator.join(".gemini/antigravity-cli/settings.json");
    let cache_before = std::fs::read(&cache).unwrap();
    let settings_before = std::fs::read(&settings).ok();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("runtime");
    init::ensure_rushdino_dir_at(&home).unwrap();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.agent.tool_evaluation = false;
    config.profiles = vec![ProviderProfile {
        id: "offline".into(),
        name: "Offline".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some("http://127.0.0.1:1/v1".into()),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline".into(),
        model: "fixture".into(),
    });
    config.local_clis.bin_dirs = vec![operator.join(".local/bin")];
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline".into(),
        rushdino_common::config::ProfileSecrets {
            access_token: Some("fixture-key".into()),
            ..Default::default()
        },
    );
    let (_, state) = crate::support::build_test_app_with_state(&home, config, credentials).await;
    let start = std::time::Instant::now();
    let result = state.engine().unwrap().generate_image(request(json!({"provider":"antigravity","prompt":"A friendly orange dinosaur beside a blue gear, clean flat illustration, white background","name":"antigravity_dinosaur","resolution":"1K","aspectRatio":"1:1"})), None).await.unwrap();
    let png = std::fs::read(saved(&result)).unwrap();
    let decoded = image::load_from_memory(&png).unwrap();
    assert!(decoded.width() >= 512 && decoded.height() >= 512);
    assert_eq!(std::fs::read(&cache).unwrap(), cache_before);
    assert_eq!(std::fs::read(&settings).ok(), settings_before);
    let artifacts = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(artifacts).unwrap();
    std::fs::write(artifacts.join("antigravity_image_live.png"), &png).unwrap();
    let metadata = json!({"backend":"antigravity","source":"Google sign-in","geminiApiKey":false,"operatorSignInUntouched":true,"seconds":start.elapsed().as_secs_f64(),"bytes":png.len(),"width":decoded.width(),"height":decoded.height()});
    std::fs::write(
        artifacts.join("antigravity_image_live.json"),
        serde_json::to_vec_pretty(&metadata).unwrap(),
    )
    .unwrap();
    println!("{}", metadata);
}
