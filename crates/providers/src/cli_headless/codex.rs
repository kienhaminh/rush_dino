use std::{ffi::OsString, path::Path, time::Instant};

use rushdino_common::{models::UserAttachment, provider_failure::ProviderFailure, Result};
use serde_json::Value;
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
    // A turn without a workspace starts in an empty folder, so codex picks up no AGENTS.md or
    // project config from wherever the server happens to run.
    let scratch = TempWorkDir::new("rushdino-codex")?;
    let mut cmd = build_cli_command(&provider.binary, &provider.home);
    cmd.args([
        "exec",
        "--json",
        "--model",
        &provider.model,
        "--skip-git-repo-check",
    ]);
    cmd.args(isolation_args(&request.cli_sandbox, scratch.path()));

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
        // Headless Codex cannot show a prompt, and under `approval_policy = "never"` it refuses
        // every MCP call that would need one, which is every bridge tool outside a full-access
        // sandbox. The bridge's tools carry RushDino's own checks (sandbox, action review, group
        // and board permissions), so Codex approves them all.
        cmd.args([
            "-c",
            &format!(
                "mcp_servers.{}.default_tools_approval_mode=\"approve\"",
                bridge.server_name
            ),
        ]);
    }

    for (idx, attachment) in latest_user_attachments(&request.messages)
        .iter()
        .enumerate()
    {
        if let UserAttachment::Image(image) = attachment {
            let ext = attachment_ext(image.mime_type, None);
            let path =
                scratch.write_secret_bytes(&format!("attachment-{idx}.{ext}"), &image.data)?;
            cmd.arg("--image").arg(path);
        }
    }

    cmd.arg("-");

    let system_prompt = extract_system_prompt(&request);
    let user_prompt = format_conversation_prompt(&request.messages);
    let prompt = prompt_with_system(system_prompt.as_deref(), &user_prompt);

    run_ndjson_cli(cmd, Some(prompt), Some(scratch), CodexState::default())
}

/// Codex's own tools, switched off on every call so the model acts only through RushDino's tools
/// on the bridge: its shell (`shell_tool`, `unified_exec`), its JavaScript code mode, image
/// viewing and generation, apps and plugins, hooks, computer and browser use, subagents, goals,
/// memories and waiting. Unknown keys only log a warning, so older Codex versions accept the list.
/// Codex 0.177.3 still lists its code-mode `exec`, `apply_patch` and collaboration tools; checked
/// on a Mac, they have no shell, file read or web access, and the read-only sandbox refuses
/// `apply_patch`, so changes still go only through the bridge.
const OWN_FEATURES_OFF: [&str; 17] = [
    "shell_tool",
    "unified_exec",
    "code_mode",
    "code_mode_only",
    "view_image",
    "image_generation",
    "apps",
    "plugins",
    "tool_suggest",
    "hooks",
    "computer_use",
    "browser_use",
    "multi_agent",
    "multi_agent_v2",
    "goals",
    "memories",
    "sleep_tool",
];

/// RushDino's setup as `codex exec` flags. Codex runs as a model only: `--ignore-user-config`
/// leaves out the operator's `~/.codex/config.toml` (its MCP servers, plugins, profiles and
/// permission settings; the sign-in is kept), its own tools and web search are off, and its
/// sandbox stays read-only so anything left over, such as `apply_patch`, cannot write.
/// `approval_policy = "never"` hands a refused step back to the model instead of waiting for a
/// person nobody is watching. A turn workspace only decides where Codex starts, so it reads that
/// folder's AGENTS.md; changes there go through RushDino's tools.
fn isolation_args(sandbox: &CliSandbox, scratch: &Path) -> Vec<OsString> {
    let start: &Path = match sandbox {
        CliSandbox::Workspace { root } => root,
        CliSandbox::ChannelRestricted | CliSandbox::Scratch => scratch,
    };
    let mut args: Vec<OsString> = vec![
        "--ignore-user-config".into(),
        "--sandbox".into(),
        "read-only".into(),
        "--cd".into(),
        start.into(),
    ];
    for feature in OWN_FEATURES_OFF {
        args.extend(["--disable".into(), feature.into()]);
    }
    args.extend([
        "-c".into(),
        "web_search=\"disabled\"".into(),
        "-c".into(),
        "approval_policy=\"never\"".into(),
    ]);
    args
}

