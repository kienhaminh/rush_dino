# Spend caps for API keys, and agents that watch their budget

Status: superseded by ADR 0033, which removes the spend caps and the spend ledger.

## Context

The spend ledger kept two caps: USD for priced API-key calls and a token cap for subscription or OAuth logins and unpriced models. A subscription call costs nothing per call, so the token cap only stopped work the operator had already paid for. A call that exceeds a cap is denied mid-run, and the agent never learns how much budget is left.

## Decision

Built:

- **Caps are USD and API-key only.** The global and per-Project daily caps apply to LLM calls that use an API key with a known price. Calls that use subscription or OAuth sign-in, and calls to an unpriced model, are recorded for Metrics but never capped, warned or denied. The token cap, its configuration and its API fields are removed.
- **Verdict by origin stays.** Exceeding a cap warns Main's typed turns and denies every other origin, including background sessions.

Planned (not built):

- **Estimate before a run.** Before a UI action starts, the server estimates its API-key cost from earlier runs of the same kind in the ledger, or a conservative default. If the estimate exceeds what is left of the day, the action does not start and the operator is asked in the chat.
- **Tell the agent.** Each turn of a background session states the remaining budget. Near a threshold (80% of its share) the agent is told to wrap up and return a partial result.
- **The hard denial stays** as the last guard.

## Considered Options

- **Keep a token cap for subscriptions**: rejected. Subscriptions have their own quota, shown in Metrics, and a second cap duplicates it.
- **Remove all caps and only display spend**: rejected. API keys are the one place a runaway loop costs money.
- **Rely on denial alone**: rejected. It kills work midway without a chance to summarize.

## Consequences

- A breaking change to config, the limits API and the project limits table.
- The Project daily caps sheet drops its token field.
- Estimates are rough; a wrong one only makes a run start or hold back early, since denial still backs it up.
