use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use rushdino_common::models::{Message, Role};
use uuid::Uuid;

use super::CliHeadlessProvider;
use crate::types::{ChatRequest, CliBackendKind, CliSandbox, McpBridgeEndpoint, ThinkingLevel};

struct ShimDir(PathBuf);

impl ShimDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rushdino-cli-test-{name}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write_script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ShimDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn claude_headless_isolates_system_prompt_wires_mcp_and_streams_usage() {
    let dir = ShimDir::new("claude");
    let args_log = dir.path().join("args.log");
    let stdin_log = dir.path().join("stdin.log");
    let prompt_copy = dir.path().join("system-prompt.copy");
    let mcp_copy = dir.path().join("mcp.copy");
    let bin = dir.write_script(
        "claude",
        &format!(
            r#"cat > "{stdin}"
prev=""
for arg in "$@"; do
  printf '%s\n' "$arg" >> "{args}"
  if [ "$prev" = "--system-prompt-file" ]; then
    cp "$arg" "{pcopy}"
  fi
  if [ "$prev" = "--mcp-config" ]; then
    cp "$arg" "{mcopy}"
  fi
  prev="$arg"
done
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"thinking_delta","thinking":"plan "}}}}}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Let me look."}}}}}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"Let me look."}}]}}}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_start","content_block":{{"type":"tool_use","name":"mcp__rushdino__read"}}}}}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Hello "}}}}}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"world"}}}}}}'
printf '%s\n' '{{"type":"result","is_error":false,"result":"Hello world","usage":{{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":4,"cache_creation_input_tokens":2}}}}'
"#,
            stdin = stdin_log.display(),
            args = args_log.display(),
            pcopy = prompt_copy.display(),
            mcopy = mcp_copy.display(),
        ),
    );

    let provider = CliHeadlessProvider::new(
        CliBackendKind::Claude,
        bin,
        dir.path().to_path_buf(),
        "claude-opus-5-5".to_owned(),
    );
    let response = provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hi claude")],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: Some(ThinkingLevel::High),
            prompt_cache_key: None,
            system_layers: Some(vec!["You are RushDino.".to_owned()]),
            mcp_bridge: Some(McpBridgeEndpoint {
                url: "http://127.0.0.1:43210/mcp".to_owned(),
                bearer_token: "secret-tok".to_owned(),
                server_name: "rushdino".to_owned(),
                tool_names: vec!["memory".to_owned()],
            }),
            cli_sandbox: CliSandbox::ChannelRestricted,
            tools_off: false,
        })
        .await
        .expect("claude shim chat succeeds");

    assert_eq!(response.content, "Hello world");
    assert_eq!(response.thinking.as_deref(), Some("plan "));
    let usage = response.usage.expect("usage present");
    assert_eq!(usage.prompt_tokens, 16);
    assert_eq!(usage.completion_tokens, 5);
    assert_eq!(usage.cache_read_tokens, Some(4));

    let args = fs::read_to_string(&args_log).unwrap();
    assert!(
        args.contains("--tools\n\n")
            || args
                .lines()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|w| w == ["--tools", ""])
    );
    assert!(args
        .lines()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|w| w == ["--setting-sources", ""]));
    assert!(args.contains("disableAllHooks"));
    assert!(args.contains("--strict-mcp-config"));
    assert!(args.contains("--disallowedTools\nBash,Read,Write,Edit"));
    assert!(args.contains("--restricted"));
    assert!(args.contains("--disable-slash-commands"));
    assert!(args.contains("mcp__rushdino__*"));
    assert!(args.contains("--effort\nhigh"));

    let captured_prompt = fs::read_to_string(&prompt_copy).unwrap();
    assert_eq!(captured_prompt, "You are RushDino.");
    let captured_mcp = fs::read_to_string(&mcp_copy).unwrap();
    assert!(captured_mcp.contains("http://127.0.0.1:43210/mcp"));
    assert!(captured_mcp.contains("Bearer secret-tok"));
    let stdin_json = fs::read_to_string(&stdin_log).unwrap();
    assert!(stdin_json.contains("hi claude"));
}

