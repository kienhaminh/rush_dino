//! Signs this machine in to GitHub through the GitHub CLI's own browser sign-in
//! (`gh auth login --web`): GitHub shows a page that asks for a one-time code, the operator
//! types the code there and approves, and the CLI keeps the token as it would after a sign-in
//! in a terminal. RushDino stores nothing; it reads the account back through
//! [`super::account`]. One sign-in runs at a time.

use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use rushdino_common::{AppError, RefusalKind, Result};
use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    sync::{mpsc, oneshot},
};

/// Where GitHub asks for the code; the CLI names the same page.
pub(crate) const DEVICE_PAGE: &str = "https://github.com/login/device";
/// How long the CLI has to show its code.
const CODE_WAIT: Duration = Duration::from_secs(20);
/// How long the operator has to approve; GitHub's codes last 15 minutes.
const APPROVE_WAIT: Duration = Duration::from_secs(15 * 60);
/// Lines of the CLI's output kept to explain a failure.
const KEPT_LINES: usize = 20;

/// Where a sign-in stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SignIn {
    /// Waits for the operator to enter `code` at `url`.
    Waiting {
        code: String,
        url: String,
    },
    SignedIn,
    Failed {
        reason: String,
    },
}

/// Called once the CLI has signed in.
pub(crate) type OnSignedIn = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

#[derive(Default)]
pub(crate) struct DeviceLogin {
    current: Arc<Mutex<Option<Attempt>>>,
}

struct Attempt {
    id: u64,
    state: SignIn,
    started: Instant,
    cancel: Option<oneshot::Sender<()>>,
}

impl DeviceLogin {
    /// The last sign-in started on this server, if any.
    pub(crate) fn state(&self) -> Option<SignIn> {
        self.lock().as_ref().map(|attempt| attempt.state.clone())
    }

    /// Starts signing in with the CLI at `gh`, or returns the sign-in that already waits for
    /// its code.
    pub(crate) async fn start(&self, gh: PathBuf, on_signed_in: OnSignedIn) -> Result<SignIn> {
        if let Some(attempt) = self.lock().as_ref() {
            if matches!(attempt.state, SignIn::Waiting { .. })
                && attempt.started.elapsed() < APPROVE_WAIT
            {
                return Ok(attempt.state.clone());
            }
        }
        let mut child = tokio::process::Command::new(&gh)
            .args(["auth", "login", "--hostname", "github.com", "--web"])
            .env("PATH", rushdino_agent::shell_runner::shell_path())
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1")
            .env_remove(rushdino_common::config::API_SECRET_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| cli_missing())?;
        let (lines_tx, mut lines) = mpsc::unbounded_channel();
        if let Some(out) = child.stdout.take() {
            forward_lines(out, lines_tx.clone());
        }
        if let Some(err) = child.stderr.take() {
            forward_lines(err, lines_tx);
        }
        let mut seen = Vec::new();
        let mut url = None;
        let found = tokio::time::timeout(CODE_WAIT, async {
            while let Some(line) = lines.recv().await {
                url = url.take().or_else(|| device_page(&line));
                let code = one_time_code(&line);
                keep(&mut seen, line);
                if code.is_some() {
                    return code;
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let Some(code) = found else {
            let _ = child.kill().await;
            return Err(AppError::Provider(failure_reason(
                &seen,
                "The GitHub CLI did not show a sign-in code.",
            )));
        };
        let state = SignIn::Waiting {
            code,
            url: url.unwrap_or_else(|| DEVICE_PAGE.to_owned()),
        };
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let id = {
            let mut current = self.lock();
            if let Some(cancel) = current.as_mut().and_then(|a| a.cancel.take()) {
                let _ = cancel.send(());
            }
            let id = current.as_ref().map_or(1, |attempt| attempt.id + 1);
            *current = Some(Attempt {
                id,
                state: state.clone(),
                started: Instant::now(),
                cancel: Some(cancel_tx),
            });
            id
        };
        let current = Arc::clone(&self.current);
        tokio::spawn(async move {
            let ended = tokio::select! {
                status = child.wait() => Some(status),
                _ = cancel_rx => None,
                () = tokio::time::sleep(APPROVE_WAIT) => None,
            };
            let mut rest = Vec::new();
            while let Ok(line) = lines.try_recv() {
                keep(&mut rest, line);
            }
            let signed_in = matches!(&ended, Some(Ok(status)) if status.success());
            let finished = if signed_in {
                SignIn::SignedIn
            } else if ended.is_none() {
                let _ = child.kill().await;
                SignIn::Failed {
                    reason: "The sign-in was stopped before GitHub approved it.".to_owned(),
                }
            } else {
                SignIn::Failed {
                    reason: failure_reason(&rest, "GitHub did not finish the sign-in."),
                }
            };
            {
                let mut current = current.lock().unwrap_or_else(|e| e.into_inner());
                match current.as_mut() {
                    Some(attempt) if attempt.id == id => {
                        attempt.state = finished;
                        attempt.cancel = None;
                    }
                    // A newer sign-in took its place.
                    _ => return,
                }
            }
            if signed_in {
                on_signed_in().await;
            }
        });
        Ok(state)
    }

    /// Stops the sign-in that waits for its code, if one does.
    pub(crate) fn cancel(&self) {
        if let Some(cancel) = self.lock().as_mut().and_then(|a| a.cancel.take()) {
            let _ = cancel.send(());
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Attempt>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) fn cli_missing() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "github_cli_missing",
        message: "Install the GitHub CLI (gh) on the server's machine to sign in to GitHub."
            .to_owned(),
    }
}

fn forward_lines(
    stream: impl AsyncRead + Unpin + Send + 'static,
    to: mpsc::UnboundedSender<String>,
) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if to.send(line).is_err() {
                break;
            }
        }
    });
}

fn keep(lines: &mut Vec<String>, line: String) {
    let line = line.trim().to_owned();
    if line.is_empty() {
        return;
    }
    if lines.len() == KEPT_LINES {
        lines.remove(0);
    }
    lines.push(line);
}

/// The code in the CLI's "First copy your one-time code: ABCD-1234" line.
fn one_time_code(line: &str) -> Option<String> {
    let (_, rest) = line.split_once("one-time code:")?;
    let code = rest.split_whitespace().next()?;
    let valid = code.len() == 9
        && code.char_indices().all(|(at, c)| {
            if at == 4 {
                c == '-'
            } else {
                c.is_ascii_uppercase() || c.is_ascii_digit()
            }
        });
    valid.then(|| code.to_owned())
}

/// The GitHub page the CLI asks the operator to open, when the line names one.
fn device_page(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|word| word.starts_with("https://github.com/login/device"))
        .map(|word| word.trim_end_matches(['.', ',', ')']).to_owned())
}

/// The CLI's last words, which say what went wrong, else `fallback`.
fn failure_reason(lines: &[String], fallback: &str) -> String {
    lines
        .iter()
        .rev()
        .find(|line| !line.contains("one-time code") && !line.contains("https://"))
        .map(|line| format!("{fallback} The GitHub CLI said: {line}"))
        .unwrap_or_else(|| fallback.to_owned())
}

#[cfg(all(test, unix))]
#[path = "login_tests.rs"]
mod tests;
