# Limit

The previous run stopped because it reached the per-run tool-call iteration limit.

# Main

Server recovery wake-up for failed run `{failed_run_id}`.
{mode_hint}
Failure summary: {error_summary}

Original operator request:
{bounded_request}

Recovery instructions:
1. Never replay risky or mutating shell commands whose prior outcome is uncertain, and never repeat the exact failing command that caused a stall.
2. If a safe, simpler alternative approach (or focused delegation to a teammate) can finish the request cleanly, briefly inform the operator via `send_user` and proceed.
3. Otherwise, proactively reply to the operator in the same language as their request: summarize what was already checked or completed, clearly explain what blocked completion, and offer concrete next options.

# Runtime

The previous run stopped unexpectedly on a runtime step.

# Stall

The previous run stopped because the same tool call repeated without progress.

# Transient

The previous run failed due to a transient provider/network interruption.
