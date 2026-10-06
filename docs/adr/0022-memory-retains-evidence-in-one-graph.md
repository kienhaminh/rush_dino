# Memory retains evidence and history in one graph

Status: accepted design; implementation pending.

Memory uses one knowledge graph connecting entities, context, time and evidence from past conversations, feedback and Documents to present work. Short-term and long-term classify access activity: infrequently used memory moves to long-term while remaining searchable; nightly Jev-assisted dreaming organizes memory without automatically deleting its content, evidence or history. This preserves traceability at the cost of growing retained storage: messages remain local, Document versions live in managed Git, and insufficient capacity pauses new writes without deleting history.

This supersedes ADR 0004's permission for automatic destructive memory cleanup; its other improvement policies remain unchanged. The [Memory design](../design/memory.md) records agreed retrieval and repair behavior; numerical scoring and resource limits remain implementation parameters to validate.
