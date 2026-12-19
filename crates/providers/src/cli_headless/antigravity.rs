use std::time::Instant;

use rushdino_common::{provider_failure::ProviderFailure, Result};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::types::{ChatChunk, ChatRequest, CliSandbox, McpBridgeEndpoint, ThinkingLevel, Usage};

use super::{
    build_cli_command, done_chunk, extract_system_prompt, first_non_empty_stderr,
    format_conversation_prompt, record_ttft, run_ndjson_cli, CliHeadlessProvider, NdjsonCliHandler,
    TempWorkDir,
};

pub(super) async fn stream(
    provider: &CliHeadlessProvider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let temp = TempWorkDir::new("rushdino-agy")?;
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.current_dir(temp.path());
    cmd.args([
        "--output-format",
        "stream-json",
        "--disable-slash-commands",
        "--model",
        &provider.model,
    ]);

    if !model_has_effort_suffix(&provider.model) {
        if let Some(effort) = request.thinking_level.as_ref().and_then(agy_effort_arg) {
            cmd.args(["--effort", effort]);
        }
    }

    let bridge = request.mcp_bridge.as_ref();
    let restricted = request.cli_sandbox == CliSandbox::ChannelRestricted;
    let mut settings = json!({ "permissions": own_tools_denied(bridge) });
    if restricted {
        settings["agentMode"] = json!("");
        settings["toolPermission"] = json!("request-review");
        settings["allowNonWorkspaceAccess"] = json!(false);
    }
    cmd.arg("--settings").arg(settings.to_string());

    if let Some(system_prompt) =
        extract_system_prompt(&request).or_else(|| restricted.then(String::new))
    {
        let agent_md = if bridge.is_some() {
            format!(
                "---\nname: rushdino-turn\ndescription: Execute one RushDino turn.\nmainAgent: true\nsubagent: false\ncommandExecutionPolicy: off\n---\n{system_prompt}\n"
            )
        } else {
            format!(
                "---\nname: rushdino-turn\ndescription: Execute one RushDino turn.\nmainAgent: true\nsubagent: false\ntools: []\ncommandExecutionPolicy: off\n---\n{system_prompt}\n"
            )
        };
        temp.write_secret_file(".agents/agents/rushdino-turn.md", &agent_md)?;
        cmd.args(["--agent", "rushdino-turn"]);
    }

    if let Some(bridge) = bridge {
        let plugin_json = json!({ "name": "rushdino-mcp" });
        let mcp_config = json!({
            "mcpServers": {
                &bridge.server_name: {
                    "url": &bridge.url,
                    "headers": {
                        "Authorization": format!("Bearer {}", bridge.bearer_token)
                    }
                }
            }
        });
        temp.write_secret_file(
            ".agents/plugins/rushdino-mcp/plugin.json",
            &plugin_json.to_string(),
        )?;
        temp.write_secret_file(
            ".agents/plugins/rushdino-mcp/mcp_config.json",
            &mcp_config.to_string(),
        )?;
    }

    let prompt = format_conversation_prompt(&request.messages);
    cmd.arg("-p").arg(prompt);

    run_ndjson_cli(cmd, None, Some(temp), AntigravityState::default())
}

/// agy's own tools are denied on every call (files, commands, URLs), so the model acts through
/// the bridge's tools, which stay allowed. Deny wins over allow in agy and it has no known
/// per-server MCP deny (1.5.27): `mcp(*)` would also block the bridge, so the operator's own
/// global MCP servers stay reachable when a bridge exists and are denied only without one.
fn own_tools_denied(bridge: Option<&McpBridgeEndpoint>) -> Value {
    let mut deny = vec![
        "read_file(*)",
        "write_file(*)",
        "command(*)",
        "read_url(*)",
        "execute_url(*)",
        "download_url(*)",
    ];
    if bridge.is_none() {
        deny.push("mcp(*)");
    }
    let allow: Vec<_> = bridge
        .iter()
        .map(|bridge| format!("mcp({}/*)", bridge.server_name))
        .collect();
    json!({ "allow": allow, "deny": deny })
}