#[derive(Default)]
struct CodexState {
    item: CodexItem,
    finished: bool,
}

#[derive(Default)]
struct CodexItem {
    id: Option<String>,
    text: String,
    thinking: String,
    pending: Vec<String>,
    first_token: Option<i64>,
    phase: Option<String>,
    completed: bool,
}

impl CodexState {
    fn select_item(&mut self, event: &Value, kind: &str) {
        let item = &event["item"];
        let id = item["id"].as_str().or_else(|| event["item_id"].as_str());
        if kind == "item.started"
            || self.item.completed && (id.is_none() || id != self.item.id.as_deref())
            || id.zip(self.item.id.as_deref()).is_some_and(|(a, b)| a != b)
        {
            self.item = CodexItem::default();
        }
        if self.item.id.is_none() {
            self.item.id = id.map(str::to_owned);
        }
        if let Some(phase) = item["phase"].as_str() {
            self.item.phase = Some(phase.to_owned());
        }
    }

    fn finish(&mut self, usage: Option<Usage>, started: Instant) -> Vec<ChatChunk> {
        self.finished = true;
        let mut chunks: Vec<_> = self.item.pending.drain(..).map(ChatChunk::text).collect();
        chunks.push(done_chunk(usage, "stop", started, self.item.first_token));
        chunks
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
        let kind = value["type"].as_str().unwrap_or_default();
        match kind {
            "item.started"
            | "item.updated"
            | "item.completed"
            | "item.reasoning.delta"
            | "item.agent_message.delta"
            | "response.output_text.delta" => {
                self.select_item(&value, kind);
                let item = &mut self.item;
                let item_type = value["item"]["type"].as_str();
                let snapshot = value["item"]["text"].as_str().unwrap_or_default();
                let delta = value["delta"].as_str().filter(|text| !text.is_empty());
                item.completed = kind == "item.completed";
                match kind {
                    "item.agent_message.delta" | "response.output_text.delta" => {
                        if let Some(delta) = delta {
                            item.text.push_str(delta);
                            item.pending.push(delta.to_owned());
                        }
                    }
                    "item.reasoning.delta" => {
                        if let Some(delta) = delta {
                            item.thinking.push_str(delta);
                            chunks.push(ChatChunk::thinking(delta));
                        }
                    }
                    _ if item_type == Some("agent_message") => {
                        if let Some(delta) = Self::emit_cumulative(&mut item.text, snapshot) {
                            item.pending.push(delta);
                        }
                    }
                    _ if item_type == Some("reasoning") => {
                        if let Some(delta) = Self::emit_cumulative(&mut item.thinking, snapshot) {
                            chunks.push(ChatChunk::thinking(delta));
                        }
                    }
                    _ => {}
                }
                // Older CLIs omit phase. Until a successful terminal event, their
                // answer is indistinguishable from progress that a later item supersedes.
                match item.phase.as_deref() {
                    Some("commentary") => {
                        item.pending.clear();
                        item.first_token = None;
                    }
                    phase if !item.pending.is_empty() => {
                        record_ttft(&mut item.first_token, started);
                        if phase == Some("final_answer") {
                            chunks.extend(item.pending.drain(..).map(ChatChunk::text));
                        }
                    }
                    _ => {}
                }
            }
            "turn.completed" => {
                *first_token = self.item.first_token;
                return Ok(self.finish(parse_codex_usage(value.get("usage")), started));
            }
            "turn.failed" | "error" => {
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
        _first_token: Option<i64>,
    ) -> Vec<ChatChunk> {
        if self.finished {
            return Vec::new();
        }
        if status.success() && self.item.first_token.is_some() {
            return self.finish(None, started);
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
    fn codex_selects_final_message_and_retains_delta_boundaries() {
        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;
        let lines = [
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","phase":"commentary","text":"Searching"}}"#,
            r#"{"type":"item.agent_message.delta","item_id":"m2","delta":"Hello "}"#,
            r#"{"type":"item.agent_message.delta","item_id":"m2","delta":"world"}"#,
        ];
        for line in lines {
            assert!(state
                .on_line(line, started, &mut first_token)
                .unwrap()
                .is_empty());
        }
        let answer = state
            .on_line(
                r#"{"type":"item.completed","item":{"id":"m2","type":"agent_message","phase":"final_answer","text":"Hello world"}}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        let end = state
            .on_line(r#"{"type":"turn.completed"}"#, started, &mut first_token)
            .unwrap();
        assert_eq!(
            answer.iter().map(|c| c.delta.as_str()).collect::<Vec<_>>(),
            ["Hello ", "world"]
        );
        assert!(end[0].done);
    }

    #[test]
    fn codex_remembers_the_declared_phase_and_accepts_legacy_delta_only_answers() {
        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;
        for line in [
            r#"{"type":"item.started","item":{"type":"agent_message","id":"a","phase":"commentary"}}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","id":"a","text":"Looking it up."}}"#,
            r#"{"type":"response.output_text.delta","item_id":"b","delta":"Answer."}"#,
        ] {
            assert!(state
                .on_line(line, started, &mut first_token)
                .unwrap()
                .is_empty());
        }
        let chunks = state
            .on_line(r#"{"type":"turn.completed"}"#, started, &mut first_token)
            .unwrap();
        assert_eq!(chunks[0].delta, "Answer.");
        assert!(chunks[1].done);
    }

    #[test]
    fn codex_never_publishes_commentary_as_final_or_on_failure() {
        for terminal in [
            r#"{"type":"turn.completed"}"#,
            r#"{"type":"turn.failed","error":{"message":"failed"}}"#,
        ] {
            let mut state = CodexState::default();
            let started = Instant::now();
            let mut first_token = None;
            assert!(state.on_line(r#"{"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"Working"}}"#, started, &mut first_token).unwrap().is_empty());
            match state.on_line(terminal, started, &mut first_token) {
                Ok(chunks) => assert!(chunks.iter().all(|c| c.delta.is_empty())),
                Err(error) => assert_eq!(error.message, "failed"),
            }
        }
    }
    #[cfg(unix)]
    #[test]
    fn codex_incomplete_turn_never_publishes_legacy_progress() {
        use std::os::unix::process::ExitStatusExt;

        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;
        for line in [
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Searching"}}"#,
            r#"{"type":"item.started","item":{"id":"cmd","type":"command_execution"}}"#,
        ] {
            assert!(state
                .on_line(line, started, &mut first_token)
                .unwrap()
                .is_empty());
        }
        let mut completed = CodexState::default();
        for line in [
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Searching"}}"#,
            r#"{"type":"item.completed","item":{"id":"s1","type":"web_search"}}"#,
        ] {
            completed.on_line(line, started, &mut first_token).unwrap();
        }
        let end = completed
            .on_line(r#"{"type":"turn.completed"}"#, started, &mut first_token)
            .unwrap();
        assert!(end.iter().all(|chunk| chunk.delta.is_empty()));
        let chunks = state.on_eof(
            std::process::ExitStatus::from_raw(0),
            "",
            started,
            first_token,
        );
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].delta.is_empty());
        assert!(chunks[0].error.is_some());
    }
    #[cfg(unix)]
    #[test]
    fn codex_clean_eof_accepts_legacy_completed_answer() {
        use std::os::unix::process::ExitStatusExt;

        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;
        state
            .on_line(
                r#"{"type":"item.completed","item":{"type":"agent_message","text":"Done"}}"#,
                started,
                &mut first_token,
            )
            .unwrap();
        let chunks = state.on_eof(
            std::process::ExitStatus::from_raw(0),
            "",
            started,
            first_token,
        );
        assert_eq!(chunks[0].delta, "Done");
        assert!(chunks[1].done);
        assert!(chunks[1].error.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn codex_clean_eof_accepts_legacy_delta_only_answer() {
        use std::os::unix::process::ExitStatusExt;

        let mut state = CodexState::default();
        let started = Instant::now();
        let mut first_token = None;
        assert!(state
            .on_line(
                r#"{"type":"response.output_text.delta","item_id":"m1","delta":"Answer"}"#,
                started,
                &mut first_token
            )
            .unwrap()
            .is_empty());
        let chunks = state.on_eof(
            std::process::ExitStatus::from_raw(0),
            "",
            started,
            first_token,
        );
        assert_eq!(chunks[0].delta, "Answer");
        assert!(chunks[1].done && chunks[1].error.is_none());
    }
}