#[tokio::test]
async fn antigravity_headless_writes_isolated_agent_settings_and_dedups_steps() {
    let dir = ShimDir::new("agy");
    let args_log = dir.path().join("args.log");
    let agent_copy = dir.path().join("agent.copy");
    let plugin_copy = dir.path().join("plugin.copy");
    let mcp_copy = dir.path().join("agy-mcp.copy");
    let bin = dir.write_script(
        "agy",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
cp ".agents/agents/rushdino-turn.md" "{acopy}"
cp ".agents/plugins/rushdino-mcp/plugin.json" "{pcopy}"
cp ".agents/plugins/rushdino-mcp/mcp_config.json" "{mcopy}"
printf '%s\n' '{{"event":"init","conversation_id":"00000000-0000-0000-0000-000000000001"}}'
printf '%s\n' '{{"event":"step_update","step_update":{{"step_type":"agent_response","text_delta":"OK"}}}}'
printf '%s\n' '{{"event":"step_update","step_update":{{"step_type":"agent_response","text_delta":"\n"}}}}'
printf '%s\n' '{{"event":"result","result":{{"status":"SUCCESS","response":"OK\n","usage":{{"input_tokens":12,"output_tokens":8,"cache_read_tokens":3,"total_tokens":20}}}}}}'
"#,
            args = args_log.display(),
            acopy = agent_copy.display(),
            pcopy = plugin_copy.display(),
            mcopy = mcp_copy.display(),
        ),
    );

    let provider = CliHeadlessProvider::new(
        CliBackendKind::Antigravity,
        bin.clone(),
        dir.path().to_path_buf(),
        "gemini-4-hydrogen".to_owned(),
    );
    let response = provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hello agy")],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: Some(ThinkingLevel::Medium),
            prompt_cache_key: None,
            system_layers: Some(vec!["RushDino custom prompt".to_owned()]),
            mcp_bridge: Some(McpBridgeEndpoint {
                url: "http://127.0.0.1:41111/mcp".to_owned(),
                bearer_token: "agy-secret".to_owned(),
                server_name: "rushdino".to_owned(),
                tool_names: vec!["bash".to_owned()],
            }),
            cli_sandbox: CliSandbox::Scratch,
            tools_off: false,
        })
        .await
        .expect("agy shim chat succeeds");

    assert_eq!(response.content, "OK\n");
    let usage = response.usage.expect("usage present");
    assert_eq!(usage.prompt_tokens, 12);
    assert_eq!(usage.completion_tokens, 8);
    assert_eq!(usage.total_tokens, 20);

    let args = fs::read_to_string(&args_log).unwrap();
    let lines: Vec<_> = args.lines().collect();
    assert!(!lines.contains(&"--print"));
    // A normal turn denies agy's own tools too, without the channel-only review mode.
    let settings = lines
        .windows(2)
        .find(|pair| pair[0] == "--settings")
        .expect("settings on every call")[1];
    let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
    assert!(settings.get("agentMode").is_none(), "{settings}");
    assert_eq!(settings["permissions"]["allow"][0], "mcp(rushdino/*)");
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    for rule in ["read_file(*)", "write_file(*)", "command(*)", "read_url(*)"] {
        assert!(deny.iter().any(|value| value == rule), "{rule}: {deny:?}");
    }
    assert!(!deny.iter().any(|value| value == "mcp(*)"));
    assert!(lines
        .windows(2)
        .any(|w| w == ["--output-format", "stream-json"]));
    assert!(lines.windows(2).any(|w| w == ["--effort", "medium"]));
    assert!(lines.windows(2).any(|w| w == ["-p", "hello agy"]));

    let plugin_json = fs::read_to_string(&plugin_copy).unwrap();
    assert!(plugin_json.contains("rushdino-mcp"));
    let mcp_config = fs::read_to_string(&mcp_copy).unwrap();
    assert!(mcp_config.contains("\"url\":\"http://127.0.0.1:41111/mcp\""));
    assert!(mcp_config.contains("Bearer agy-secret"));

    let agent_md = fs::read_to_string(&agent_copy).unwrap();
    assert!(agent_md.contains("RushDino custom prompt"));
    assert!(agent_md.contains("commandExecutionPolicy: off"));
    // agy's own tools are dropped; its MCP call tool still reaches the bridge.
    assert!(agent_md.contains("tools: []"));

    // Effort-suffixed model IDs must omit --effort so `agy` does not reject the turn.
    let suffixed = CliHeadlessProvider::new(
        CliBackendKind::Antigravity,
        bin,
        dir.path().to_path_buf(),
        "gemini-4-neon-xhigh".to_owned(),
    );
    let _ = suffixed
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hi")],
            system_layers: Some(vec!["hi".to_owned()]),
            thinking_level: Some(ThinkingLevel::Low),
            mcp_bridge: Some(McpBridgeEndpoint {
                url: "http://127.0.0.1:41111/mcp".to_owned(),
                bearer_token: "agy-secret".to_owned(),
                server_name: "rushdino".to_owned(),
                tool_names: vec![],
            }),
            ..Default::default()
        })
        .await
        .expect("suffixed agy model succeeds");
    let suffixed_args = fs::read_to_string(&args_log).unwrap();
    assert!(!suffixed_args.lines().any(|l| l == "--effort"));
}