fn model_has_effort_suffix(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    ["-low", "-medium", "-high", "-xhigh", "-max"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

fn agy_effort_arg(level: &ThinkingLevel) -> Option<&'static str> {
    match level {
        ThinkingLevel::Off => None,
        ThinkingLevel::Minimal | ThinkingLevel::Low => Some("low"),
        ThinkingLevel::Medium | ThinkingLevel::Adaptive => Some("medium"),
        ThinkingLevel::High => Some("high"),
        ThinkingLevel::Xhigh => Some("xhigh"),
        ThinkingLevel::Max => Some("max"),
    }
}

#[derive(Default)]
struct AntigravityState {
    streamed_text: String,
    streamed_thinking: String,
    finished: bool,
}

impl AntigravityState {
    fn emit_cumulative_or_delta(buffer: &mut String, incoming: &str) -> Option<String> {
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

impl NdjsonCliHandler for AntigravityState {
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
        match value.get("event").and_then(Value::as_str) {
            Some("step_update") => {
                let step = &value["step_update"];
                if let Some(thought_delta) = step
                    .get("thought_delta")
                    .and_then(Value::as_str)
                    .or_else(|| step.get("thinking_delta").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                {
                    self.streamed_thinking.push_str(thought_delta);
                    chunks.push(ChatChunk::thinking(thought_delta));
                } else if let Some(thought) = step
                    .pointer("/planner_response/thought")
                    .and_then(Value::as_str)
                    .or_else(|| step.get("thought").and_then(Value::as_str))
                {
                    if let Some(delta) =
                        Self::emit_cumulative_or_delta(&mut self.streamed_thinking, thought)
                    {
                        chunks.push(ChatChunk::thinking(delta));
                    }
                }
                if let Some(text_delta) = step
                    .get("text_delta")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    record_ttft(first_token, started);
                    self.streamed_text.push_str(text_delta);
                    chunks.push(ChatChunk::text(text_delta));
                } else if let Some(text) = step
                    .pointer("/planner_response/response")
                    .and_then(Value::as_str)
                    .or_else(|| step.get("response").and_then(Value::as_str))
                    .or_else(|| step.get("text").and_then(Value::as_str))
                {
                    if let Some(delta) =
                        Self::emit_cumulative_or_delta(&mut self.streamed_text, text)
                    {
                        record_ttft(first_token, started);
                        chunks.push(ChatChunk::text(delta));
                    }
                }
            }
            Some("delta") => {
                if let Some(thinking) = value.get("thinking").and_then(Value::as_str) {
                    if !thinking.is_empty() {
                        self.streamed_thinking.push_str(thinking);
                        chunks.push(ChatChunk::thinking(thinking));
                    }
                }
                if let Some(text) = value
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("delta").and_then(Value::as_str))
                {
                    if !text.is_empty() {
                        record_ttft(first_token, started);
                        self.streamed_text.push_str(text);
                        chunks.push(ChatChunk::text(text));
                    }
                }
            }
            Some("result") => {
                let result = &value["result"];
                if result.get("status").and_then(Value::as_str) != Some("SUCCESS") {
                    let message = result
                        .get("error")
                        .and_then(Value::as_str)
                        .or_else(|| result.get("message").and_then(Value::as_str))
                        .or_else(|| result.get("response").and_then(Value::as_str))
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Antigravity CLI execution failed")
                        .to_owned();
                    self.finished = true;
                    return Err(ProviderFailure::stream(message));
                }
                if let Some(text) = result.get("response").and_then(Value::as_str) {
                    if let Some(delta) =
                        Self::emit_cumulative_or_delta(&mut self.streamed_text, text)
                    {
                        record_ttft(first_token, started);
                        chunks.push(ChatChunk::text(delta));
                    }
                }
                let usage = parse_agy_usage(result.get("usage"));
                self.finished = true;
                chunks.push(done_chunk(usage, "stop", started, *first_token));
            }
            None if value.get("status").is_some() => {
                if value.get("status").and_then(Value::as_str) != Some("SUCCESS") {
                    let message = value
                        .get("error")
                        .and_then(Value::as_str)
                        .or_else(|| value.get("message").and_then(Value::as_str))
                        .unwrap_or("Antigravity CLI execution failed")
                        .to_owned();
                    self.finished = true;
                    return Err(ProviderFailure::stream(message));
                }
                if let Some(text) = value.get("response").and_then(Value::as_str) {
                    if let Some(delta) =
                        Self::emit_cumulative_or_delta(&mut self.streamed_text, text)
                    {
                        record_ttft(first_token, started);
                        chunks.push(ChatChunk::text(delta));
                    }
                }
                let usage = parse_agy_usage(value.get("usage"));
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
                "Antigravity CLI exited without a result (status {})",
                status
                    .code()
                    .map_or_else(|| "signal".to_owned(), |c| c.to_string())
            )
        });
        vec![ChatChunk::failed(ProviderFailure::stream(message))]
    }
}

fn parse_agy_usage(raw: Option<&Value>) -> Option<Usage> {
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
        .get("cache_read_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let total = usage
        .get("total_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or_else(|| input.saturating_add(output));
    Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_read_tokens: cache_read,
        cache_write_tokens: None,
        context_tokens: Some(total),
    })
}
