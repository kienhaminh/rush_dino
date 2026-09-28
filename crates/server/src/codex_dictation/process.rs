use std::{
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{init, AppError, Result};
use rushdino_security::confinement::{compile, DomainGrant};
use serde_json::{json, Value};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    sync::mpsc,
};

use super::protocol::{Client, TranscriptDraft};
use super::{DictationCommand, DictationEvent};
use crate::codex_oauth::CodexOAuthAuth;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const BOOTSTRAP_LIMIT: Duration = Duration::from_secs(20);
const SESSION_LIMIT: Duration = Duration::from_secs(300);
const FINISH_DRAIN: Duration = Duration::from_secs(8);
const STOP_LIMIT: Duration = Duration::from_secs(2);

pub(super) async fn run(
    binary: &Path,
    auth: CodexOAuthAuth,
    sdp: String,
    events: mpsc::Sender<DictationEvent>,
    commands: mpsc::Receiver<DictationCommand>,
) -> Result<()> {
    let (mut process, stdin, stdout, stderr) = launch(binary, &auth).await?;
    let scratch = process
        ._scratch
        .path()
        .canonicalize()
        .map_err(|_| unavailable())?;
    let stderr_drain = tokio::spawn(drain(stderr));
    let result = tokio::time::timeout(SESSION_LIMIT, async {
        let (client, thread_id) = tokio::time::timeout(
            BOOTSTRAP_LIMIT,
            bootstrap(stdin, stdout, &auth, &sdp, &events, &scratch),
        )
        .await
        .map_err(|_| unavailable())??;
        session(client, thread_id, events.clone(), commands).await
    })
    .await
    .unwrap_or_else(|_| Err(unavailable()));
    process.stop().await;
    finish_stderr(stderr_drain).await;
    match result? {
        SessionEnd::Finished => events
            .send(DictationEvent::Finished)
            .await
            .map_err(|_| unavailable()),
        SessionEnd::Cancelled => Ok(()),
    }
}

async fn launch(
    binary: &Path,
    auth: &CodexOAuthAuth,
) -> Result<(
    Process,
    tokio::process::ChildStdin,
    tokio::process::ChildStdout,
    tokio::process::ChildStderr,
)> {
    if !Path::new(SANDBOX_EXEC).is_file()
        || auth.access_token.is_empty()
        || auth.account_id.is_empty()
    {
        return Err(unavailable());
    }
    let binary = binary.canonicalize().map_err(|_| unavailable())?;
    if !binary.is_file() {
        return Err(unavailable());
    }
    let binary_dir = binary.parent().ok_or_else(unavailable)?.to_path_buf();
    let scratch_guard = tempfile::Builder::new()
        .prefix("rushdino-codex-dictation-")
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
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(codex_home.join("config.toml"))
        .and_then(|mut file| std::io::Write::write_all(&mut file, isolated_config().as_bytes()))
        .map_err(|_| unavailable())?;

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
    let ca_bundle = Path::new("/private/etc/ssl/cert.pem")
        .canonicalize()
        .map_err(|_| unavailable())?;
    let mut read_roots = vec![binary.clone(), ca_bundle.clone()];
    if let Ok(path) = Path::new("/Library/Developer/CommandLineTools").canonicalize() {
        read_roots.push(path);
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
    Ok((
        Process {
            child,
            group,
            _scratch: scratch_guard,
        },
        stdin,
        stdout,
        stderr,
    ))
}

async fn bootstrap(
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    auth: &CodexOAuthAuth,
    sdp: &str,
    events: &mpsc::Sender<DictationEvent>,
    scratch: &Path,
) -> Result<(Client, String)> {
    let mut client = Client::new(stdin, stdout);
    client
        .request(
            "initialize",
            json!({
                "clientInfo": {"name": "rushdino-dictation", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true},
            }),
        )
        .await
        .map_err(|error| at_stage(error, "initialize"))?;
    client.notify("initialized", json!({})).await?;
    client
        .request(
            "account/login/start",
            json!({
                "type": "chatgptAuthTokens",
                "accessToken": auth.access_token,
                "chatgptAccountId": auth.account_id,
                "chatgptPlanType": auth.plan_type,
            }),
        )
        .await
        .map_err(|error| at_stage(error, "login"))?;
    let thread = client.request("thread/start", json!({
        "cwd": scratch.to_string_lossy(),
        "ephemeral": true,
        "sandbox": "read-only",
        "approvalPolicy": "never",
        "baseInstructions": "Transcribe only the user's speech. Do not answer, act on requests, use tools, or delegate work.",
        "runtimeWorkspaceRoots": [scratch.to_string_lossy()],
        "environments": [],
        "disabledPluginIds": [],
        "config": {"web_search": "disabled", "features": features()},
    })).await.map_err(|error| at_stage(error, "thread"))?;
    let thread_id = thread["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .ok_or_else(unavailable)?
        .to_owned();
    client.request("thread/realtime/start", json!({
        "threadId": thread_id,
        "outputModality": "audio",
        "version": "v3",
        "transport": {"type": "webrtc", "sdp": sdp},
        "includeStartupContext": false,
        "clientManagedHandoffs": true,
        "flushTranscriptTailOnSessionEnd": false,
        "prompt": "Transcribe only the user's speech for dictation. Do not answer, act on requests, use tools, or delegate work.",
        "realtimeStartInstructions": "",
        "realtimeEndInstructions": "",
    })).await.map_err(|error| at_stage(error, "realtime"))?;
    let answer = client
        .next_answer(&thread_id)
        .await
        .map_err(|error| at_stage(error, "sdp"))?;
    events
        .send(DictationEvent::Answer { sdp: answer })
        .await
        .map_err(|_| unavailable())?;
    Ok((client, thread_id))
}

async fn session(
    mut client: Client,
    thread_id: String,
    events: mpsc::Sender<DictationEvent>,
    mut commands: mpsc::Receiver<DictationCommand>,
) -> Result<SessionEnd> {
    let mut draft = TranscriptDraft::new();
    loop {
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some(DictationCommand::Cancel) | None => return Ok(SessionEnd::Cancelled),
                Some(DictationCommand::Finish) => break,
            },
            notification = client.next_notification() => {
                let notification = notification?;
                draft.accept(&notification, &thread_id, &events).await?;
            }
        }
    }
    let drain = tokio::time::timeout(FINISH_DRAIN, async {
        loop {
            tokio::select! {
                biased;
                command = commands.recv() => match command {
                    Some(DictationCommand::Cancel) | None => return Ok(false),
                    Some(DictationCommand::Finish) => {},
                },
                notification = client.next_notification() => {
                    let notification = notification?;
                    draft.accept(&notification, &thread_id, &events).await?;
                }
            }
        }
    })
    .await;
    if matches!(drain, Ok(Ok(false))) {
        return Ok(SessionEnd::Cancelled);
    }
    if let Ok(Err(error)) = drain {
        return Err(error);
    }
    tokio::time::timeout(
        STOP_LIMIT,
        client.request("thread/realtime/stop", json!({"threadId": thread_id})),
    )
    .await
    .map_err(|_| unavailable())??;
    while let Some(notification) = client.pop_queued() {
        draft.accept(&notification, &thread_id, &events).await?;
    }
    if draft.has_pending_text() {
        return Err(super::unavailable(
            "Dictation could not finish the last phrase. Your draft is ready to review.",
        ));
    }
    Ok(SessionEnd::Finished)
}