#[tokio::test]
async fn codex_headless_passes_token_via_env_and_parses_exec_json() {
    let dir = ShimDir::new("codex");
    let env_log = dir.path().join("env.log");
    let args_log = dir.path().join("args.log");
    let stdin_log = dir.path().join("stdin.log");
    let bin = dir.write_script(
        "codex",
        &format!(
            r#"printf '%s' "${{RUSHDINO_MCP_TOKEN:-}}" > "{env}"
printf '%s\n' "$@" > "{args}"
cat > "{stdin}"
printf '%s\n' '{{"type":"item.completed","item":{{"type":"reasoning","text":"checking"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"Searching now"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"s1","type":"web_search","query":"example"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m2","type":"agent_message","text":"Codex reply"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":7,"cached_input_tokens":2,"output_tokens":3}}}}'
"#,
            env = env_log.display(),
            args = args_log.display(),
            stdin = stdin_log.display(),
        ),
    );

    let provider = CliHeadlessProvider::new(
        CliBackendKind::Codex,
        bin,
        dir.path().to_path_buf(),
        "gpt-6.2-sol".to_owned(),
    );
    let response = provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hello codex")],
            mcp_bridge: Some(McpBridgeEndpoint {
                url: "http://127.0.0.1:42222/mcp".to_owned(),
                bearer_token: "codex-env-secret".to_owned(),
                server_name: "rushdino".to_owned(),
                tool_names: vec!["group_chat".to_owned(), "bash".to_owned()],
            }),
            ..Default::default()
        })
        .await
        .expect("codex shim chat succeeds");

    assert_eq!(response.content, "Codex reply");
    assert_eq!(response.thinking.as_deref(), Some("checking"));
    assert_eq!(fs::read_to_string(&env_log).unwrap(), "codex-env-secret");
    let args = fs::read_to_string(&args_log).unwrap();
    assert!(!args.contains("codex-env-secret"));
    // Codex has no tools of its own, so every bridge tool runs without a Codex prompt, as on a
    // native bot; RushDino's own checks hold them.
    assert!(args.contains("mcp_servers.rushdino.default_tools_approval_mode=\"approve\""));
    assert!(args.contains("mcp_servers.rushdino.bearer_token_env_var=\"RUSHDINO_MCP_TOKEN\""));
    assert!(fs::read_to_string(&stdin_log)
        .unwrap()
        .contains("hello codex"));
}

