use std::time::Instant;

use rushdino_common::{provider_failure::ProviderFailure, Result};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::types::{ChatChunk, ChatRequest, Usage};

use super::{
    build_cli_command, done_chunk, extract_system_prompt, first_non_empty_stderr,
    format_conversation_prompt, prompt_with_system, record_ttft, run_ndjson_cli,
    CliHeadlessProvider, NdjsonCliHandler,
};

pub(super) async fn stream(
    provider: &CliHeadlessProvider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.args([
        "exec",
        "--json",
        "--model",
        &provider.model,
        "--skip-git-repo-check",
    ]);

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

    run_ndjson_cli(cmd, Some(prompt), None, CodexState::default())
}

#[derive(Default)]
struct CodexState {
    emitted_text: bool,
    usage: Option<Usage>,
    finished: bool,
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
            Some("item.completed") => {
                let item = &value["item"];
                let item_type = item.get("type").and_then(Value::as_str);
                let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                match item_type {
                    Some("agent_message") if !text.is_empty() => {
                        record_ttft(first_token, started);
                        self.emitted_text = true;
                        chunks.push(ChatChunk::text(text));
                    }
                    Some("reasoning") if !text.is_empty() => {
                        chunks.push(ChatChunk::thinking(text));
                    }
                    _ => {}
                }
            }
            Some("turn.completed") => {
                self.usage = parse_codex_usage(value.get("usage"));
                self.finished = true;
                chunks.push(done_chunk(self.usage.clone(), "stop", started, *first_token));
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
