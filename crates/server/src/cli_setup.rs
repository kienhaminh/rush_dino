//! Installing and signing in to the coding agent CLIs on the server's machine, for a desktop on
//! another machine: the server runs each vendor's install script into its own HOME, and each
//! CLI's sign-in that needs no browser here, and hands the desktop the page to open with the code
//! to type there (Codex) or a field for the code that page shows (Claude Code). Each run is a
//! session the desktop polls until it is done.

use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::local_cli::LocalCliProbe;

/// How long a sign-in waits for the person; Codex's device code lasts 15 minutes.
const SIGN_IN_TTL: Duration = Duration::from_secs(15 * 60);
const INSTALL_TTL: Duration = Duration::from_secs(10 * 60);
/// A finished session stays readable this long, so a desktop that polls late still sees how it
/// ended.
const KEEP_FINISHED: Duration = Duration::from_secs(10 * 60);
const MAX_ACTIVE: usize = 4;
const MAX_SCRIPT_BYTES: usize = 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_CODE_CHARS: usize = 4096;
/// How long the output pipes may stay open after the CLI exits (a child it left behind).
const DRAIN_WAIT: Duration = Duration::from_secs(2);

/// One coding agent CLI the server can install and, for some, sign in to.
pub struct CliRecipe {
    /// The id `GET /api/providers/clis` gives it.
    pub id: &'static str,
    pub name: &'static str,
    pub binary: &'static str,
    /// The vendor's install script, and the shell it is written for.
    pub installer: (&'static str, &'static str),
    /// The vendor's own page on installing it and signing in.
    pub guide: &'static str,
    pub sign_in: Option<SignInRecipe>,
}

/// A sign-in that prints the page to open instead of needing a browser on this machine.
pub struct SignInRecipe {
    pub args: &'static [&'static str],
    /// The page shows a code the person pastes back (Claude Code); otherwise the CLI prints a
    /// code the person types on the page (Codex).
    pub asks_for_code: bool,
}

pub const RECIPES: &[CliRecipe] = &[
    CliRecipe {
        id: "codex",
        name: "OpenAI Codex",
        binary: "codex",
        installer: ("https://chatgpt.com/codex/install.sh", "sh"),
        guide: "https://developers.openai.com/codex/cli",
        sign_in: Some(SignInRecipe {
            args: &["login", "--device-auth"],
            asks_for_code: false,
        }),
    },
    CliRecipe {
        id: "claude",
        name: "Claude Code",
        binary: "claude",
        installer: ("https://claude.ai/install.sh", "bash"),
        guide: "https://code.claude.com/docs/en/setup",
        sign_in: Some(SignInRecipe {
            args: &["auth", "login", "--claudeai"],
            asks_for_code: true,
        }),
    },
    CliRecipe {
        id: "antigravity",
        name: "Google Antigravity",
        binary: "agy",
        installer: ("https://antigravity.google/cli/install.sh", "bash"),
        guide: "https://antigravity.google/docs/cli/install",
        sign_in: None,
    },
    CliRecipe {
        id: "opencode",
        name: "OpenCode",
        binary: "opencode",
        installer: ("https://opencode.ai/v2/install", "bash"),
        guide: "https://opencode.ai/v2/docs",
        sign_in: None,
    },
];

pub fn recipe(id: &str) -> Result<&'static CliRecipe> {
    RECIPES
        .iter()
        .find(|recipe| recipe.id == id)
        .ok_or_else(|| AppError::NotFound(format!("No coding agent CLI named {id}")))
}

/// Whether the server can run the CLI `id`'s sign-in and hand back the page to open.
pub fn signs_in_from_app(id: &str) -> bool {
    recipe(id).is_ok_and(|recipe| recipe.sign_in.is_some())
}

/// The vendor's page on installing and signing in to the CLI `id`.
pub fn install_guide(id: &str) -> Option<&'static str> {
    recipe(id).ok().map(|recipe| recipe.guide)
}