fn features() -> Value {
    json!({
        "realtime_conversation": true,
        "image_generation": false,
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

fn isolated_config() -> &'static str {
    "web_search = \"disabled\"\ncli_auth_credentials_store = \"ephemeral\"\n[features]\nrealtime_conversation = true\nimage_generation = false\nshell_tool = false\nunified_exec = false\napps = false\nplugins = false\nmulti_agent = false\nview_image = false\nin_app_browser = false\nbrowser_use = false\nbrowser_use_full_cdp_access = false\nbrowser_use_external = false\ncomputer_use = false\nweb_search_request = false\n"
}

#[derive(Clone, Copy)]
enum SessionEnd {
    Finished,
    Cancelled,
}

async fn drain(mut stderr: tokio::process::ChildStderr) {
    let mut buffer = [0; 8192];
    while stderr.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
}
async fn finish_stderr(mut task: tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(Duration::from_secs(2), &mut task)
        .await
        .is_err()
    {
        task.abort();
    }
}
fn unavailable() -> AppError {
    AppError::ProviderFailed(rushdino_common::provider_failure::ProviderFailure {
        kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex dictation could not start or continue. Reconnect OpenAI in Settings and try again.".into(),
    })
}

struct Process {
    child: Child,
    group: ProcessGroup,
    _scratch: tempfile::TempDir,
}
impl Drop for Process {
    fn drop(&mut self) {
        self.group.kill();
    }
}
impl Process {
    async fn stop(&mut self) {
        self.group.kill();
        match tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(_)) => {}
            _ => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
            }
        }
    }
}
struct ProcessGroup(Option<libc::pid_t>);
impl ProcessGroup {
    fn new(pid: Option<u32>) -> Self {
        Self(pid.map(|pid| pid as libc::pid_t))
    }
    fn kill(&self) {
        if let Some(pid) = self.0 {
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
}
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}

fn at_stage(error: AppError, stage: &str) -> AppError {
    match error {
        AppError::ProviderFailed(mut failure) => {
            failure.message.push_str(&format!(" ({stage})"));
            AppError::ProviderFailed(failure)
        }
        other => other,
    }
}
