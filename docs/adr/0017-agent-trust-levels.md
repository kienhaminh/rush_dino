# Agents earn trust for shell commands and file changes

Status: accepted

## Context

ADR 0016 removed every approval so the team could coordinate without waiting for a person. That is right for Main and the agents the user already works with, but a teammate Main or a PM creates later runs `bash` and writes files with nothing between it and the machine. The user wants a new agent to ask first, and to stop asking as it proves itself, with the questions in the chat with Main.

## Decision

- **Two categories, three levels.** Each agent has a trust level for shell commands (`bash`, and the shell commands a coding agent runs) and for file changes (`write`, `edit`). L0 asks before every call. L1 asks only about a program or folder the user has not allowed. L2 never asks.
- **Defaults.** Main, the Project PMs and every agent that exists when this ships are L2; an agent created afterwards, through Settings or by `spawn_agents`, starts at L0. An agent without a stored level is L2.
- **The question is a card in Main's chat.** The card names the agent and shows the command or path; a delegate's card goes to the chat of the run it works for, not to its own conversation. The options are Allow once, Always allow `<pattern>` (L1 only), Deny, and after five approvals at L0 or ten at L1 an offer to raise the level one step. A typed answer fails the call with that text. A run with no chat to ask in fails the call and says to raise the level in Settings.
- **Patterns are narrow.** A shell pattern is a simple command's program (`cargo *`); a command that chains, pipes, redirects or substitutes gets no pattern and asks every time, so an allowed `ls *` cannot carry `ls; rm -rf x`. A file pattern is the folder (`docs/**`, matching the folder itself or a path under it); a path with `..` gets none.
- **A denial never lowers a level.** It resets the approval count. Only the user changes a level: from the offer on a card, or in Settings → Security → Agent trust (`GET /api/agents/trust`, `PATCH /api/agents/:id/trust`), which applies at once.
- **Coding agents follow the caller.** `coding_agent` starts Claude Code without asking when the calling agent is L2 for shell commands. Otherwise Claude Code asks before each tool call and its `Bash` calls, and its writes outside the working directory, go through the same card and patterns. Its other tools run. The `coding_agents.permission_mode` setting is removed.
- **Not covered.** `exec.process` of a command task runs in its own confined domain and is not gated by a level.

## Amends ADR 0016

"Tool calls, shell commands and coding-agent runs go ahead without asking" holds at L2. The rest of ADR 0016 is unchanged: the user is asked only through cards in the chat, never for a secret.

## Consequences

- Levels live in `agent_trust`, one JSON row per agent; the gate is the `TrustGate` tool wrapper around `bash`, `write` and `edit`, and `TrustPermission` for coding agents.
- A cron or background run by an L0 agent cannot ask and its shell and file calls fail until the level is raised.
- A command that was approved once at L0 is only remembered when the user takes the L1 offer or chooses Always allow at L1.
