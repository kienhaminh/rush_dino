//! Failure cases: wrong OAuth profile, leaked credentials, inherited settings,
//! oversized image events, filesystem escape, missing image, quota denial,
//! expired auth, silent paid fallback, and child processes surviving cancellation.

use std::{os::unix::fs::PermissionsExt, path::Path};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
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
    let executable = bin.join("codex");
    std::fs::write(&executable, script).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.coding_agents.bin_dirs = vec![bin];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "offline".to_owned(),
        "fixture".to_owned(),
    ));
    config.agent.tool_evaluation = false;
    config.profiles = vec![
        ProviderProfile {
            id: "offline".into(),
            name: "Offline".into(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: "fixture".into(),
            base_url: Some("http://127.0.0.1:1".into()),
        },
        ProviderProfile {
            id: "image-oauth".into(),
            name: "Image OAuth".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            default_model: "fixture".into(),
            base_url: None,
        },
    ];
    let mut credentials = CredentialsConfig::default();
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

fn image_path(result: &str) -> &Path {
    Path::new(
        result
            .lines()
            .find_map(|line| line.strip_prefix("Image saved: "))
            .unwrap(),
    )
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
async fn image_tool_uses_rushdino_oauth_in_an_isolated_codex_worker() {
    let (dir, state) = fixture("success", false).await;
    let engine = state.engine().unwrap();
    let result = engine
        .tool_registry
        .get("image")
        .unwrap()
        .execute(json!({
            "prompt": "orange dinosaur", "filename": "oauth_dinosaur",
            "resolution": "2K", "aspect_ratio": "16:9"
        }))
        .await
        .unwrap();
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
    std::fs::write(artifact_dir.join("codex_image_tool.png"), png).unwrap();
    std::fs::write(
        artifact_dir.join("codex_image_tool.json"),
        serde_json::to_vec_pretty(&observed).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn codex_failures_never_return_text_as_an_image_or_switch_to_gemini() {
    for mode in [
        "no_image",
        "quota",
        "image_then_quota",
        "bad_image",
        "truncated_png",
        "saved_path",
        "auth_error",
        "network_error",
    ] {
        let (dir, state) = fixture(mode, false).await;
        let error = state
            .engine()
            .unwrap()
            .tool_registry
            .get("image")
            .unwrap()
            .execute(json!({
                "provider": "codex", "prompt": "dinosaur", "filename": "failure"
            }))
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
}

#[tokio::test]
async fn image_event_before_turn_start_reply_is_not_lost() {
    let (_dir, state) = fixture("early_image", false).await;
    let result = state
        .engine()
        .unwrap()
        .tool_registry
        .get("image")
        .unwrap()
        .execute(json!({
            "prompt":"dinosaur", "filename":"early", "provider":"codex"
        }))
        .await
        .unwrap();
    let png = std::fs::read(image_path(&result)).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
}

#[tokio::test]
async fn expired_oauth_requires_reconnection_without_starting_image_worker() {
    let (_dir, state) = fixture("success", true).await;
    let error = state
        .engine()
        .unwrap()
        .tool_registry
        .get("image")
        .unwrap()
        .execute(json!({
            "provider": "codex", "prompt": "dinosaur", "filename": "expired"
        }))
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
    let (_dir, state) = fixture("hang", false).await;
    let tool = state.engine().unwrap().tool_registry.get("image").unwrap();
    let call = tokio::spawn(async move {
        tool.execute(json!({"provider":"codex", "prompt":"dinosaur", "filename":"cancelled"}))
            .await
    });
    let (pid, marker) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let entries = std::fs::read_dir(std::env::temp_dir()).unwrap();
            for entry in entries.flatten() {
                if !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("rushdino-codex-image-")
                {
                    continue;
                }
                for candidate in walkdir::WalkDir::new(entry.path())
                    .max_depth(3)
                    .into_iter()
                    .flatten()
                {
                    if candidate.file_name() != "hanging-worker.json" {
                        continue;
                    }
                    if let Ok(bytes) = std::fs::read(candidate.path()) {
                        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                            return (
                                value["pid"].as_i64().unwrap() as i32,
                                candidate.path().to_owned(),
                            );
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("worker reached generation");
    call.abort();
    let _ = call.await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while unsafe { libc::kill(pid, 0) } == 0 || marker.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("worker killed and temporary files removed after cancellation");
}

#[tokio::test]
#[ignore = "live OAuth: consumes one image from the connected OpenAI subscription"]
async fn live_rushdino_image_tool_generates_using_openai_oauth() {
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
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "offline", "fixture",
    ));
    config.agent.tool_evaluation = false;
    config.profiles = vec![
        ProviderProfile {
            id: "offline".into(),
            name: "Offline".into(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: "fixture".into(),
            base_url: Some("http://127.0.0.1:1".into()),
        },
        profile.clone(),
    ];
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert(profile.id.clone(), source.profiles[&profile.id].clone());
    let (_, state) = support::build_test_app_with_state(&home, config, credentials).await;
    let start = std::time::Instant::now();
    let result = state.engine().unwrap().tool_registry.get("image").unwrap().execute(json!({
        "prompt": "A cheerful orange dinosaur next to a blue gear, flat illustration, white background, no text.",
        "filename": "codex_oauth_live", "provider": "codex"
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
