# Coding-agent events and adapters

The `coding_agent` tool accepts `claude-code` and `pi`. Existing Claude arguments,
text outcomes, permission prompts, and session-resume inputs remain supported.
Workflow graph schemas and workflow-session tool restrictions are unchanged.
These adapters do not add nested workflow nodes or a new scheduler.

## Trace contract

`CodingAgentTask.events` carries observations through the existing broker. The
tool binds its sink to the local `coding_agent_run` span; external payloads cannot
choose a Workflow, node attempt, or local trace. Existing attribution is inherited.

The trace API contains `coding_agent.event` control records with an envelope
version, per-run producer epoch and sequence, provider, external session/tool
IDs, source occurrence ID when available, and bounded redacted detail. Tool
spans preserve start/result lifecycle and parent tool links. The existing trace
tree can display them without a new database or endpoint.

Source occurrence IDs deduplicate observations. A result arriving before its
start is retained until the start arrives. Missing starts or results leave partial
coverage; an agent-level success does not prove that an unobserved tool succeeded.
Interruption closes pending spans with an unknown-outcome attribute. Observations
never become scheduler dependencies or permission grants.

Storage uses the existing bounded TraceStore queue, retention and redaction.
It is diagnostic persistence, not an exactly-once execution journal. Queue loss,
parser gaps and adapter limits must not be treated as evidence of successful work.
No thinking blocks are collected. JSONL frames are capped at 1 MiB; trace details
and retained per-run state have smaller limits.

## Claude Code

Complete `assistant` tool-use blocks and `user` tool-result blocks are normalized
with `session_id`, tool-use IDs, message occurrence IDs and `parent_tool_use_id`.
Legacy activity strings remain available. The runner closes stdin after the result,
drains output, and requires a successful process exit before reporting success.

When a trace sink exists, RushDino passes observer settings through `--settings`
for that invocation, retaining `--setting-sources ''` and the existing tool
allowlist. No global or project settings file is changed. Hooks capture
SubagentStart/Stop, TaskCreated/Completed, and successful TaskUpdate calls.
TaskUpdate's explicit `addBlockedBy` and `addBlocks` inputs become
`reported_depends_on` observations, with the originating tool-use ID as evidence.
Unsupported payload shapes yield partial coverage rather than inferred edges.

Hook commands use a private temporary spool, atomic completion of bounded records,
and periodic collection while the CLI runs. Raw records are deleted after reading
and the spool is removed with the run. Only allowlisted identifiers, lifecycle
fields and declared dependency IDs enter the trace; task descriptions and
transcript paths do not. Managed Claude policies may suppress hooks, so configured
observation is explicitly marked unverified/partial.

The current tool allowlist remains Read, Edit, Write, Glob, Grep and Bash. Hook
installation does not grant Agent or task tools. Enabling those capabilities and
building a dedicated work-map UI are separate changes.

## Pi

Pi runs in RPC mode with explicit built-in tools and without ambient extensions,
skills, prompt templates or MCP tools. The adapter waits for prompt admission and
`agent_settled`; prompt acknowledgement or `agent_end` alone is insufficient.
Tool IDs and genuine parent-tool IDs become the same trace projection as Claude.

An explicitly loaded bundled extension bridges tool permission requests to
RushDino. Guarded runs verify that the extension registered its readiness command
before sending a prompt; an extension error stops the run. The adapter confines
persistent sessions to the configured runtime data directory, scoped to the
RushDino session, and accepts existing opaque resume IDs rather than arbitrary file paths.
Timeout and cancellation terminate the external process group. Pi detection checks
the executable and credential-file presence without reading credentials.

This first adapter records tool activity. It does not reconstruct an undeclared
work-item graph or automatically connect independently launched subprocess agents.
The source protocol is the official Pi RPC/CLI contract researched on 2026-10-14;
older incompatible installations must fail explicitly rather than silently bypass
permission or completion checks.

## Verification

Focused checks:

```sh
cargo test -p rushdino-agent --lib coding_events
cargo test -p rushdino-server --lib coding_agents
cargo test -p rushdino-server --test it coding_agent_runs
bun test crates/server/src/coding_agents/pi_observer.test.ts
```

The tests use real local subprocesses with scripted protocol fixtures and actual
hook commands. They require the local shell tools; the hook-installation fixture
also uses Python 3. They exercise trace persistence/redaction, streamed parent and
result IDs, explicit hook relations, malformed records, permissions and process
cleanup without paid model calls. The chat integration writes
`target/tmp/coding_agent_runs.json`. Full workspace checks and a local service
restart remain required after integration.

Verification on 2026-10-14 passed all focused checks above, the Pi extension's
Bun test (nine assertions), and `cargo check --workspace`,
`cargo clippy --workspace -- -D warnings`, and `cargo test --workspace`.
The server integration suite passed 227 tests with two ignored tests. These are
scripted CLI protocol checks, not live model certification; Pi was not installed
on the verification host and no paid model calls were made.
The debug CLI, server and supervisor were rebuilt and the local launchd service
restarted; both `rushdino status` and `/healthz` reported `ok`, with chat ready
and the shell sandbox enabled.

Release benchmark artifacts are under `dist/benchmarks/coding-events-before/`,
`coding-events-after/` and `coding-events-confirm/` (the latter two share the
`dist/benchmarks/` parent). The initial after-run measured cold boot at 1,000 ms
versus 162 ms before, while chat p50 was 7.1 ms versus 8.4 ms. A three-boot repeat
measured cold boot at 417 ms and chat p50 at 23.7 ms; idle footprint was 20.1–21.8
MiB versus 18.6 MiB before. Concurrent workspace changes and heavy system load
(one-minute load rising as high as 20) prevent attributing these differences to
this patch. Performance regression clearance remains inconclusive and requires
an isolated baseline/after comparison on an idle host.
