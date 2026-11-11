#[cfg(target_os = "macos")]
mod protocol;

use std::path::Path;

use crate::codex_oauth::CodexOAuthAuth;
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};

/// Pins image scratches only while polling `future`; spawned tasks do not inherit it.
#[cfg(all(target_os = "macos", feature = "test-support"))]
pub async fn with_scratch_in_for_tests<F: std::future::Future>(
    parent: std::path::PathBuf,
    future: F,
) -> F::Output {
    SCRATCH_IN_FOR_TESTS.scope(parent, future).await
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
tokio::task_local! {
    static SCRATCH_IN_FOR_TESTS: std::path::PathBuf;
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
fn scratch_in_for_tests() -> Option<std::path::PathBuf> {
    SCRATCH_IN_FOR_TESTS.try_with(Clone::clone).ok()
}

#[cfg(all(test, target_os = "macos", feature = "test-support"))]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(target_os = "macos")]
pub(crate) async fn generate(
    binary: &Path,
    auth: CodexOAuthAuth,
    prompt: &str,
    resolution: &str,
    aspect_ratio: Option<&str>,
) -> Result<Vec<u8>> {
    use std::time::Duration;

    use crate::codex_app_server::{launch, AppServer, Launch};

    const WALL_TIME_LIMIT: Duration = Duration::from_secs(300);

    if !Path::new(rushdino_security::confinement::SANDBOX_EXEC).is_file() {
        return Err(unsupported());
    }
    if prompt.trim().is_empty()
        || prompt.len() > 32 * 1024
        || !valid_format_value(resolution)
        || aspect_ratio.is_some_and(|value| !valid_format_value(value))
        || auth.access_token.is_empty()
        || auth.access_token.len() > 64 * 1024
        || auth.account_id.is_empty()
        || auth.account_id.len() > 1024
        || auth
            .plan_type
            .as_ref()
            .is_some_and(|value| value.len() > 128)
    {
        return Err(AppError::Validation(
            "Codex image generation received unsupported input".to_owned(),
        ));
    }

    let AppServer {
        mut process,
        stdin,
        stdout,
        scratch,
    } = launch(
        binary,
        &Launch {
            scratch_prefix: "rushdino-codex-image-",
            features: FEATURES,
            unavailable,
            #[cfg(feature = "test-support")]
            scratch_in: scratch_in_for_tests(),
        },
    )
    .await?;
    let result = tokio::time::timeout(
        WALL_TIME_LIMIT,
        run_protocol(
            stdin,
            stdout,
            &auth,
            prompt,
            resolution,
            aspect_ratio,
            &scratch,
        ),
    )
    .await
    .unwrap_or_else(|_| {
        Err(AppError::Agent(
            "Codex image generation timed out; reconnect OpenAI and try again".to_owned(),
        ))
    });
    process.stop().await;
    result
}

#[cfg(not(target_os = "macos"))]
pub(crate) async fn generate(
    _binary: &Path,
    _auth: CodexOAuthAuth,
    _prompt: &str,
    _resolution: &str,
    _aspect_ratio: Option<&str>,
) -> Result<Vec<u8>> {
    Err(unsupported())
}

#[cfg(target_os = "macos")]
async fn run_protocol(
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    auth: &CodexOAuthAuth,
    prompt: &str,
    resolution: &str,
    aspect_ratio: Option<&str>,
    scratch: &Path,
) -> Result<Vec<u8>> {
    use serde_json::{json, Value};

    let mut protocol = protocol::Client::new(stdin, stdout);
    protocol
        .request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "rushdino-image",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": {"experimentalApi": true},
            }),
        )
        .await?;
    protocol.notify("initialized", json!({})).await?;
    protocol
        .request(
            "account/login/start",
            json!({
                "type": "chatgptAuthTokens",
                "accessToken": auth.access_token,
                "chatgptAccountId": auth.account_id,
                "chatgptPlanType": auth.plan_type,
            }),
        )
        .await?;

    let capabilities = protocol
        .request("modelProvider/capabilities/read", json!({}))
        .await?;
    if capabilities["imageGeneration"] != Value::Bool(true) {
        return Err(unavailable());
    }
    let models = protocol.request("model/list", json!({})).await?;
    let model = models["data"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item["isDefault"] == Value::Bool(true))
        })
        .ok_or_else(unavailable)?;
    let effort = model["supportedReasoningEfforts"]
        .as_array()
        .and_then(|efforts| {
            efforts
                .iter()
                .find(|effort| effort["reasoningEffort"] == "low")
        })
        .map(|_| "low");
    let model = model["model"]
        .as_str()
        .filter(|model| !model.is_empty())
        .ok_or_else(unavailable)?;

    let cwd = scratch.to_string_lossy();
    let thread = protocol
        .request(
            "thread/start",
            json!({
                "model": model,
                "cwd": cwd,
                "ephemeral": true,
                "sandbox": "read-only",
                "approvalPolicy": "never",
                "baseInstructions": "You only generate images with the built-in image generation tool. Do not call shell, exec, file editing, network, browser or any other tools. Generate exactly one actual image and stop. Do not return a description or a prompt instead of the image.",
                "runtimeWorkspaceRoots": [cwd],
                "environments": [],
                "disabledPluginIds": [],
                "config": {"web_search": "disabled", "features": crate::codex_app_server::features_json(FEATURES)},
            }),
        )
        .await?;
    let thread_id = thread["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(unavailable)?
        .to_owned();

    let mut request = format!(
        "Use your built-in image generation tool to create exactly one actual image now. Requested resolution: {resolution}."
    );
    if let Some(aspect_ratio) = aspect_ratio {
        request.push_str(&format!(" Requested aspect ratio: {aspect_ratio}."));
    }
    request.push_str("\n\nImage prompt:\n");
    request.push_str(prompt);
    let turn = protocol
        .request(
            "turn/start",
            json!({
                "threadId": thread_id,
                "effort": effort,
                "input": [{"type": "text", "text": request}],
                "approvalPolicy": "never",
            }),
        )
        .await?;
    let turn_id = turn["turn"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AppError::Agent("Codex image generation returned no turn identity".into()))?
        .to_owned();
    protocol.image_result(&thread_id, &turn_id).await
}

#[cfg(target_os = "macos")]
const FEATURES: &crate::codex_app_server::Features = &[
    ("image_generation", true),
    ("shell_tool", false),
    ("unified_exec", false),
    ("apps", false),
    ("plugins", false),
    ("multi_agent", false),
    ("view_image", false),
    ("in_app_browser", false),
    ("browser_use", false),
    ("browser_use_full_cdp_access", false),
    ("browser_use_external", false),
    ("computer_use", false),
    ("web_search_request", false),
];

#[cfg(target_os = "macos")]
fn valid_format_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, ':' | '/' | '.' | '-' | '_')
        })
}

fn unsupported() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex image generation requires macOS process confinement".into(),
    })
}

#[cfg(target_os = "macos")]
fn unavailable() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex image generation is unavailable; reconnect OpenAI and try again".into(),
    })
}