/// Codex runs as a model only on every call: its own tools are off, its sandbox is read-only and
/// the operator's `~/.codex/config.toml` is left out. A turn workspace only decides where it starts.
#[tokio::test]
async fn codex_headless_turns_off_its_own_tools_on_every_call() {
    let dir = ShimDir::new("codex-sandbox");
    let args_log = dir.path().join("args.log");
    let cwd_log = dir.path().join("cwd.log");
    let bin = dir.write_script(
        "codex",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
cat >/dev/null
prev=""
for arg in "$@"; do
  if [ "$prev" = "--cd" ]; then
    if [ -d "$arg" ]; then echo exists > "{cwd}"; else echo missing > "{cwd}"; fi
  fi
  prev="$arg"
done
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"ok"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}'
"#,
            args = args_log.display(),
            cwd = cwd_log.display(),
        ),
    );
    let provider = CliHeadlessProvider::new(
        CliBackendKind::Codex,
        bin,
        dir.path().to_path_buf(),
        "gpt-6.2-sol".to_owned(),
    );
    let logged_args = || -> Vec<String> {
        fs::read_to_string(&args_log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    };
    let has = |args: &[String], expected: &[&str]| {
        args.windows(expected.len()).any(|window| {
            window
                .iter()
                .map(String::as_str)
                .eq(expected.iter().copied())
        })
    };

    let assert_model_only = |args: &[String]| {
        assert!(args.iter().any(|a| a == "--ignore-user-config"), "{args:?}");
        assert!(has(args, &["--sandbox", "read-only", "--cd"]), "{args:?}");
        assert!(!args
            .iter()
            .any(|a| a == "workspace-write" || a == "danger-full-access"));
        for feature in [
            "shell_tool",
            "unified_exec",
            "code_mode",
            "multi_agent_v2",
            "view_image",
            "apps",
            "plugins",
            "hooks",
            "computer_use",
            "browser_use",
            "multi_agent",
        ] {
            assert!(has(args, &["--disable", feature]), "{feature}: {args:?}");
        }
        assert!(has(args, &["-c", "web_search=\"disabled\""]), "{args:?}");
        assert!(has(args, &["-c", "approval_policy=\"never\""]), "{args:?}");
    };

    // No turn workspace: started in a throwaway folder.
    provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "summarize")],
            ..Default::default()
        })
        .await
        .expect("scratch call succeeds");
    assert_model_only(&logged_args());
    assert_eq!(fs::read_to_string(&cwd_log).unwrap().trim(), "exists");

    // A turn workspace: started there, still unable to change it on its own.
    let root = dir.path().join("space");
    fs::create_dir_all(&root).unwrap();
    let root_arg = root.display().to_string();
    provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "edit the notes")],
            cli_sandbox: CliSandbox::Workspace { root: root.clone() },
            ..Default::default()
        })
        .await
        .expect("workspace call succeeds");
    let args = logged_args();
    assert_model_only(&args);
    assert!(
        has(&args, &["--sandbox", "read-only", "--cd", &root_arg]),
        "{args:?}"
    );

    provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "channel turn")],
            cli_sandbox: CliSandbox::ChannelRestricted,
            ..Default::default()
        })
        .await
        .expect("channel call succeeds");
    let args = logged_args();
    assert_model_only(&args);
    assert!(!args.iter().any(|a| a == &root_arg));
}

#[tokio::test]
async fn opencode_headless_streams_events_and_surfaces_errors() {
    let dir = ShimDir::new("opencode");
    let args_log = dir.path().join("args.log");
    let mcp_copy = dir.path().join("opencode.json.copy");
    let ok_bin = dir.write_script(
        "opencode-ok",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
cp "opencode.json" "{mcopy}"
printf '%s\n' '{{"type":"reasoning","part":{{"text":"thought"}}}}'
printf '%s\n' '{{"type":"text","part":{{"text":"Let me look."}}}}'
printf '%s\n' '{{"type":"tool_use","part":{{"tool":"rushdino_read"}}}}'
printf '%s\n' '{{"type":"text","part":{{"text":"OpenCode reply"}}}}'
printf '%s\n' '{{"type":"step_finish","part":{{"tokens":{{"input":5,"output":4,"cache":{{"read":1,"write":0}}}}}}}}'
"#,
            args = args_log.display(),
            mcopy = mcp_copy.display(),
        ),
    );
    let err_bin = dir.write_script(
        "opencode-err",
        r#"printf '%s\n' '{"type":"error","error":{"message":"OpenCode rate limited"}}'
exit 1
"#,
    );

    let ok_provider = CliHeadlessProvider::new(
        CliBackendKind::OpenCode,
        ok_bin,
        dir.path().to_path_buf(),
        "opencode/model".to_owned(),
    );
    let ok_resp = ok_provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hi")],
            mcp_bridge: Some(McpBridgeEndpoint {
                url: "http://127.0.0.1:43333/mcp".to_owned(),
                bearer_token: "oc-secret".to_owned(),
                server_name: "rushdino".to_owned(),
                tool_names: vec![],
            }),
            ..Default::default()
        })
        .await
        .expect("opencode ok");
    assert_eq!(ok_resp.content, "OpenCode reply");
    assert_eq!(ok_resp.thinking.as_deref(), Some("thought"));
    assert_eq!(ok_resp.usage.unwrap().total_tokens, 9);

    let args = fs::read_to_string(&args_log).unwrap();
    assert!(args.contains("--standalone"));
    assert!(args.contains("--auto"));
    let opencode_json = fs::read_to_string(&mcp_copy).unwrap();
    assert!(opencode_json.contains("\"type\":\"remote\""));
    assert!(opencode_json.contains("http://127.0.0.1:43333/mcp"));
    assert!(opencode_json.contains("Bearer oc-secret"));
    // `--auto` must approve only the bridge's tools, never opencode's own.
    let config: serde_json::Value = serde_json::from_str(&opencode_json).unwrap();
    assert_denies_opencode_own_tools(&config);

    let err_provider = CliHeadlessProvider::new(
        CliBackendKind::OpenCode,
        err_bin,
        dir.path().to_path_buf(),
        "opencode/model".to_owned(),
    );
    let err = err_provider
        .chat(ChatRequest {
            messages: vec![Message::new("1", Role::User, "hi")],
            ..Default::default()
        })
        .await
        .expect_err("opencode error");
    assert!(err.to_string().contains("OpenCode rate limited"), "{err}");
}

