use std::time::Instant;

use rushdino_common::{models::UserAttachment, provider_failure::ProviderFailure, Result};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::types::{ChatChunk, ChatRequest, CliSandbox, Usage};

use super::{
    attachment_ext, build_cli_command, done_chunk, extract_system_prompt, first_non_empty_stderr,
    format_conversation_prompt, latest_user_attachments, prompt_with_system, record_ttft,
    run_ndjson_cli, CliHeadlessProvider, NdjsonCliHandler, TempWorkDir,
};

pub(super) async fn stream(
    provider: &CliHeadlessProvider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let temp = TempWorkDir::new("rushdino-opencode")?;
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.current_dir(temp.path());
    if request.cli_sandbox == CliSandbox::ChannelRestricted {
        // Keep the normal data directory (and its authentication) while isolating user config,
        // plugins and MCP definitions. Managed system policies may still apply.
        cmd.env("OPENCODE_CONFIG_DIR", temp.path())
            .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_CONTENT");
    }
    cmd.args([
        "run",
        "--standalone",
        "--format",
        "json",
        "--model",
        &provider.model,
    ]);

    if let Some(thinking) = &request.thinking_level {
        if *thinking != crate::types::ThinkingLevel::Off {
            cmd.arg("--thinking");
        }
    }

    let mut opencode_json = json!({
        "$schema": "https://opencode.ai/config.json",
        "permissions": own_tools_denied()
    });
    if let Some(bridge) = &request.mcp_bridge {
        opencode_json["mcp"] = json!({
            "servers": {
                &bridge.server_name: {
                    "type": "remote",
                    "url": &bridge.url,
                    "headers": {
                        "Authorization": format!("Bearer {}", bridge.bearer_token)
                    },
                    "disabled": false
                }
            }
        });
        // `--auto` approves what is not denied: RushDino's tools on the bridge and nothing else.
        cmd.arg("--auto");
    }
    temp.write_secret_file("opencode.json", &opencode_json.to_string())?;

    for (idx, attachment) in latest_user_attachments(&request.messages)
        .iter()
        .enumerate()
    {
        let (ext, bytes) = match attachment {
            UserAttachment::Image(image) => (attachment_ext(image.mime_type, None), &image.data),
            UserAttachment::File {
                filename,
                mime_type,
                data,
            }
            | UserAttachment::Audio {
                filename,
                mime_type,
                data,
                ..
            } => (attachment_ext(mime_type, Some(filename)), data),
        };
        let path = temp.write_secret_bytes(&format!("attachment-{idx}.{ext}"), bytes)?;
        cmd.arg("--file").arg(path);
    }

    let system_prompt = extract_system_prompt(&request);
    let user_prompt = format_conversation_prompt(&request.messages);
    let prompt = prompt_with_system(system_prompt.as_deref(), &user_prompt);
    cmd.arg(prompt);

    run_ndjson_cli(cmd, None, Some(temp), OpenCodeState::default())
}

/// OpenCode's own tools, by their permission action names (opencode 2.x).
const OWN_ACTIONS: [&str; 12] = [
    "shell",
    "execute",
    "edit",
    "read",
    "glob",
    "grep",
    "webfetch",
    "websearch",
    "generate_image",
    "external_directory",
    "subagent",
    "skill",
];

/// OpenCode's own tools are denied on every call, so `--auto` approves only the bridge's tools,
/// which no rule names. A denied tool is not offered to the model at all (checked with opencode
/// 2.1.1). Only named actions are denied: an MCP server the operator added to their own
/// opencode config stays reachable on normal turns, and channel turns leave that config out.
/// Project `policies` are ignored, so a rule in the operator's own global opencode config could
/// still widen a normal turn. Machine-managed policy may still apply.
fn own_tools_denied() -> Value {
    OWN_ACTIONS
        .iter()
        .map(|action| json!({ "action": action, "resource": "*", "effect": "deny" }))
        .collect()
}

#[derive(Default)]
struct OpenCodeState {
    /// Text went out since the last tool call.
    emitted_text: bool,
    usage: Option<Usage>,
    finished: bool,
}

impl NdjsonCliHandler for OpenCodeState {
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
            Some("text") => {
                if let Some(text) = value
                    .pointer("/part/text")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("text").and_then(Value::as_str))
                {
                    if !text.is_empty() {
                        record_ttft(first_token, started);
                        self.emitted_text = true;
                        chunks.push(ChatChunk::text(text));
                    }
                }
            }
            // Text before a tool call is an aside, not the answer.
            Some("tool_use") if std::mem::take(&mut self.emitted_text) => {
                chunks.push(ChatChunk::aside());
            }
            Some("reasoning") => {
                if let Some(text) = value
                    .pointer("/part/text")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("text").and_then(Value::as_str))
                {
                    if !text.is_empty() {
                        chunks.push(ChatChunk::thinking(text));
                    }
                }
            }
            Some("step_finish") => {
                self.usage = parse_opencode_usage(
                    value
                        .pointer("/part/tokens")
                        .or_else(|| value.get("tokens")),
                );
            }
            Some("error") => {
                let message = value
                    .pointer("/error/data/message")
                    .and_then(Value::as_str)
                    .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
                    .or_else(|| value.get("message").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("OpenCode CLI execution failed")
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
        if status.success() {
            return vec![done_chunk(self.usage.clone(), "stop", started, first_token)];
        }
        let message = first_non_empty_stderr(stderr).unwrap_or_else(|| {
            format!(
                "OpenCode CLI exited with status {}",
                status
                    .code()
                    .map_or_else(|| "signal".to_owned(), |c| c.to_string())
            )
        });
        vec![ChatChunk::failed(ProviderFailure::stream(message))]
    }
}

fn parse_opencode_usage(raw: Option<&Value>) -> Option<Usage> {
    let tokens = raw?;
    let input = tokens.get("input").and_then(Value::as_u64).unwrap_or(0) as u32;
    let output = tokens.get("output").and_then(Value::as_u64).unwrap_or(0) as u32;
    let cache_read = tokens
        .pointer("/cache/read")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let cache_write = tokens
        .pointer("/cache/write")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let total = input.saturating_add(output);
    Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        context_tokens: Some(total),
    })
}
