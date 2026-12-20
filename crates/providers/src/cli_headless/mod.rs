//! Headless local CLI provider transports (`claude`, `agy`, `codex`, `opencode`).
//! Executes each operator-signed-in CLI through its official non-interactive protocol
//! without extracting credentials or calling unofficial endpoints.

mod antigravity;
mod claude;
mod codex;
mod opencode;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Instant,
};

use rushdino_common::{
    models::{Message, Role, UserAttachment},
    provider_failure::ProviderFailure,
    AppError, Result,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};
use uuid::Uuid;

use crate::{
    spawn_stream,
    types::{ChatChunk, ChatRequest, ChatResponse, CliBackendKind, Usage},
};

#[derive(Debug, Clone)]
pub struct CliHeadlessProvider {
    pub backend: CliBackendKind,
    pub binary: PathBuf,
    pub home: PathBuf,
    pub model: String,
}

impl CliHeadlessProvider {
    pub fn new(backend: CliBackendKind, binary: PathBuf, home: PathBuf, model: String) -> Self {
        Self {
            backend,
            binary,
            home,
            model: model.trim().to_owned(),
        }
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        let rx = self.stream_chat(request).await?;
        ChatResponse::collect(rx).await
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        match self.backend {
            CliBackendKind::Claude => claude::stream(self, request).await,
            CliBackendKind::Antigravity => antigravity::stream(self, request).await,
            CliBackendKind::Codex => codex::stream(self, request).await,
            CliBackendKind::OpenCode => opencode::stream(self, request).await,
        }
    }
}

/// Joins system prompt layers (or falls back to `Role::System` messages).
pub(super) fn extract_system_prompt(request: &ChatRequest) -> Option<String> {
    if let Some(layers) = &request.system_layers {
        let joined = layers
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    let from_messages = request
        .messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (!from_messages.is_empty()).then_some(from_messages)
}

/// Formats non-system conversation turns into one prompt string for stateless CLI invocations.
pub(super) fn format_conversation_prompt(messages: &[Message]) -> String {
    let turns: Vec<&Message> = messages.iter().filter(|m| m.role != Role::System).collect();
    if turns.is_empty() {
        return "Continue.".to_owned();
    }
    if turns.len() == 1 && turns[0].role == Role::User {
        let content = turns[0].content.trim();
        return if content.is_empty() {
            "Continue.".to_owned()
        } else {
            content.to_owned()
        };
    }

    let last_user_idx = turns.iter().rposition(|m| m.role == Role::User);
    let mut history_lines = Vec::new();
    for (idx, msg) in turns.iter().enumerate() {
        if Some(idx) == last_user_idx {
            continue;
        }
        let role = match msg.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
            Role::Tool => "Tool",
            Role::System => continue,
        };
        let content = msg.content.trim();
        if !content.is_empty() {
            history_lines.push(format!("{role}: {content}"));
        }
    }

    let current = last_user_idx
        .map(|idx| turns[idx].content.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Continue.");

    if history_lines.is_empty() {
        current.to_owned()
    } else {
        format!(
            "[Conversation history]\n{}\n\n[Current user message]\n{}",
            history_lines.join("\n\n"),
            current
        )
    }
}

pub(super) fn latest_user_attachments(messages: &[Message]) -> &[UserAttachment] {
    messages
        .iter()
        .rev()
        .find(|m| m.role == Role::User && m.is_ephemeral != Some(true))
        .map(|m| m.attachments.as_slice())
        .unwrap_or(&[])
}

pub(super) fn attachment_ext(mime_type: &str, filename: Option<&str>) -> &'static str {
    if let Some(ext) = filename
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
    {
        return match ext.as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpg",
            "webp" => "webp",
            "gif" => "gif",
            "pdf" => "pdf",
            _ => "bin",
        };
    }
    match mime_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "application/pdf" => "pdf",
        _ => "bin",
    }
}

pub(super) fn prompt_with_system(system_prompt: Option<&str>, user_prompt: &str) -> String {
    match system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sys) => format!("[System instructions]\n{sys}\n\n[User message]\n{user_prompt}"),
        None => user_prompt.to_owned(),
    }
}

/// RAII temporary directory (`0700` on Unix) removed when the turn finishes or drops.
pub(super) struct TempWorkDir {
    path: PathBuf,
}

impl TempWorkDir {
    pub(super) fn new(prefix: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { path: dir })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn write_secret_file(&self, relative: &str, content: &str) -> Result<PathBuf> {
        self.write_secret_bytes(relative, content.as_bytes())
    }