#[tokio::test]
async fn channel_cli_restricts_native_tools_with_and_without_bridge() {
    let dir = ShimDir::new("channel-native");
    let args_log = dir.path().join("args");
    let config_log = dir.path().join("config");
    let agent_log = dir.path().join("agent");
    let agy_bin = dir.write_script(
        "agy",
        &format!(
            r#"
printf '%s\n' "$@" > "{args}"
cp .agents/agents/rushdino-turn.md "{agent}"
if [ -f .agents/plugins/rushdino-mcp/mcp_config.json ]; then
  cp .agents/plugins/rushdino-mcp/mcp_config.json "{config}"
else
  rm -f "{config}"
fi
printf '%s\n' '{{"event":"result","result":{{"status":"SUCCESS","response":"ok"}}}}'
"#,
            args = args_log.display(),
            config = config_log.display(),
            agent = agent_log.display()
        ),
    );
    let oc_bin = dir.write_script(
        "opencode",
        &format!(
            r#"
printf '%s\n' "$@" > "{args}"
[ "$OPENCODE_CONFIG_DIR" -ef "$PWD" ]
[ "$OPENCODE_DISABLE_CLAUDE_CODE" = 1 ]
[ -z "${{OPENCODE_CONFIG+x}}" ]
[ -z "${{OPENCODE_CONFIG_CONTENT+x}}" ]
cp opencode.json "{config}"
printf '%s\n' '{{"type":"text","part":{{"text":"ok"}}}}'
"#,
            args = args_log.display(),
            config = config_log.display()
        ),
    );

    for with_bridge in [false, true] {
        let bridge = with_bridge.then(|| McpBridgeEndpoint {
            url: "http://127.0.0.1:1234/mcp".into(),
            bearer_token: "test-token".into(),
            server_name: "rushdino".into(),
            tool_names: vec!["channel_history".into()],
        });
        let request = || ChatRequest {
            messages: vec![Message::new("1", Role::User, "hello")],
            cli_sandbox: CliSandbox::ChannelRestricted,
            mcp_bridge: bridge.clone(),
            ..Default::default()
        };
        let agy = CliHeadlessProvider::new(
            CliBackendKind::Antigravity,
            agy_bin.clone(),
            dir.path().into(),
            "model".into(),
        );
        agy.chat(request()).await.expect("agy channel response");
        let args = fs::read_to_string(&args_log).unwrap();
        let args: Vec<_> = args.lines().collect();
        let settings = args
            .windows(2)
            .find(|pair| pair[0] == "--settings")
            .unwrap()[1];
        let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
        assert_eq!(settings["toolPermission"], "request-review");
        assert_eq!(settings["agentMode"], "");
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        assert_eq!(allow.len(), usize::from(with_bridge));
        if with_bridge {
            assert_eq!(allow[0], "mcp(rushdino/*)");
        }
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for rule in ["read_file(*)", "write_file(*)", "command(*)", "read_url(*)"] {
            assert!(deny.iter().any(|value| value == rule));
        }
        assert_eq!(deny.iter().any(|value| value == "mcp(*)"), !with_bridge);
        assert_eq!(config_log.exists(), with_bridge);
        let agent = fs::read_to_string(&agent_log).unwrap();
        assert!(agent.contains("commandExecutionPolicy: off"));
        assert!(agent.contains("tools: []"));

        let oc = CliHeadlessProvider::new(
            CliBackendKind::OpenCode,
            oc_bin.clone(),
            dir.path().into(),
            "model".into(),
        );
        oc.chat(request()).await.expect("opencode channel response");
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(&config_log).unwrap()).unwrap();
        assert_denies_opencode_own_tools(&config);
        assert_eq!(
            config["mcp"]["servers"]["rushdino"].is_object(),
            with_bridge
        );
    }
}

