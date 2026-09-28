#[cfg(target_os = "macos")]
mod protocol;

use std::path::Path;

use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct CodexImageAuth {
    pub access_token: String,
    pub account_id: String,
    pub plan_type: Option<String>,
}

#[cfg(target_os = "macos")]
pub(crate) async fn generate(
    binary: &Path,
    auth: CodexImageAuth,
    prompt: &str,
    resolution: &str,
    aspect_ratio: Option<&str>,
) -> Result<Vec<u8>> {
    use std::{
        fs,
        path::{Path as FsPath, PathBuf},
        process::Stdio,
        time::Duration,
    };

    use rushdino_common::init;
    use rushdino_security::confinement::{compile, DomainGrant};
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
    const WALL_TIME_LIMIT: Duration = Duration::from_secs(300);

    if !FsPath::new(SANDBOX_EXEC).is_file() {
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

    let binary = binary.canonicalize().map_err(|_| unavailable())?;
    if !binary.is_file() {
        return Err(unavailable());
    }
    let binary_dir = binary.parent().ok_or_else(unavailable)?.to_path_buf();
    let scratch_guard = tempfile::Builder::new()
        .prefix("rushdino-codex-image-")
        .tempdir()
        .map_err(|_| unavailable())?;
    let scratch = scratch_guard
        .path()
        .canonicalize()
        .map_err(|_| unavailable())?;
    let home = scratch.join("home");
    let codex_home = scratch.join("codex-home");
    let tmp = scratch.join("tmp");
    for path in [&home, &codex_home, &tmp] {
        fs::create_dir(path).map_err(|_| unavailable())?;
    }
    fs::write(codex_home.join("config.toml"), isolated_config()).map_err(|_| unavailable())?;

    let mut protected = Vec::new();
    for candidate in [
        init::canonical_home_dir(),
        std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .unwrap_or_default(),
    ] {
        if !candidate.as_os_str().is_empty() {
            if let Ok(path) = candidate.canonicalize() {
                if !protected.contains(&path) {
                    protected.push(path);
                }
            }
        }
    }
    if protected.iter().any(|path| scratch.starts_with(path)) {
        return Err(unavailable());
    }

    let ca_bundle = FsPath::new("/private/etc/ssl/cert.pem")
        .canonicalize()
        .map_err(|_| unavailable())?;
    let mut read_roots = vec![binary.clone(), ca_bundle.clone()];
    for candidate in ["/Library/Developer/CommandLineTools"] {
        if let Ok(path) = FsPath::new(candidate).canonicalize() {
            if !read_roots.contains(&path) {
                read_roots.push(path);
            }
        }
    }
    if read_roots
        .iter()
        .any(|root| protected.iter().any(|path| root.starts_with(path)))
    {
        return Err(unavailable());
    }

    let grant = DomainGrant {
        workspace: scratch.clone(),
        scratch: scratch.clone(),
        read_roots,
        protected,
        outputs: None,
    };
    let mut profile = compile(&grant).map_err(|_| unavailable())?.profile;
    profile.push_str(
        "(allow network-outbound (remote tcp \"*:443\"))\n\
         (allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n\
         (allow mach-lookup\n\
           (global-name \"com.apple.mDNSResponder\")\n\
           (global-name \"com.apple.cfprefsd.daemon\")\n\
           (global-name \"com.apple.cfprefsd.agent\")\n\
           (local-name \"com.apple.cfprefsd.agent\"))\n\
         (allow user-preference-read (preference-domain \"com.openai.codex\"))\n\
         (allow ipc-posix-shm-read* (ipc-posix-name-prefix \"apple.cfprefs.\"))\n",
    );

    let search_path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", binary_dir.display());
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-p")
        .arg(profile)
        .arg(&binary)
        .arg("app-server")
        .arg("--stdio")
        .current_dir(&scratch)
        .env_clear()
        .env("PATH", search_path)
        .env("HOME", &home)
        .env("CODEX_HOME", &codex_home)
        .env("TMPDIR", &tmp)
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env("NO_COLOR", "1")
        .env("SSL_CERT_FILE", &ca_bundle)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);

    let mut child = command.spawn().map_err(|_| unavailable())?;
    let group = ProcessGroup::new(child.id());
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        group.kill();
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(unavailable());
    };
    let mut stderr_drain = tokio::spawn(async move {
        let mut stderr = stderr;
        let mut buffer = [0; 8192];
        while stderr.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
    });
    let mut process = Process {
        child,
        group,
        _scratch: scratch_guard,
    };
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
    if tokio::time::timeout(Duration::from_secs(2), &mut stderr_drain)
        .await
        .is_err()
    {
        stderr_drain.abort();
    }
    result
}

#[cfg(not(target_os = "macos"))]
pub(crate) async fn generate(
    _binary: &Path,
    _auth: CodexImageAuth,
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
    auth: &CodexImageAuth,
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
                "config": {"web_search": "disabled", "features": features()},
            }),
        )
        .await?;
    let thread_id = thread["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(unavailable)?
        .to_owned();

    let mut request =
        format!("Use your built-in image generation tool to create exactly one actual image now. Requested resolution: {resolution}.");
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
fn features() -> serde_json::Value {
    serde_json::json!({
        "image_generation": true,
        "shell_tool": false,
        "unified_exec": false,
        "apps": false,
        "plugins": false,
        "multi_agent": false,
        "view_image": false,
        "in_app_browser": false,
        "browser_use": false,
        "browser_use_full_cdp_access": false,
        "browser_use_external": false,
        "computer_use": false,
        "web_search_request": false,
    })
}

#[cfg(target_os = "macos")]
fn isolated_config() -> &'static str {
    "web_search = \"disabled\"\ncli_auth_credentials_store = \"ephemeral\"\n[features]\nimage_generation = true\nshell_tool = false\nunified_exec = false\
     \napps = false\nplugins = false\nmulti_agent = false\nview_image = false\
     \nin_app_browser = false\nbrowser_use = false\nbrowser_use_full_cdp_access = false\
     \nbrowser_use_external = false\ncomputer_use = false\nweb_search_request = false\n"
}

#[cfg(target_os = "macos")]
fn valid_format_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, ':' | '/' | '.' | '-' | '_')
        })
}

#[cfg(target_os = "macos")]
struct ProcessGroup(Option<libc::pid_t>);

#[cfg(target_os = "macos")]
impl ProcessGroup {
    fn new(pid: Option<u32>) -> Self {
        Self(pid.map(|pid| pid as libc::pid_t))
    }

    fn kill(&self) {
        if let Some(pid) = self.0 {
            // SAFETY: the process was started as the leader of this group.
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(target_os = "macos")]
struct Process {
    child: tokio::process::Child,
    group: ProcessGroup,
    _scratch: tempfile::TempDir,
}

#[cfg(target_os = "macos")]
impl Drop for Process {
    fn drop(&mut self) {
        self.group.kill();
    }
}

#[cfg(target_os = "macos")]
impl Process {
    async fn stop(&mut self) {
        self.group.kill();
        match tokio::time::timeout(std::time::Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(_)) => {}
            _ => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
            }
        }
    }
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
