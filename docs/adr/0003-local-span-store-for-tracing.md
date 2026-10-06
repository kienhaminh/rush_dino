# Tracing uses a local SQLite span store

Status: accepted

Every unit of work is recorded as a tree of spans in the local SQLite database: user request → Main routing → PM decision → delegation or Workflow run → node attempt → individual LLM and tool calls, each with tokens, latency, error, and truncated input/output. Quality control, Issues, bottleneck detection, and self-improvement all query this store directly, so it must be local and queryable, not an export.

## Considered Options

- **OpenTelemetry export to Langfuse/Phoenix**: rejected as the primary store; breaks local-first operation and puts the data self-improvement needs behind an external API. May be added later as an optional exporter.
- **Stitching `tool_logs`, `usage_metrics`, and orchestration events at read time**: rejected; no parent/child structure across Main, PM, and node attempts.

## Consequences

- Retention: detailed spans for 30 days (configurable); daily aggregates by project, playbook, and agent forever; spans linked to an open Issue or improvement proposal kept until it closes.
- Failures are classified two ways: structural (tool error, timeout, budget exceeded, loop/stall, retries exhausted) by rules; quality (which criterion failed, user correction) by an LLM labeller. Similar failures are grouped into Issues.
- Every run is scored by an independent Verifier agent (never the executor) against its criteria; Playbooks may add review Gates.