/// A normal turn that offers no RushDino tools leaves the model with no tools at all: each CLI's
/// own tools stay off without a bridge too.
#[tokio::test]
async fn cli_turns_without_a_bridge_keep_their_own_tools_off() {
    let dir = ShimDir::new("no-bridge");
    let args_log = dir.path().join("args");
    let config_log = dir.path().join("config");
    let claude_bin = dir.write_script(
        "claude",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
cat >/dev/null
printf '%s\n' '{{"type":"result","is_error":false,"result":"ok","usage":{{"input_tokens":1,"output_tokens":1}}}}'
"#,
            args = args_log.display()
        ),
    );
    let oc_bin = dir.write_script(
        "opencode",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
cp opencode.json "{config}"
printf '%s\n' '{{"type":"text","part":{{"text":"ok"}}}}'
"#,
            args = args_log.display(),
            config = config_log.display()
        ),
    );
    let agy_bin = dir.write_script(
        "agy",
        &format!(
            r#"printf '%s\n' "$@" > "{args}"
printf '%s\n' '{{"event":"result","result":{{"status":"SUCCESS","response":"ok"}}}}'
"#,
            args = args_log.display()
        ),
    );
    let request = || ChatRequest {
        messages: vec![Message::new("1", Role::User, "hello")],
        ..Default::default()
    };
    let logged = || -> Vec<String> {
        fs::read_to_string(&args_log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    };
    let provider = |kind, bin: &PathBuf| {
        CliHeadlessProvider::new(kind, bin.clone(), dir.path().into(), "model".into())
    };

    provider(CliBackendKind::Claude, &claude_bin)
        .chat(request())
        .await
        .expect("claude response");
    let args = logged();
    assert!(args.windows(2).any(|w| w == ["--tools", ""]), "{args:?}");
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
    assert!(args.iter().any(|a| a == "--disallowedTools"), "{args:?}");
    assert!(!args.iter().any(|a| a == "--mcp-config"), "{args:?}");

    provider(CliBackendKind::OpenCode, &oc_bin)
        .chat(request())
        .await
        .expect("opencode response");
    assert!(!logged().iter().any(|a| a == "--auto"));
    let config: serde_json::Value =
        serde_json::from_slice(&fs::read(&config_log).unwrap()).unwrap();
    assert_denies_opencode_own_tools(&config);
    assert!(config.get("mcp").is_none());

    provider(CliBackendKind::Antigravity, &agy_bin)
        .chat(request())
        .await
        .expect("agy response");
    let args = logged();
    let settings = args
        .windows(2)
        .find(|pair| pair[0] == "--settings")
        .expect("settings")[1]
        .clone();
    assert!(args.windows(2).any(|w| w == ["--agent", "rushdino-turn"]));
    let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    for rule in ["read_file(*)", "write_file(*)", "command(*)", "mcp(*)"] {
        assert!(deny.iter().any(|value| value == rule), "{rule}: {deny:?}");
    }
    assert!(settings["permissions"]["allow"]
        .as_array()
        .unwrap()
        .is_empty());
}

/// Every opencode config RushDino writes denies opencode's own tools and nothing else.
fn assert_denies_opencode_own_tools(config: &serde_json::Value) {
    let rules = config["permissions"].as_array().expect("permissions");
    for action in [
        "shell",
        "execute",
        "edit",
        "read",
        "glob",
        "grep",
        "webfetch",
        "websearch",
        "external_directory",
        "subagent",
        "skill",
    ] {
        assert!(
            rules.iter().any(|rule| rule["action"] == action
                && rule["resource"] == "*"
                && rule["effect"] == "deny"),
            "permissions must deny {action}: {rules:?}"
        );
    }
    assert!(
        rules.iter().all(|rule| rule["effect"] == "deny"),
        "{rules:?}"
    );
}

