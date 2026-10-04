# Agents decide when to ask; the user answers in the chat

Status: accepted

## Context

ADR 0014 proposed three permission modes and a Decisions panel where the operator approves what agents ask to do. In practice that made the operator an inbox: every dangerous `bash` command, every coding-agent tool call and every request for a key waited for a person, and a run with no chat session, such as a background session, could not ask at all. The team's value is that its agents split and coordinate work among themselves. The operator talks to one agent, Dino, and that conversation is the only place the operator is asked anything.

## Decision

- **No approval for tool calls.** Tool calls, shell commands and coding-agent runs go ahead without asking. `bash` has no command denylist. `coding_agent` runs Claude Code in a directory the server accepted as a project directory, and the user picks how it behaves in Settings → Coding Agents (`coding_agents.permission_mode`, read on each run): `bypass`, the default, starts it with `--permission-mode bypassPermissions`; `ask` turns each tool call it asks permission for into an Allow or Deny question in the chat. The tool-approval gate, `POST /api/approval/:id`, the `approval_request` and `approval_response` frames, the `pending_approval` chat state, `rushdino approvals` and the Decisions panel are removed. `GET /api/approvals` lists the questions and command approvals still waiting.
- **Command tasks run without waiting.** The `approval` command scope, `approvalRequired` on a task grant, the durable `command_approvals` table and the `awaiting_approval` command status are removed, and so is `commands.approval_ttl_secs`. A migration drops the table, its event triggers and the grant column. The contract field that documented a command's approval rule is `authority`.
- **The user is asked through one tool.** `request_user_input` (a question with options, or a form) appears as a card in the chat and the run waits as awaiting input. An agent asks only when the answer changes the work.
- **A secret is never typed into a chat field.** A value typed into a field reaches the model, so the masked field and the vault behind it are removed. A tool call that still sets `secret` is rejected. Credentials are entered in Settings → API Keys.
- **What still bounds an agent:** its tool scope, its Project scope, the kill switch, the spend caps, the confinement of `exec.process` and scripts, and the refusal to read credential files.

## Supersedes ADR 0014

Permission modes are not built. A background session runs its tools as any other run does. ADR 0013 and ADR 0015 no longer depend on them.

## Open Questions

- Spec revision approval (ADR 0008), lesson approval and experiment promotion are gates on artifacts, not on running agents. They are unchanged.

## Consequences

- A message from the authorized Telegram account can start any command an agent can run. Telegram groups still have no local tools.
- `RunState::AwaitingApproval`, `RunState::Blocked`, the `approval_state` and `policy_decision` columns, the `awaiting_approval` value of the command task state check and old `approval.state` command events stay readable for old rows; nothing writes them.
- The marketing pages and any copy that promises approval gates need rewriting.
