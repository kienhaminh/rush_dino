use std::time::Instant;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_common::{models::UserAttachment, provider_failure::ProviderFailure, Result};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::types::{ChatChunk, ChatRequest, CliSandbox, ThinkingLevel, Usage};

use super::{
    build_cli_command, done_chunk, extract_system_prompt, first_non_empty_stderr,
    format_conversation_prompt, latest_user_attachments, record_ttft, run_ndjson_cli,
    CliHeadlessProvider, NdjsonCliHandler, TempWorkDir,
};

const DISALLOWED_CLI_TOOLS: &str = "Bash,Read,Write,Edit,Glob,Grep,WebFetch,WebSearch,Agent,TodoWrite,ScheduleWakeup,CronCreate,CronList,Monitor";

pub(super) async fn stream(
    provider: &CliHeadlessProvider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let temp = TempWorkDir::new("rushdino-claude")?;
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.args([
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--setting-sources",
        "",
        "--settings",
        "{\"disableAllHooks\":true}",
        "--model",
        &provider.model,
        // Claude Code's own tools stay off on every call, and only the bridge's MCP server is
        // loaded: the model acts through RushDino's tools alone.
        "--tools",
        "",
        "--disallowedTools",
        DISALLOWED_CLI_TOOLS,
        "--strict-mcp-config",
    ]);

    if request.cli_sandbox == CliSandbox::ChannelRestricted {
        cmd.current_dir(temp.path());
        cmd.args(["--restricted", "--disable-slash-commands"]);
    }

    if let Some(system_prompt) = extract_system_prompt(&request) {
        let prompt_path = temp.write_secret_file("system-prompt.txt", &system_prompt)?;
        cmd.arg("--system-prompt-file").arg(prompt_path);
    }

    if let Some(effort) = request.thinking_level.as_ref().and_then(claude_effort_arg) {
        cmd.args(["--effort", effort]);
    }

    if let Some(bridge) = &request.mcp_bridge {
        let mcp_json = json!({
            "mcpServers": {
                &bridge.server_name: {
                    "type": "http",
                    "url": &bridge.url,
                    "headers": {
                        "Authorization": format!("Bearer {}", bridge.bearer_token)
                    }
                }
            }
        });
        let mcp_path = temp.write_secret_file("mcp-config.json", &mcp_json.to_string())?;
        let allowed_pattern = format!("mcp__{}__*", bridge.server_name);
        cmd.arg("--mcp-config").arg(mcp_path);
        cmd.args(["--allowedTools", &allowed_pattern]);
    }

    let prompt = format_conversation_prompt(&request.messages);
    let attachments = latest_user_attachments(&request.messages);
    let message_content: Value = if attachments.is_empty() {
        json!(prompt)
    } else {
        let mut blocks = vec![json!({
            "type": "text",
            "text": prompt,
        })];
        for attachment in attachments {
            match attachment {
                UserAttachment::Image(image) => {
                    blocks.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": image.mime_type,
                            "data": STANDARD.encode(&image.data),
                        }
                    }));
                }
                UserAttachment::File {
                    mime_type, data, ..
                } => {
                    blocks.push(json!({
                        "type": "document",
                        "source": {
                            "type": "base64",
                            "media_type": mime_type,
                            "data": STANDARD.encode(data),
                        }
                    }));
                }
                UserAttachment::Audio { .. } => {}
            }
        }
        Value::Array(blocks)
    };
    let stdin_payload = format!(
        "{}\n",
        json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": message_content,
            }
        })
    );

    run_ndjson_cli(cmd, Some(stdin_payload), Some(temp), ClaudeState::default())
}

fn claude_effort_arg(level: &ThinkingLevel) -> Option<&'static str> {
    match level {
        ThinkingLevel::Off => None,
        ThinkingLevel::Minimal | ThinkingLevel::Low => Some("low"),
        ThinkingLevel::Medium | ThinkingLevel::Adaptive => Some("medium"),
        ThinkingLevel::High => Some("high"),
        ThinkingLevel::Xhigh | ThinkingLevel::Max => Some("max"),
    }
}

#[derive(Default)]
struct ClaudeState {
    streamed_text: String,
    streamed_thinking: String,
    finished: bool,
}

impl NdjsonCliHandler for ClaudeState {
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
            Some("stream_event") => {
                let event = &value["event"];
                if event.get("type").and_then(Value::as_str) == Some("content_block_delta") {
                    let delta = &event["delta"];
                    match delta.get("type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    record_ttft(first_token, started);
                                    self.streamed_text.push_str(text);
                                    chunks.push(ChatChunk::text(text));
                                }
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(thinking) = delta.get("thinking").and_then(Value::as_str) {
                                if !thinking.is_empty() {
                                    self.streamed_thinking.push_str(thinking);
                                    chunks.push(ChatChunk::thinking(thinking));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("assistant") => {
                if let Some(content) = value.pointer("/message/content").and_then(Value::as_array) {
                    if self.streamed_text.is_empty() && self.streamed_thinking.is_empty() {
                        for block in content {
                            match block.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        if !text.is_empty() {
                                            record_ttft(first_token, started);
                                            self.streamed_text.push_str(text);
                                            chunks.push(ChatChunk::text(text));
                                        }
                                    }
                                }
                                Some("thinking") => {
                                    if let Some(thinking) =
                                        block.get("thinking").and_then(Value::as_str)
                                    {
                                        if !thinking.is_empty() {
                                            self.streamed_thinking.push_str(thinking);
                                            chunks.push(ChatChunk::thinking(thinking));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Some("result") => {
                if value.get("is_error").and_then(Value::as_bool) == Some(true) {
                    let message = value
                        .get("result")
                        .and_then(Value::as_str)
                        .or_else(|| value.get("error").and_then(Value::as_str))
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Claude CLI execution failed")
                        .to_owned();
                    self.finished = true;
                    return Err(ProviderFailure::stream(message));
                }

                if self.streamed_text.is_empty() {
                    if let Some(result_text) = value.get("result").and_then(Value::as_str) {
                        if !result_text.is_empty() {
                            record_ttft(first_token, started);
                            self.streamed_text.push_str(result_text);
                            chunks.push(ChatChunk::text(result_text));
                        }
                    }
                }

                let usage = parse_claude_usage(value.get("usage"));
                self.finished = true;
                chunks.push(done_chunk(usage, "stop", started, *first_token));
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
        if status.success() && !self.streamed_text.is_empty() {
            return vec![done_chunk(None, "stop", started, first_token)];
        }
        let message = first_non_empty_stderr(stderr).unwrap_or_else(|| {
            format!(
                "Claude CLI exited without a result (status {})",
                status
                    .code()
                    .map_or_else(|| "signal".to_owned(), |c| c.to_string())
            )
        });
        vec![ChatChunk::failed(ProviderFailure::stream(message))]
    }
}

fn parse_claude_usage(raw: Option<&Value>) -> Option<Usage> {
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
        .get("cache_read_input_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let cache_write = usage
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let prompt_tokens = input
        .saturating_add(cache_read.unwrap_or(0))
        .saturating_add(cache_write.unwrap_or(0));
    Some(Usage {
        prompt_tokens,
        completion_tokens: output,
        total_tokens: prompt_tokens.saturating_add(output),
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        context_tokens: Some(prompt_tokens.saturating_add(output)),
    })
}