/// The command a person runs in a terminal to install the CLI `id` by hand: the same vendor
/// script the server's Install runs. None on Windows, where the server installs nothing.
pub fn install_command(id: &str) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    let (url, shell) = recipe(id).ok()?.installer;
    Some(format!("curl -fsSL {url} | {shell}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupKind {
    Install,
    SignIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupState {
    Running,
    /// Waiting for the person: open `url`, then type `code` there or paste the page's code back.
    Waiting,
    Done,
    Failed,
    Cancelled,
}

impl SetupState {
    fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// What a desktop shows for one install or sign-in.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupView {
    pub id: String,
    pub cli: &'static str,
    pub kind: SetupKind,
    pub state: SetupState,
    /// The sign-in page to open on the person's own computer.
    pub url: Option<String>,
    /// The one-time code to type on that page.
    pub code: Option<String>,
    /// The page shows a code to paste back with `POST …/code`.
    pub asks_for_code: bool,
    /// What it is doing now, or why it failed.
    pub message: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendCodeBody {
    pub code: String,
}

/// What a session runs.
pub enum Job {
    /// Downloads the install script into `scratch` and runs it with `shell`, then looks for
    /// `binary` where RushDino finds CLIs.
    Install {
        url: String,
        shell: String,
        binary: &'static str,
        client: reqwest::Client,
        home: PathBuf,
        scratch: PathBuf,
        probe: LocalCliProbe,
    },
    SignIn {
        program: PathBuf,
        args: Vec<String>,
        home: PathBuf,
        asks_for_code: bool,
    },
}

struct Session {
    view: Mutex<SetupView>,
    finished_at: Mutex<Option<Instant>>,
    code_tx: mpsc::Sender<String>,
    cancel: CancellationToken,
}

impl Session {
    fn view(&self) -> SetupView {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update(&self, change: impl FnOnce(&mut SetupView)) {
        let mut view = self.view.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut view);
        if view.state.is_finished() {
            let mut finished = self.finished_at.lock().unwrap_or_else(|e| e.into_inner());
            finished.get_or_insert_with(Instant::now);
        }
    }

    fn finish(&self, state: SetupState, message: Option<String>) {
        self.update(|view| {
            if !view.state.is_finished() {
                view.state = state;
                view.message = message;
            }
        });
    }

    fn expired(&self) -> bool {
        self.finished_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() > KEEP_FINISHED)
    }
}

/// Every install and sign-in the server is running or ran lately.
#[derive(Default)]
pub struct CliSetupRegistry {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

impl CliSetupRegistry {
    /// Starts `job` for `cli`, or returns the unfinished session already doing that. `after`
    /// runs once the job succeeds, before the session reads done.
    pub fn start(
        &self,
        cli: &'static str,
        kind: SetupKind,
        job: Job,
        after: impl Future<Output = ()> + Send + 'static,
    ) -> Result<SetupView> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, session| !session.expired());
        if let Some(running) = sessions.values().find(|session| {
            let view = session.view();
            view.cli == cli && view.kind == kind && !view.state.is_finished()
        }) {
            return Ok(running.view());
        }
        let active = sessions
            .values()
            .filter(|session| !session.view().state.is_finished())
            .count();
        if active >= MAX_ACTIVE {
            return Err(AppError::Conflict(
                "Too many installs and sign-ins are running on the server; wait for one to finish"
                    .into(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        let asks_for_code = matches!(
            job,
            Job::SignIn {
                asks_for_code: true,
                ..
            }
        );
        let (code_tx, code_rx) = mpsc::channel(1);
        let session = Arc::new(Session {
            view: Mutex::new(SetupView {
                id: id.clone(),
                cli,
                kind,
                state: SetupState::Running,
                url: None,
                code: None,
                asks_for_code,
                message: None,
            }),
            finished_at: Mutex::new(None),
            code_tx,
            cancel: CancellationToken::new(),
        });
        sessions.insert(id, session.clone());
        let view = session.view();
        tokio::spawn(run(session, job, code_rx, after));
        Ok(view)
    }

    pub fn get(&self, id: &str) -> Result<SetupView> {
        Ok(self.session(id)?.view())
    }

    /// Hands the code the sign-in page showed to the CLI waiting for it.
    pub fn send_code(&self, id: &str, code: &str) -> Result<SetupView> {
        let session = self.session(id)?;
        let view = session.view();
        if !view.asks_for_code || view.state != SetupState::Waiting {
            return Err(AppError::Conflict(
                "This sign-in is not waiting for a code".into(),
            ));
        }
        let code = code.trim();
        if code.is_empty()
            || code.chars().count() > MAX_CODE_CHARS
            || code.chars().any(char::is_control)
        {
            return Err(AppError::Validation(
                "Paste the code the sign-in page shows".into(),
            ));
        }
        session
            .code_tx
            .try_send(code.to_owned())
            .map_err(|_| AppError::Conflict("A code is already on its way".into()))?;
        session.update(|view| {
            view.state = SetupState::Running;
            view.message = Some("Checking the code".into());
        });
        Ok(session.view())
    }

    /// Stops a running install or sign-in; a finished one stays as it ended.
    pub fn cancel(&self, id: &str) -> Result<SetupView> {
        let session = self.session(id)?;
        session.cancel.cancel();
        session.finish(SetupState::Cancelled, None);
        Ok(session.view())
    }

    fn session(&self, id: &str) -> Result<Arc<Session>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, session| !session.expired());
        sessions
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("No install or sign-in {id}")))
    }
}

async fn run(
    session: Arc<Session>,
    job: Job,
    code_rx: mpsc::Receiver<String>,
    after: impl Future<Output = ()> + Send,
) {
    let outcome = match job {
        Job::Install {
            url,
            shell,
            binary,
            client,
            home,
            scratch,
            probe,
        } => {
            install(
                &session, &url, &shell, binary, &client, &home, &scratch, &probe,
            )
            .await
        }
        Job::SignIn {
            program,
            args,
            home,
            asks_for_code,
        } => sign_in(&session, &program, &args, &home, asks_for_code, code_rx).await,
    };
    match outcome {
        Ok(message) => {
            after.await;
            session.finish(SetupState::Done, message);
        }
        Err(Stop::Cancelled) => session.finish(SetupState::Cancelled, None),
        Err(Stop::Failed(message)) => session.finish(SetupState::Failed, Some(message)),
    }
}

enum Stop {
    Cancelled,
    Failed(String),
}

#[allow(clippy::too_many_arguments)]
async fn install(
    session: &Session,
    url: &str,
    shell: &str,
    binary: &str,
    client: &reqwest::Client,
    home: &Path,
    scratch: &Path,
    probe: &LocalCliProbe,
) -> std::result::Result<Option<String>, Stop> {
    session.update(|view| view.message = Some("Downloading the installer".into()));
    let script = tokio::select! {
        () = session.cancel.cancelled() => return Err(Stop::Cancelled),
        script = fetch_script(client, url) => script.map_err(Stop::Failed)?,
    };
    tokio::fs::create_dir_all(scratch)
        .await
        .map_err(|e| Stop::Failed(format!("Could not save the installer: {e}")))?;
    let path = scratch.join(format!("{}.sh", session.view().id));
    tokio::fs::write(&path, &script)
        .await
        .map_err(|e| Stop::Failed(format!("Could not save the installer: {e}")))?;
    session.update(|view| view.message = Some("Running the installer".into()));

    let mut command = Command::new(shell);
    command
        .arg(&path)
        .env("HOME", home)
        .env("PATH", path_with_home_bin(home))
        .env("NO_COLOR", "1")
        .env("CODEX_NON_INTERACTIVE", "1")
        .stdin(Stdio::null());
    let ran = run_command(session, command, INSTALL_TTL, None, false).await;
    let _ = tokio::fs::remove_file(&path).await;
    ran?;
    match probe.locate(binary) {
        Some(found) => Ok(Some(format!("Installed at {}", found.display()))),
        None => Err(Stop::Failed(format!(
            "The installer finished, but `{binary}` is not in a folder RushDino searches"
        ))),
    }
}

async fn sign_in(
    session: &Session,
    program: &Path,
    args: &[String],
    home: &Path,
    asks_for_code: bool,
    code_rx: mpsc::Receiver<String>,
) -> std::result::Result<Option<String>, Stop> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env("HOME", home)
        .env("NO_COLOR", "1")
        .stdin(if asks_for_code {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    run_command(session, command, SIGN_IN_TTL, Some(code_rx), true).await?;
    Ok(None)
}

/// Runs `command` to its end, keeping its output, and for a sign-in reading the page and code
/// out of it and passing pasted codes to its input.
async fn run_command(
    session: &Session,
    mut command: Command,
    ttl: Duration,
    mut code_rx: Option<mpsc::Receiver<String>>,
    reads_prompt: bool,
) -> std::result::Result<(), Stop> {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|e| Stop::Failed(format!("Could not start it: {e}")))?;
    let mut stdin = child.stdin.take();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel();
    forward(child.stdout.take(), out_tx.clone());
    forward(child.stderr.take(), out_tx);

    let mut output = Vec::new();
    let deadline = tokio::time::sleep(ttl);
    tokio::pin!(deadline);
    let status = loop {
        tokio::select! {
            () = session.cancel.cancelled() => {
                stop(&mut child).await;
                return Err(Stop::Cancelled);
            }
            () = &mut deadline => {
                stop(&mut child).await;
                return Err(Stop::Failed(format!(
                    "Stopped after {} minutes without finishing",
                    ttl.as_secs() / 60
                )));
            }
            Some(chunk) = out_rx.recv() => {
                keep_output(&mut output, &chunk);
                if reads_prompt {
                    show_prompt(session, &output);
                }
            }
            Some(code) = recv_code(&mut code_rx) => {
                // A terminal would echo the line; without it the CLI's next words run on from
                // its prompt.
                keep_output(&mut output, b"\n");
                if let Some(input) = stdin.as_mut() {
                    let line = format!("{code}\n");
                    if input.write_all(line.as_bytes()).await.is_err() || input.flush().await.is_err() {
                        stdin = None;
                    }
                }
            }
            status = child.wait() => {
                break status.map_err(|e| Stop::Failed(format!("It stopped unexpectedly: {e}")))?;
            }
        }
    };
    let drained = tokio::time::timeout(DRAIN_WAIT, async {
        while let Some(chunk) = out_rx.recv().await {
            keep_output(&mut output, &chunk);
        }
    });
    let _ = drained.await;
    if status.success() {
        Ok(())
    } else {
        let text = strip_ansi(&String::from_utf8_lossy(&output));
        Err(Stop::Failed(last_line(&text).unwrap_or_else(
            || match status.code() {
                Some(code) => format!("It exited with code {code}"),
                None => "It was stopped".to_owned(),
            },
        )))
    }
}

async fn recv_code(code_rx: &mut Option<mpsc::Receiver<String>>) -> Option<String> {
    match code_rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn stop(child: &mut Child) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(DRAIN_WAIT, child.wait()).await;
}

fn forward(
    pipe: Option<impl AsyncRead + Unpin + Send + 'static>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
) {
    let Some(mut pipe) = pipe else {
        return;
    };
    tokio::spawn(async move {
        let mut buf = vec![0u8; 4096];
        while let Ok(read) = pipe.read(&mut buf).await {
            if read == 0 || tx.send(buf[..read].to_vec()).is_err() {
                break;
            }
        }
    });
}

/// Keeps the start of the output, where the sign-in page and code are, and its end, where a
/// failure says why; the middle of a long install log goes.
fn keep_output(output: &mut Vec<u8>, chunk: &[u8]) {
    output.extend_from_slice(chunk);
    if output.len() > MAX_OUTPUT_BYTES {
        let half = MAX_OUTPUT_BYTES / 2;
        let cut = output.len() - half;
        output.drain(half..cut);
    }
}

fn show_prompt(session: &Session, output: &[u8]) {
    let text = strip_ansi(&String::from_utf8_lossy(output));
    let url = first_url(&text);
    let code = device_code(&text);
    session.update(|view| {
        if view.state.is_finished()
            || (view.url.is_some() && (view.asks_for_code || view.code.is_some()))
        {
            return;
        }
        view.url = url;
        view.code = code;
        if view.url.is_some() && (view.asks_for_code || view.code.is_some()) {
            view.state = SetupState::Waiting;
        }
    });
}

async fn fetch_script(client: &reqwest::Client, url: &str) -> std::result::Result<Vec<u8>, String> {
    let failed = |e: reqwest::Error| format!("Could not download the installer from {url}: {e}");
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    let mut script = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if script.len() + chunk.len() > MAX_SCRIPT_BYTES {
            return Err(format!("The installer at {url} is larger than expected"));
        }
        script.extend_from_slice(&chunk);
    }
    if !script.starts_with(b"#!") {
        return Err(format!("{url} did not return an install script"));
    }
    Ok(script)
}

fn path_with_home_bin(home: &Path) -> std::ffi::OsString {
    let mut dirs = vec![home.join(".local/bin")];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// `text` without terminal color and link sequences.
pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte in `@`..=`~`.
            Some('[') => {
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            // OSC (such as a hyperlink): ends at BEL or ESC `\`.
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn first_url(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    let url = url.trim_end_matches(['.', ',', ')', '"', '\'', '>']);
    (url.len() > "https://".len()).then(|| url.to_owned())
}

/// The one-time code Codex prints on the line after "Enter this one-time code".
pub(crate) fn device_code(text: &str) -> Option<String> {
    let mut lines = text.lines();
    lines.find(|line| line.to_ascii_lowercase().contains("one-time code"))?;
    let code = lines.map(str::trim).find(|line| !line.is_empty())?;
    let looks_like_code = (4..=32).contains(&code.len())
        && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    looks_like_code.then(|| code.to_owned())
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(|line| line.chars().take(400).collect())
}

#[cfg(test)]
#[path = "cli_setup_tests.rs"]
mod tests;
