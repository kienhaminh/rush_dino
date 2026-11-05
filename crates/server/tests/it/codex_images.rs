//! Failure cases: wrong OAuth profile, leaked credentials, inherited settings,
//! oversized image events, filesystem escape, missing image, quota denial,
//! expired auth, silent paid fallback, and child processes surviving cancellation.

use std::path::Path;

use axum::{routing::post, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rushdino_agent::images::GeneratedImage;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support;

fn oauth_token() -> String {
    let claims = json!({"https://api.openai.com/auth": {
        "chatgpt_account_id": "image-test-account", "chatgpt_plan_type": "pro"
    }});
    format!(
        "header.{}.signature",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

async fn fixture(mode: &str, expired: bool) -> (tempfile::TempDir, rushdino_server::AppState) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("runtime");
    init::ensure_rushdino_dir_at(&home).unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let private = bin.join("private.txt");
    std::fs::write(
        &private,
        "private content must stay outside the image worker",
    )
    .unwrap();
    let script = include_str!("codex_image_fixture.py")
        .replace("__MODE__", mode)
        .replace("__PRIVATE_PATH__", private.to_str().unwrap());
    support::fake_cli::install(&bin, "codex", &script);
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.local_clis.bin_dirs = vec![bin];
    config.agent.tool_evaluation = false;
    async fn main_reply(Json(body): Json<Value>) -> String {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("mock:{}", body["model"])}, "finish_reason": "stop"}]});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }
    let main_upstream = support::signed::serve(
        Router::new().merge(support::responses_mock::routes(post(main_reply))),
    )
    .await;
    config.profiles = vec![
        ProviderProfile {
            id: "main-openai".into(),
            name: "Main OpenAI".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{main_upstream}/v1")),
        },
        ProviderProfile {
            id: "image-oauth".into(),
            name: "Image OAuth".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        },
    ];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "main-openai".into(),
        model: "gpt-6.1-terra".into(),
    });
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "image-oauth".into(),
        ProfileSecrets {
            access_token: Some(oauth_token()),
            token_expires_at: Some(if expired { 1 } else { i64::MAX }),
            ..Default::default()
        },
    );
    let (_, state) = support::build_test_app_with_state(&home, config, credentials).await;
    (dir, state)
}

/// Generates through the image domain function, as `rushdino image generate` does.
async fn generate(
    state: &rushdino_server::AppState,
    args: Value,
) -> rushdino_common::Result<GeneratedImage> {
    state
        .engine()
        .unwrap()
        .generate_image(serde_json::from_value(args).unwrap(), None)
        .await
}

fn image_path(result: &GeneratedImage) -> &Path {
    &result.path
}

fn metadata(png: &[u8]) -> Value {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let marker = b"rushdino_test\0";
    let index = png
        .windows(marker.len())
        .position(|part| part == marker)
        .unwrap()
        + marker.len();
    let end = png[index..].iter().position(|byte| *byte == 0).unwrap() + index;
    serde_json::from_slice(&png[index..end]).unwrap()
}

#[tokio::test]
async fn image_generation_uses_rushdino_oauth_in_an_isolated_codex_worker() {
    let (dir, state) = fixture("success", false).await;
    let result = generate(
        &state,
        json!({
            "prompt": "orange dinosaur", "name": "oauth_dinosaur",
            "resolution": "2K", "aspectRatio": "16:9"
        }),
    )
    .await
    .unwrap();
    assert_eq!(result.provider, "codex");
    let path = image_path(&result);
    assert!(path.starts_with(dir.path().join("runtime/documents/images")));
    let png = std::fs::read(path).unwrap();
    assert!(png.len() > 65536);
    let observed = metadata(&png);
    assert_eq!(observed["externalAuth"], true);
    assert_eq!(observed["experimentalApi"], true);
    assert_eq!(observed["ephemeral"], true);
    assert_eq!(observed["sandbox"], "read-only");
    assert_eq!(observed["approvalPolicy"], "never");
    assert_eq!(observed["credentialInArgv"], false);
    assert_eq!(observed["credentialInEnvironment"], false);
    assert_eq!(observed["readDenied"], true);
    assert_eq!(observed["writeDenied"], true);
    assert!(observed["prompt"]
        .as_str()
        .unwrap()
        .contains("orange dinosaur"));
    assert!(observed["prompt"].as_str().unwrap().contains("16:9"));
    assert!(observed["prompt"].as_str().unwrap().contains("2K"));
    assert!(!Path::new(observed["codexHome"].as_str().unwrap()).exists());
    assert!(!png
        .windows(oauth_token().len())
        .any(|chunk| chunk == oauth_token().as_bytes()));
    let artifact_dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(artifact_dir).unwrap();
    std::fs::write(artifact_dir.join("codex_image_generation.png"), png).unwrap();
    std::fs::write(
        artifact_dir.join("codex_image_generation.json"),
        serde_json::to_vec_pretty(&observed).unwrap(),
    )
    .unwrap();
}

