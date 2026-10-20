# OpenCode runs as a coding agent over ACP

Status: accepted

## Context

OpenCode Zen serves free models, but only to OpenCode itself: an OpenCode provider profile calling `https://opencode.ai/inference` with an API key gets HTTP 403 `FreeTierError` ("OpenCode's free tier can only be used from within OpenCode"). Making RushDino's HTTP provider look like OpenCode, by copying its credentials, headers or client identity, would work around the provider's restriction, so RushDino does not do it. What RushDino can do is run the real CLI, as `coding_agent` already does for Claude Code and Pi.

OpenCode has two headless modes. `opencode run --format json` prints events, but its only way past a permission prompt is `--auto`, which approves everything and would skip RushDino's shell judgement (ADR 0017). `opencode acp` speaks the Agent Client Protocol: JSON-RPC on stdio, `session/new` / `session/load` / `session/prompt`, tool progress as `session/update` notifications and permission prompts as `session/request_permission` requests the client answers.

## Decision

- **`coding_agent` runs OpenCode with `agent: "opencode"` over ACP.** The adapter starts `opencode acp`, sends `initialize`, opens a session with the run's `cwd` and no extra MCP servers, sends the prompt and reads until the prompt's response. `opencode acp` starts its own `opencode serve --stdio` child, not the user's background service, so the whole run stays in one process group that the adapter kills at the end, on timeout or on abort.
- **Shell commands ask RushDino.** With a permission handler the adapter sets `OPENCODE_CONFIG_CONTENT={"permission":{"shell":"ask"}}`, so every shell call becomes a `session/request_permission`; this content overrides a `"shell": "allow"` in the user's own configuration file, and the adapter sets it after the task's environment. A `shell` request is judged as `Bash` with the same input, as for Claude Code and Pi; other requests are allowed. The adapter selects the `allow_once` or `reject_once` option, never `allow_always`. Without a handler it leaves OpenCode's configuration alone and allows every request. Client-side `fs/*` and `terminal/*` requests are refused, since the adapter advertises neither capability.
- **OpenCode keeps its own model and sign-in.** The run uses the model the user picked in OpenCode, including its free models. RushDino never reads OpenCode's credentials. An `Authentication required` error ends the run with a note to run `opencode auth login`.
- **Resume uses `session/load`.** `resume_session_id` must be an opaque ID (letters, digits, `_`, `-`). The history that `session/load` replays is not recorded as this run's work.
- **Events.** A tool's start is recorded when it first reports `in_progress` (the first `tool_call` has no input yet), with the command, path or title as detail; `completed` or `failed` records its finish. `subagent` and `task` calls are subagent events. The result is the text of the last agent message; a stop reason other than `end_turn` (for example `cancelled` after a denied command) makes the run an error.
- **The fence.** The run is fenced like other coding agents (ADR 0018), with OpenCode's state directories `~/.local/share/opencode` and `~/.local/state/opencode` writable. `~/.cache` is already a package cache.

## Consequences

- Dino can hand coding work to OpenCode's free models; Main chat itself still needs an HTTP provider such as OpenRouter.
- Settings reports OpenCode as connected when `~/.local/share/opencode/auth.json` exists, which does not prove the stored key is still valid; an expired key surfaces as the run's authentication error.
- MCP servers in the user's own OpenCode configuration still load; RushDino adds none.
- The adapter depends on OpenCode naming its shell tool `shell` (OpenCode 2.x). If a release renames it, shell commands stop asking until the adapter's configuration is updated.