    pub(super) fn write_secret_bytes(&self, relative: &str, content: &[u8]) -> Result<PathBuf> {
        let target = self.path.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&target)?;
            file.write_all(content)?;
        }
        #[cfg(not(unix))]
        {
            fs::write(&target, content)?;
        }
        Ok(target)
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(super) fn build_cli_command(binary: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("NO_COLOR", "1");
    if !home.as_os_str().is_empty() {
        cmd.env("HOME", home);
    }
    cmd
}

pub(super) trait NdjsonCliHandler: Send + 'static {
    fn on_line(
        &mut self,
        line: &str,
        started: Instant,
        first_token: &mut Option<i64>,
    ) -> std::result::Result<Vec<ChatChunk>, ProviderFailure>;

    fn on_eof(
        &mut self,
        status: std::process::ExitStatus,
        stderr: &str,
        started: Instant,
        first_token: Option<i64>,
    ) -> Vec<ChatChunk>;
}

pub(super) fn run_ndjson_cli<H: NdjsonCliHandler>(
    mut cmd: Command,
    stdin_payload: Option<String>,
    temp_guard: Option<TempWorkDir>,
    mut handler: H,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Provider(format!("Failed to launch CLI provider: {e}")))?;

    let mut stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::Provider("CLI stdout pipe was unavailable".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::Provider("CLI stderr pipe was unavailable".into()))?;

    let (tx, rx) = mpsc::channel(64);
    let started = Instant::now();

    spawn_stream(tx.clone(), async move {
        let _guard = temp_guard;

        if let (Some(mut pipe), Some(payload)) = (stdin.take(), stdin_payload) {
            if let Err(err) = pipe.write_all(payload.as_bytes()).await {
                let _ = child.kill().await;
                let _ = tx
                    .send(ChatChunk::failed(ProviderFailure::stream(format!(
                        "Failed to write prompt to CLI stdin: {err}"
                    ))))
                    .await;
                return;
            }
            let _ = pipe.flush().await;
            let _ = pipe.shutdown().await;
        } else {
            drop(stdin);
        }

        let stderr_task = tokio::spawn(read_stderr_bounded(stderr));
        let mut lines = BufReader::new(stdout).lines();
        let mut first_token: Option<i64> = None;
        let mut failed_early = false;

        loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    match handler.on_line(trimmed, started, &mut first_token) {
                        Ok(chunks) => {
                            for chunk in chunks {
                                let is_done = chunk.done;
                                if tx.send(chunk).await.is_err() {
                                    let _ = child.kill().await;
                                    return;
                                }
                                if is_done {
                                    break;
                                }
                            }
                        }
                        Err(failure) => {
                            failed_early = true;
                            let _ = child.kill().await;
                            let _ = tx.send(ChatChunk::failed(failure)).await;
                            break;
                        }
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    failed_early = true;
                    let _ = child.kill().await;
                    let _ = tx
                        .send(ChatChunk::failed(ProviderFailure::stream(format!(
                            "Failed reading CLI output stream: {err}"
                        ))))
                        .await;
                    break;
                }
            }
        }

        let status = child.wait().await;
        let stderr_text = tokio::time::timeout(std::time::Duration::from_secs(2), stderr_task)
            .await
            .ok()
            .and_then(|res| res.ok())
            .unwrap_or_default();

        if !failed_early {
            let eof_chunks = match status {
                Ok(exit_status) => handler.on_eof(exit_status, &stderr_text, started, first_token),
                Err(err) => vec![ChatChunk::failed(ProviderFailure::stream(format!(
                    "CLI process failed: {err}"
                )))],
            };
            for chunk in eof_chunks {
                if tx.send(chunk).await.is_err() {
                    break;
                }
            }
        }
    });

    Ok(rx)
}

async fn read_stderr_bounded(mut stderr: tokio::process::ChildStderr) -> String {
    let mut captured = Vec::new();
    let mut buf = [0_u8; 4096];
    while let Ok(n) = stderr.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let left = 16384_usize.saturating_sub(captured.len());
        if left == 0 {
            break;
        }
        captured.extend_from_slice(&buf[..n.min(left)]);
    }
    String::from_utf8_lossy(&captured).trim().to_owned()
}

pub(super) fn done_chunk(
    usage: Option<Usage>,
    finish_reason: &str,
    started: Instant,
    first_token: Option<i64>,
) -> ChatChunk {
    let mut chunk = ChatChunk::end();
    chunk.usage = usage;
    chunk.finish_reason = Some(finish_reason.to_owned());
    chunk.total_ms = Some(started.elapsed().as_millis() as i64);
    chunk.ttft_ms = first_token;
    chunk
}

pub(super) fn record_ttft(first_token: &mut Option<i64>, started: Instant) {
    if first_token.is_none() {
        *first_token = Some(started.elapsed().as_millis() as i64);
    }
}

pub(super) fn first_non_empty_stderr(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

#[cfg(all(test, unix))]
#[path = "cli_headless_tests.rs"]
mod tests;