async fn assert_codex_failure_mode(mode: &'static str) {
    let (dir, state) = fixture(mode, false).await;
    let error = generate(
        &state,
        json!({"provider": "codex", "prompt": "dinosaur", "name": "failure"}),
    )
    .await
    .unwrap_err();
    if matches!(mode, "quota" | "auth_error") {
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
    assert!(
        !error.contains(&oauth_token()),
        "credential leaked for {mode}"
    );
    assert!(
        error.to_lowercase().contains("codex"),
        "wrong backend error: {error}"
    );
    if mode == "quota" {
        assert!(
            error.contains("quota exceeded"),
            "wrong quota error: {error}"
        );
    }
    if mode == "auth_error" {
        assert!(
            error.contains("refreshed OpenAI connection"),
            "wrong auth error: {error}"
        );
    }
    if mode == "network_error" {
        assert!(
            error.contains("connection failed"),
            "wrong connection error: {error}"
        );
    }
    let images = dir.path().join("runtime/documents/images");
    assert!(!images.exists() || std::fs::read_dir(images).unwrap().next().is_none());
}

#[tokio::test]
async fn codex_failures_never_return_text_as_an_image_or_switch_to_gemini() {
    // Independent fixtures; cap concurrency so Seatbelt workers do not thrash.
    let modes = [
        "no_image",
        "quota",
        "image_then_quota",
        "bad_image",
        "truncated_png",
        "saved_path",
        "auth_error",
        "network_error",
    ];
    let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
    futures::future::join_all(modes.into_iter().map(|mode| {
        let limit = limit.clone();
        async move {
            let _permit = limit.acquire().await.unwrap();
            assert_codex_failure_mode(mode).await;
        }
    }))
    .await;
}

#[tokio::test]
async fn image_event_before_turn_start_reply_is_not_lost() {
    let (_dir, state) = fixture("early_image", false).await;
    let result = generate(
        &state,
        json!({"prompt": "dinosaur", "name": "early", "provider": "codex"}),
    )
    .await
    .unwrap();
    let png = std::fs::read(image_path(&result)).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
}

#[tokio::test]
async fn expired_oauth_requires_reconnection_without_starting_image_worker() {
    let (_dir, state) = fixture("success", true).await;
    let error = generate(
        &state,
        json!({"provider": "codex", "prompt": "dinosaur", "name": "expired"}),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.to_lowercase().contains("connect"),
        "unexpected error: {error}"
    );
    assert!(!error.contains(&oauth_token()));
}

#[tokio::test]
async fn cancelled_image_call_stops_its_worker_and_removes_temporary_runtime() {
    let (dir, state) = fixture("hang", false).await;
    let scratches = dir.path().join("codex-scratches");
    std::fs::create_dir(&scratches).unwrap();
    // Harness-only: pin scratch under our TempDir so the ready gate does not scan /tmp.
    rushdino_server::set_codex_image_scratch_in_for_tests(Some(scratches.clone()));
    let call = tokio::spawn(async move {
        generate(
            &state,
            json!({"provider": "codex", "prompt": "dinosaur", "name": "cancelled"}),
        )
        .await
    });
    let wait = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if let Ok(entries) = std::fs::read_dir(&scratches) {
                for entry in entries.flatten() {
                    let marker = entry.path().join("codex-home").join("hanging-worker.json");
                    if let Ok(bytes) = std::fs::read(&marker) {
                        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                            let pid = value["pid"].as_i64().unwrap() as i32;
                            let home = value
                                .get("codexHome")
                                .and_then(|v| v.as_str())
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| marker.parent().unwrap().to_owned());
                            return (pid, home);
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await;
    rushdino_server::set_codex_image_scratch_in_for_tests(None);
    let (pid, codex_home) = wait.expect("worker reached generation");
    call.abort();
    let _ = call.await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while unsafe { libc::kill(pid, 0) } == 0 || codex_home.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("worker killed and temporary files removed after cancellation");
}

#[tokio::test]
#[ignore = "live OAuth: consumes one image from the connected OpenAI subscription"]
async fn live_rushdino_image_generation_uses_using_openai_oauth() {
    let root = dirs::home_dir().unwrap().join(".rushdino");
    let original_credentials = std::fs::read(root.join("credentials.toml")).unwrap();
    let source = CredentialsConfig::load_from_path(&root.join("credentials.toml")).unwrap();
    let source_config = AppConfig::load_from_path(&root.join("config.toml")).unwrap();
    let profile = source_config
        .profiles
        .iter()
        .find(|p| {
            p.provider_kind == Provider::OpenAI
                && p.auth_method == AuthMethod::OAuth
                && source.profiles.contains_key(&p.id)
        })
        .unwrap()
        .clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!(
        source.profiles[&profile.id]
            .token_expires_at
            .is_some_and(|expiry| expiry > now),
        "reconnect OpenAI before the live test; the test must not rotate operator credentials"
    );
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("runtime");
    init::ensure_rushdino_dir_at(&home).unwrap();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.agent.tool_evaluation = false;
    config.profiles = vec![
        ProviderProfile {
            id: "offline".into(),
            name: "Offline".into(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: Some("http://127.0.0.1:1".into()),
        },
        profile.clone(),
    ];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline".into(),
        model: "fixture".into(),
    });
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert(profile.id.clone(), source.profiles[&profile.id].clone());
    let (_, state) = support::build_test_app_with_state(&home, config, credentials).await;
    let start = std::time::Instant::now();
    let result = generate(&state, json!({
        "prompt": "A cheerful orange dinosaur next to a blue gear, flat illustration, white background, no text.",
        "name": "codex_oauth_live", "provider": "codex"
    })).await.unwrap();
    let png = std::fs::read(image_path(&result)).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 1000);
    assert!(
        original_credentials == std::fs::read(root.join("credentials.toml")).unwrap(),
        "operator credentials changed during live probe"
    );
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(artifact).unwrap();
    std::fs::write(artifact.join("codex_image_live.png"), &png).unwrap();
    std::fs::write(
        artifact.join("codex_image_live.json"),
        serde_json::to_vec_pretty(&json!({
            "backend": "codex", "credentialSource": "RushDino OAuth", "bytes": png.len(),
            "elapsedSeconds": start.elapsed().as_secs_f64(), "operatorRuntimeUntouched": true
        }))
        .unwrap(),
    )
    .unwrap();
}
