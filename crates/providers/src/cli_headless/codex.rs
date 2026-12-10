use std::{ffi::OsString, path::Path, time::Instant};

use rushdino_common::{provider_failure::ProviderFailure, Result};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::types::{ChatChunk, ChatRequest, CliSandbox, Usage};

use super::{
    build_cli_command, done_chunk, extract_system_prompt, first_non_empty_stderr,
    format_conversation_prompt, prompt_with_system, record_ttft, run_ndjson_cli,
    CliHeadlessProvider, NdjsonCliHandler, TempWorkDir,
};

pub(super) async fn stream(
    provider: &CliHeadlessProvider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    // A read-only turn starts in an empty folder, so codex picks up no AGENTS.md or project
    // config from wherever the server happens to run.
    let scratch = TempWorkDir::new("rushdino-codex")?;
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.args([
        "exec",
        "--json",
        "--model",
        &provider.model,
        "--skip-git-repo-check",
    ]);
    cmd.args(sandbox_args(&request.cli_sandbox, scratch.path()));

    if let Some(effort) = request
        .thinking_level
        .as_ref()
        .and_then(|level| level.openai_reasoning_effort())
    {
        cmd.args(["-c", &format!("model_reasoning_effort=\"{effort}\"")]);
    }

    if let Some(bridge) = &request.mcp_bridge {
        cmd.env("RUSHDINO_MCP_TOKEN", &bridge.bearer_token);
        cmd.args([
            "-c",
            &format!("mcp_servers.{}.url=\"{}\"", bridge.server_name, bridge.url),
            "-c",
            &format!(
                "mcp_servers.{}.bearer_token_env_var=\"RUSHDINO_MCP_TOKEN\"",
                bridge.server_name
            ),
        ]);
    }

    cmd.arg("-");

    let system_prompt = extract_system_prompt(&request);
    let user_prompt = format_conversation_prompt(&request.messages);
    let prompt = prompt_with_system(system_prompt.as_deref(), &user_prompt);

    run_ndjson_cli(cmd, Some(prompt), Some(scratch), CodexState::default())
}

/// The harness's sandbox as `codex exec` flags. Each one overrides the operator's
/// `~/.codex/config.toml` (and a project's `.codex/config.toml`) for this call only: `--sandbox`
/// also stops a `default_permissions` profile from applying, `approval_policy = "never"` hands a
/// refused command back to the model instead of waiting for a person nobody is watching, and the
/// workspace-write table is reset so a config cannot add writable folders or turn on network.
/// Codex keeps `.git` inside the root read-only on its own.
fn sandbox_args(sandbox: &CliSandbox, scratch: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    match sandbox {
        CliSandbox::ChannelRestricted | CliSandbox::ReadOnly => {
            args.extend(["--sandbox".into(), "read-only".into(), "--cd".into()]);
            args.push(scratch.into());
            if *sandbox == CliSandbox::ChannelRestricted {
                args.push("--ignore-user-config".into());
                for feature in [
                    "shell_tool",
                    "unified_exec",
                    "view_image",
                    "apps",
                    "plugins",
                    "hooks",
                    "computer_use",
                    "browser_use",
                    "multi_agent",
                ] {
                    args.extend(["--disable".into(), feature.into()]);
                }
            }
        }
        CliSandbox::WorkspaceWrite { root } => {
            args.extend(["--sandbox".into(), "workspace-write".into(), "--cd".into()]);
            args.push(root.into());
            args.extend([
                "-c".into(),
                "sandbox_workspace_write.writable_roots=[]".into(),
                "-c".into(),
                "sandbox_workspace_write.network_access=false".into(),
            ]);
        }
    }
    args.extend(["-c".into(), "approval_policy=\"never\"".into()]);
    args
}

#[derive(Default)]
struct CodexState {
    emitted_text: bool,
    current_item_id: Option<String>,
    item_text: String,
    item_thinking: String,
    usage: Option<Usage>,
    finished: bool,
}

impl CodexState {
    fn sync_item_id(&mut self, item_id: Option<&str>) {
        if let Some(id) = item_id {
            if self.current_item_id.as_deref() != Some(id) {
                self.current_item_id = Some(id.to_owned());
                self.item_text.clear();
                self.item_thinking.clear();
            }
        }
    }

    fn emit_cumulative(buffer: &mut String, incoming: &str) -> Option<String> {
        if incoming.is_empty() {
            return None;
        }
        if let Some(suffix) = incoming.strip_prefix(buffer.as_str()) {
            if suffix.is_empty() {
                None
            } else {
                buffer.push_str(suffix);
                Some(suffix.to_owned())
            }
        } else {
            buffer.push_str(incoming);
            Some(incoming.to_owned())
        }
    }
}