#[tokio::test]
async fn cli_headless_passes_user_attachments_for_claude_codex_and_opencode() {
    use rushdino_common::models::{ToolImage, UserAttachment};
    use std::sync::Arc;

    let make_user = || {
        let mut msg = Message::new("u1", Role::User, "check attachments");
        msg.attachments = vec![
            UserAttachment::Image(ToolImage {
                mime_type: "image/png",
                data: Arc::from(&b"img"[..]),
                width: 2,
                height: 2,
            }),
            UserAttachment::File {
                filename: "note.pdf".into(),
                mime_type: "application/pdf",
                data: Arc::from(&b"pdf"[..]),
            },
            UserAttachment::Audio {
                filename: "voice.mp3".into(),
                format: "mp3",
                mime_type: "audio/mpeg",
                data: Arc::from(&b"aud"[..]),
            },
        ];
        msg
    };

    // Claude receives structured multimodal blocks on stdin.
    let claude_dir = ShimDir::new("claude-attach");
    let claude_stdin = claude_dir.path().join("stdin.json");
    let claude_bin = claude_dir.write_script(
        "claude",
        &format!(
            "cat > \"{}\"\nprintf '%s\\n' '{{\"type\":\"result\",\"is_error\":false,\"result\":\"ok\"}}'",
            claude_stdin.display()
        ),
    );
    let claude = CliHeadlessProvider::new(
        CliBackendKind::Claude,
        claude_bin,
        claude_dir.path().to_path_buf(),
        "claude-sonnet-4-6".into(),
    );
    claude
        .chat(ChatRequest {
            messages: vec![make_user()],
            ..Default::default()
        })
        .await
        .unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&claude_stdin).unwrap()).unwrap();
    assert_eq!(
        payload["message"]["content"],
        serde_json::json!([
            {"type": "text", "text": "check attachments"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aW1n"}},
            {"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "cGRm"}}
        ])
    );

    // Codex receives --image <temp-path> for image attachments.
    let codex_dir = ShimDir::new("codex-attach");
    let codex_args = codex_dir.path().join("args.log");
    let codex_bytes = codex_dir.path().join("img.bin");
    let codex_bin = codex_dir.write_script(
        "codex",
        &format!(
            "prev=\"\"\nfor arg in \"$@\"; do\n  printf '%s\\n' \"$arg\" >> \"{}\"\n  if [ \"$prev\" = \"--image\" ]; then cp \"$arg\" \"{}\"; fi\n  prev=\"$arg\"\ndone\ncat > /dev/null\nprintf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"ok\"}}}}'\nprintf '%s\\n' '{{\"type\":\"turn.completed\"}}'",
            codex_args.display(),
            codex_bytes.display()
        ),
    );
    let codex = CliHeadlessProvider::new(
        CliBackendKind::Codex,
        codex_bin,
        codex_dir.path().to_path_buf(),
        "gpt-5-codex".into(),
    );
    codex
        .chat(ChatRequest {
            messages: vec![make_user()],
            ..Default::default()
        })
        .await
        .unwrap();
    let args = fs::read_to_string(&codex_args).unwrap();
    assert!(args.contains("--image\n"), "{args}");
    assert_eq!(fs::read(&codex_bytes).unwrap(), b"img");

    // OpenCode receives --file <temp-path> for both images and files.
    let oc_dir = ShimDir::new("opencode-attach");
    let oc_args = oc_dir.path().join("args.log");
    let oc_bin = oc_dir.write_script(
        "opencode",
        &format!(
            "for arg in \"$@\"; do printf '%s\\n' \"$arg\" >> \"{}\"; done\nprintf '%s\\n' '{{\"type\":\"text\",\"part\":{{\"text\":\"ok\"}}}}'",
            oc_args.display()
        ),
    );
    let oc = CliHeadlessProvider::new(
        CliBackendKind::OpenCode,
        oc_bin,
        oc_dir.path().to_path_buf(),
        "openai/gpt-5".into(),
    );
    oc.chat(ChatRequest {
        messages: vec![make_user()],
        ..Default::default()
    })
    .await
    .unwrap();
    let args = fs::read_to_string(&oc_args).unwrap();
    assert_eq!(args.matches("--file\n").count(), 3, "{args}");
}
