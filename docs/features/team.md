---
title: "Team and delegation"
description: "Teammates the operator defines, and how Main hands work to them."
---

A team is Main plus the bots the operator creates. A new install has Main alone.

<Info>**Status:** Built.</Info>

## How it works

```mermaid
flowchart LR
  Op["Operator"] -->|message| Main
  Main -->|"delegate (up to 4 at once, 3 levels deep)"| A["Teammate A"]
  Main -->|delegate| B["Teammate B"]
  A -->|result| Main
  B -->|result| Main
  Main -->|"one answer"| Op
  UI["UI action"] --> BG["Background session (read-only)"]
```


- **An agent is a definition:** a prompt, a model tier, tools and mission tags, stored as a file and shared by the whole install. Each use runs in its own session with its own workspace.
- **Main delegates focused work** to a teammate it picks by mission tags and capabilities, and turns the results into one answer.
- **Delegations in one batch run together,** up to four at the top level and three levels deep. A teammate has one session, so two delegations to it take turns.
- **A delegation survives a restart.** Finished results are reused. A tool, shell or process with no recorded result is reported as unknown and is not run again.
- **A UI action runs in a Background session:** a separate, read-only conversation that never touches Main's draft or queue and never acts as Main.


## Rules

### UI actions run in background sessions

- **A UI action gets its own session.** It never touches Main's draft, selection, transcript or queue.
- **Readable, not writable.** The operator sees the session's state, result and failure, and cannot write to it; it takes no follow-up message. Its result is delivered once, to the session.
- **The kind of action fixes the tools.** A request names a known kind, and each kind declares a short tool list. A session without a kind has no tools.
- **Never Main, and read-only.** A background session's shell and the processes it starts cannot call Main routes or any agent route that changes something; they reach reading routes only. It lists and opens no session or run, its own included. It cannot delegate.
- **Same safety as any run.** It follows the install's shell security level and execution limits.

Why: UI actions in Main would block typed messages and mix machine-made prompts into the operator's conversation. Invisible sessions are rejected because the operator must see progress and failures. A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could manage RushDino or put words in the operator's chat, so its authority matches its read-only tool scope. Rejected: giving it the whole agent tier, since processes and inbox messages are writes no UI action needs.

### Agent definitions belong to the install; sessions are isolated

- **One set of definitions.** An Agent's instructions, skills, tools and model preferences are defined once for the install and are not copied per task. A new home starts with Main alone: startup installs no teammate and the operator creates the team.
- **Sessions are isolated.** Session identity, transcript, workspace, queue and authority are independent of the definition. Reusing an Agent never transfers another execution's context or permissions.
- **Only Main changes the team.** Of agents, only Main creates or changes a lasting definition, and only on an explicit operator request. Other sessions may read definitions.
- **A Space's teammates join the same team.** They carry their Space as owner and are brought by the Space, not created by Main. Not built.
- **A session is not a sandbox.** Security levels, the fence, tool scope and run cancellation apply to every session.

Why: per-task copies of agents drift and multiply. One definition per Agent with isolated sessions avoids that without leaking context or authority between sessions.

### Main delegates to teammates in one recoverable chain

- **Main does simple work itself and delegates focused work.** It picks an existing teammate by its mission tags and capabilities. There is no second coordinating bot.
- **A delegate keeps the run's scope.** It inherits the parent run's execution scope, security level and original operator request, works in its own agent workspace and cannot manage the team.
- **Bounds.** Delegations to different teammates in one tool batch run together, in at most four top-level slots. Nested delegation stops at depth 3. One teammate has one session, so two delegations to it take turns. Every other tool runs in call order.
- **A waiting cycle is refused at once:** a teammate delegating to itself, or chains that would wait on each other.
- **Writers take turns.** Teammates in one batch do not write the same workspace at the same time, and shells that can write the shared temp directories share one write scope, so each effect can be attributed to one teammate. Authorization completes before a shell waits for that scope. This trades shell concurrency for attribution without parsing commands.
- **Inbox work queues per teammate and originating conversation.** Work from different conversations runs side by side; messages from one conversation keep their order.
- **Requests survive restart.** A run records its origin conversation and parent run. A restart resumes each in-flight delegation on its saved conversation, tools and model, and reuses completed results. Each shell approval answers only its own command, and a later sibling never replaces an earlier sibling's approval.
- **An interrupted effect is unknown, never replayed.** A tool, shell or process with no recorded result is surfaced as unknown and not run again; a model call is repeated only when no tool effect was recorded. A final answer is never delivered twice.
- **Full Access turns do not use this checkpoint.** Their delegations do not run in parallel under it, and a Full Access shell in flight at a crash is marked unknown and surfaced, not resumed.

Why: unattended work must recover from restarts without silently replaying side effects or repeating answers. Running a turn's delegations one after another is the simple way to give one approval one continuation; one chain that records every sibling lets them run together without replaying a finished or uncertain effect.

### Main synthesizes teammate results

- **One answer.** Main turns teammate results into one operator-facing answer instead of forwarding or concatenating reports.
- **Evidence stays.** Raw replies remain in the teammates' sessions, inbox history and traces; the full original is shown only when the operator asks.
- **Background sessions deliver their own result** and are not synthesized by Main.

Why: forwarded reports read as several voices and bury the answer. Work that went through Main comes back as one answer while the evidence stays traceable.

## Related

<CardGroup cols={2}>
  <Card title="Main chooses a tier for delegated work" icon="microchip" href="/features/models#main-chooses-a-tier-for-delegated-work">The model tier a teammate runs on.</Card>
  <Card title="Shell safety and access" icon="shield-halved" href="/features/safety">The security level and fence every session follows.</Card>
  <Card title="Chat with Main" icon="comments" href="/features/chat">The conversation delegated work reports back to.</Card>
  <Card title="Glossary" icon="book" href="/glossary">Agent, Teammate, Background session and the other terms used here.</Card>
</CardGroup>

## Where the code starts

| Path | Holds |
| --- | --- |
| `crates/agent/src/agent_manager.rs` | Agent definitions and their workspaces |
| `crates/agent/src/tools/delegate_to_agent.rs` | The `delegate` tool |
| `crates/agent/src/approval_checkpoint.rs` | The recoverable call chain of a turn |
| `crates/agent/src/team_inbox.rs` | Messages queued for a teammate |
| `crates/agent/src/inbox_dispatcher.rs` | Dispatch of queued inbox work |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/routes/agents.rs` | Agent management routes |
| `crates/server/src/routes/background_runs.rs` | Starting and listing background runs for UI actions |
| `web/src/features/agents` | The team screen |