impl NdjsonCliHandler for CodexState {
    fn on_line(
        &mut self,
        line: &str,
        started: Instant,
        first_token: &mut Option<i64>,
    ) -> std::result::Result<Vec<ChatChunk>, ProviderFailure> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Ok(Vec::new());
        };
        if self.finished {
            return Ok(Vec::new());
        }

        let mut chunks = Vec::new();
        match value.get("type").and_then(Value::as_str) {
            Some("item.started") => {
                let item_id = value.pointer("/item/id").and_then(Value::as_str);
                self.sync_item_id(item_id);
            }
            Some("item.agent_message.delta") | Some("response.output_text.delta") => {
                self.sync_item_id(value.get("item_id").and_then(Value::as_str));
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        record_ttft(first_token, started);
                        self.emitted_text = true;
                        self.item_text.push_str(delta);
                        chunks.push(ChatChunk::text(delta));
                    }
                }
            }
            Some("item.reasoning.delta") => {
                self.sync_item_id(value.get("item_id").and_then(Value::as_str));
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        self.item_thinking.push_str(delta);
                        chunks.push(ChatChunk::thinking(delta));
                    }
                }
            }
            Some("item.updated") | Some("item.completed") => {
                let item = &value["item"];
                self.sync_item_id(item.get("id").and_then(Value::as_str));
                let item_type = item.get("type").and_then(Value::as_str);
                let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                match item_type {
                    Some("agent_message") => {
                        if let Some(delta) = Self::emit_cumulative(&mut self.item_text, text) {
                            record_ttft(first_token, started);
                            self.emitted_text = true;
                            chunks.push(ChatChunk::text(delta));
                        }
                    }
                    Some("reasoning") => {
                        if let Some(delta) = Self::emit_cumulative(&mut self.item_thinking, text) {
                            chunks.push(ChatChunk::thinking(delta));
                        }
                    }
                    _ => {}
                }
            }
            Some("turn.completed") => {
                self.usage = parse_codex_usage(value.get("usage"));
                self.finished = true;
                chunks.push(done_chunk(
                    self.usage.clone(),
                    "stop",
                    started,
                    *first_token,
                ));
            }
            Some("turn.failed") | Some("error") => {
                let message = value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("message").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Codex CLI execution failed")
                    .to_owned();
                self.finished = true;
                return Err(ProviderFailure::stream(message));
            }
            _ => {}
        }

        Ok(chunks)
    }

    fn on_eof(
        &mut self,
        status: std::process::ExitStatus,
        stderr: &str,
        started: Instant,
        first_token: Option<i64>,
    ) -> Vec<ChatChunk> {
        if self.finished {
            return Vec::new();
        }
        if status.success() && self.emitted_text {
            return vec![done_chunk(self.usage.clone(), "stop", started, first_token)];
        }
        let message = first_non_empty_stderr(stderr).unwrap_or_else(|| {
            format!(
                "Codex CLI exited without completing turn (status {})",
                status
                    .code()
                    .map_or_else(|| "signal".to_owned(), |c| c.to_string())
            )
        });
        vec![ChatChunk::failed(ProviderFailure::stream(message))]
    }
}

fn parse_codex_usage(raw: Option<&Value>) -> Option<Usage> {
    let usage = raw?;
    let input = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let output = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let cache_read = usage
        .get("cached_input_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let total = input.saturating_add(output);
    Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_read_tokens: cache_read,
        cache_write_tokens: None,
        context_tokens: Some(total),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_state_streams_incremental_updates_without_duplicating_completed_item() {
        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;

        let c1 = state
            .on_line(
                r#"{"type":"item.updated","item":{"id":"m1","type":"agent_message","text":"Hello"}}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].delta, "Hello");

        let c2 = state
            .on_line(
                r#"{"type":"item.updated","item":{"id":"m1","type":"agent_message","text":"Hello world"}}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        assert_eq!(c2.len(), 1);
        assert_eq!(c2[0].delta, " world");

        let c3 = state
            .on_line(
                r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Hello world"}}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        assert!(
            c3.is_empty(),
            "completed item must not duplicate already-streamed text"
        );

        let c4 = state
            .on_line(
                r#"{"type":"item.agent_message.delta","item_id":"m2","delta":"!"}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        assert_eq!(c4.len(), 1);
        assert_eq!(c4[0].delta, "!");
    }
}
