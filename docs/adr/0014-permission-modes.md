# Permission modes: Manual, Auto and Danger

Status: superseded by ADR 0016

## Context

Tool approvals go through a gate that asks over the chat WebSocket session, so a run with no such session, such as a background session, cannot ask and its tool call fails. Command approvals and requested input have their own paths, `bash` runs on the host, and the operator cannot choose how much RushDino asks.

Codex and Claude Code both split the question in two. A technical boundary (a sandbox) decides what a command can reach. A mode decides who answers when an action goes past it. Both offer three user-facing modes: ask the user; let a separate reviewer model decide (Codex "Approve for me", Claude Code "Auto"); never ask (Codex "Full access", Claude Code "Bypass permissions"). An unattended run that nobody can ask fails closed unless the action was allowed beforehand.

## Decision

- **Three modes, one app-wide setting.** **Manual** asks the operator in Decisions for every approval. **Auto** sends each approval request to a reviewer model that approves or denies it and records its reason in the trace; requests it denies or marks as high risk go to Decisions. **Danger** asks nothing, must be confirmed when chosen, is never the default and stays visible in the window header.
- **Background sessions inherit the mode.** In Manual, a background run waits as "awaiting approval" and its request shows in Decisions with the run and session.
- **The mode never widens a scope.** An agent's tool scope, Project scope and the kill switch apply in every mode.

## Open Questions

- The technical boundary: whether `bash` gains a Seatbelt sandbox so sandboxed commands need no approval, as in both reference tools.
- Unattended work (cron, Workflows): which modes apply when no operator is present, and whether Manual fails closed there.
- The reviewer: which model or tier, how its calls are metered against ADR 0015, and what always reaches a human in Auto (deleting outside the workspace, secrets, a new network host).
- The unwired guardrail module in `crates/security` (trust levels, policy rules, an approval broker): reuse it for these modes or delete it.
- Telegram groups and other surfaces: whether Danger is allowed there.
- Remembered allow rules per Project, as Claude Code keeps them.

## Consequences

- Nothing here is built. The gate, the approval card and Decisions gain the originating run and session, and Settings gains the mode.
- `GLOSSARY.md` gains **Permission mode** when the work starts.
