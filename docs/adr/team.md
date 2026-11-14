# Team and conversations

The operator talks to Main by default and, once built, to any teammate directly (ADR 0102); UI actions run in separate background sessions the operator can read but not write. Agent definitions belong to the install (one set; ADR 0102 plans a team per Space) and are used through isolated sessions. Main picks a teammate by role for each task, or does the work itself, and turns teammate results into one answer. Agents run their tools without approval, except a shell command rated risky, and ask the user a question only when the answer changes the work.

## Main is the default conversation (ADR 0010, 0013)

- Direction (ADR 0102): Main is where the operator talks by default, and the operator can open a direct chat with any Agent of the Space's team. Not built: today the bullets below hold and Main is the only conversation the operator writes in.

- The operator has one writable desktop Main conversation. Creating a desktop conversation returns Main idempotently; older desktop conversations stay readable.
- Main is for messages the operator types. Requests and results the operator sees in Main are those typed requests and their results.
- Private agent transcripts are execution state, not conversations the operator joins.
- Main's model context groups completed tool calls with their results even when other messages arrive between them. An incomplete tool round is withheld from the context, while the full transcript stays stored.
- Sending while Main is busy is a Steering request for that same run, delivered in order at the next safe tool-round boundary. Completed tool effects and already delivered bubbles stay; the runtime neither aborts and restarts the turn nor queues another turn. A model response with no tools cannot finish while accepted steering remains unread.
- Steering admission and turn closure serialize: an accepted request is durable and visible as a user message, or a closed run refuses it. Retrying the same run/request identity and text is idempotent, including after completion; a different text cannot reuse that identity. The web preserves uncertain sends across reload and never silently converts a refused steering request into new work.
- Only the operator can steer the writable Main conversation. Steering keeps the run's frozen model, skills, Epoch and permission scope; it does not answer a pending question or approve a command. Stop is separate: it cancels the in-flight model request without waiting for a reply, including before headers and during a silent stream. No new completion reply is published after cancellation; already delivered progress stays visible.

- Planned (ADR 0101): work given to a team has its own conversation with that team, as its Space defines it.

Why: the operator needs one place that is always there to start from, so Main stays the default. A correction should change ongoing work rather than wait behind the answer it corrects; aborting and restarting could repeat completed effects. Being the only place was a limit, not a goal: the operator should be able to talk to the teammate doing the work.

## UI actions run in background sessions (ADR 0013)

- A UI action (a machine or disk review) starts a general background session. It never touches Main's draft, selection, transcript or queue.
- A background session is a conversation with its own run lane. The operator can read it and see its state, result and failure, but cannot write to it; it takes no follow-up message.
- A general session runs with the Operator prompt and a note that it executes a UI action. Its request must name a known kind, and the kind fixes a short, declared tool list (today `bash` and `read` for every kind, reading RushDino through the `rushdino` CLI; ADR 0045). A conversation without a kind has no tools; each new kind of general action needs its own tool list.
- Each terminal result is delivered once to the originating conversation: Main for typed requests, the session for UI actions.
- A background session follows the same shell security policy and execution limits as other runs (ADR 0016, 0033, 0066).
- **Not Main, and read-only through the CLI.** The runner starts a general session's turn as `Turn::Background` (`caller::Turn`), so its shell's caller token (ADR 0061), and any Background process it starts, is never Main although it is actor `main` at depth 0 (ADR 0064). It gets 403 `operator_only` from every Main route and 403 `read_only` from every agent route that changes something, `run start` included; it reaches only reading routes: every agent `GET`, the command catalog with only catalog and system reads, and recall without the inbox (`api_routes::reads`). It lists and opens no general session or run, its own included (ADR 0064).

Why: UI actions in Main blocked typed messages and mixed machine-made prompts into the operator's conversation. Invisible sessions were rejected because the operator must see progress and failures. A UI action's session stays read-only because it is a machine-made request, not a conversation; follow-ups go through Main or a direct chat (ADR 0102). A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could have managed RushDino or put words in the operator's chat, so its CLI authority matches its read-only tool scope. Rejected: giving it the whole agent tier (processes and inbox messages are writes no UI action needs).

## Agent definitions belong to a team; sessions are isolated (ADR 0024, 0010)

- Direction (ADR 0102): a team and its Agent definitions belong to one Space and are installed as a package. Not built: today one set of definitions serves the whole install, as below.

- Agent definitions belong to the whole system: instructions, skills, tools and model preferences. They are not copied per task.
- Session identity, transcript, workspace, queue and authority are independent of the definition. Reusing an agent never transfers another execution's context or permissions.
- Of agents, only Main creates or changes a lasting definition, and only on an explicit user team-management request. Other sessions may inspect definitions but cannot create or change the team.
- A specialist inherits its parent run's execution scope while delegated. It cannot manage the team.
- Inbox messages queue per teammate and originating conversation: work for one teammate from different conversations runs side by side, each queue in its own inbox transcript, while messages from one conversation keep their order. Messages without an origin (the HTTP route) share the teammate's one queue.
- In a recoverable Main turn, `delegate` calls to different teammates in one tool batch run together, up to four top-level slots (ADR 0093). Every other tool stays in call order. Two delegations to the same teammate take turns, since each teammate has one session. Nested delegation stops at depth 3. Independent conversation lanes remain concurrent. Full Access turns do not use this checkpoint.
- Existing security, tool fencing and run-cancellation contracts apply to every session. A session is not itself an OS sandbox.

Why: per-task copies of agents drift and multiply. One definition per Agent with isolated sessions avoids that without leaking context or authority between sessions.

## Main selects teammates by role (ADR 0026, 0024, 0010)

- Main handles simple work directly or delegates focused work.
- Main selects an existing teammate by its mission tags and capabilities. A new home starts with built-in Main alone (ADR 0102): startup installs no teammate and does not recreate a removed one, and the operator creates the team.
- Each execution keeps its admitted scope, policy, limits, trace and cancellation. Team administration still requires explicit operator intent.
- Prompt edits, including RushDino's own, wait for the normal compaction or reset boundary, and a running turn keeps its captured Epoch (ADR 0042).

Why: Main's ordinary delegation needs no second coordinating bot.

## Main synthesizes teammate results (ADR 0026)

- Main turns teammate results into one operator-facing answer instead of forwarding or concatenating reports. Raw replies stay as evidence in isolated sessions, inbox history and traces; full original material is shown only when the operator asks.
- This is ordinary answer synthesis in Main's calling turn.
- Background sessions keep their own isolated result delivery. Ordinary async inbox messages still need Main to read its inbox; synchronous delegation returns results directly to the calling turn.

Why: forwarded reports read as several voices and bury the answer. Work that went through Main comes back as one answer while the evidence stays traceable; a teammate in a direct chat answers for itself (ADR 0102).

## Ownership, durability and recovery (ADR 0010, 0024)

- A run records its origin conversation and the parent run.
- Requests survive restart through a durable inbox and transcript checkpoints. An interrupted tool with no recorded result has an unknown outcome and must be inspected before retry.
- A result receipt and its conversation message commit together, so recovery never duplicates a final message. Run updates and their events commit atomically, so parallel tool activity cannot overwrite a pending decision.
- Conversation lanes serialize their turns.
- Current execution ownership invariants are enforced by code; provider choices remain model assessed. Space ownership is not implemented (ADR 0102).

Why: unattended work must recover from restarts without silently replaying side effects or repeating answers.

## Retired: delegated repository worktrees (ADR 0067)

Retired by ADR 0102: delegations get no separate branch or worktree; a delegate works in its own agent workspace.

## Agents decide when to ask (ADR 0016, 0017)

- Shell authorization follows the operator-selected security level (ADR 0066, 0087; one for the install). A Decisions panel is not built.
- Direct delegation, agent-started process callers and inbox queues inherit the run's security level and original operator request.
- Under Standard, a risky shell command shows an Allow/Deny card in the run's chat; a run without a chat fails the command. Auto Review and Full Access follow ADR 0066.
- Nonblocking progress uses `send_user` within its current Main run (ADR 0090); it never asks a question or captures an answer. An agent asks the user only through `request_user_input`, a question or form card in the chat while the run waits for input, and only when the answer changes the work.
- Question cards treat select and multiselect options as suggestions and offer a typed Other answer. Form cards keep closed option membership; both surfaces follow the server's `kind` discriminator.
- A secret is never typed into a chat field, because the value would reach the model. Credentials are entered in Settings.
- An agent stays bounded by its tool scope, run cancellation, execution limits and auto-pause. Shell confinement and credential protection depend on the selected security level (ADR 0066).

Why: approving every tool call made the operator an inbox. ADR 0066 adds an explicit choice of shell security (ADR 0087).

## Parallel delegations share one recoverable chain (ADR 0093)

- In one recoverable Main turn, only `delegate` calls to different teammates in the same tool batch run at the same time. Four top-level slots and depth 3 stay. The same teammate stays serialized on its one session, at every depth; a delegation whose wait would come back to its own caller (a teammate delegating to itself, A → B → A, or two chains each waiting on the other) is refused at once. Every other tool stays in call order.
- Checkpoint call-key and pool bindings heap-allocate their inner futures so recovery does not multiply inline tool-call state at each delegation depth; the maximum chain must fit the standard 2 MiB worker stack.
- Teammates in that batch do not write the same workspace at the same time. Overlapping write scopes take turns, so recovery can attribute each effect to one teammate.
- Within one runtime home, agent shells with effective write access to temporary directories share one temp write scope, including the implicit temp roots of an ordinary fence and unconfined shells. The execution owner holds a cross-process lock until the shell ends, including detached workers across server restart; a resumed waiter does not acquire another lock. Authorization completes before execution waits for this scope. Workspace-only fences outside temp retain parallel execution. This deliberately trades ordinary shell concurrency for attribution of shared temp effects, without parsing commands to guess their destinations; it does not coordinate external programs or Background processes.
- A literal `rushdino run wait` tool invocation uses the runtime directly, with the same CLI argument grammar and session visibility, without starting a shell or acquiring temp. A temp-capable agent process cannot use the blocking HTTP wait for an unfinished run; wrapped CLI waits fail with instructions to use the literal call. Operator waits, terminal snapshots and zero-timeout observations remain available. Arbitrary polling loops or external file dependencies are not made deadlock-free by this scope.
- Tool ordinals belong to one ReAct iteration. A newer batch replaces the previous batch’s effect records; late snapshots from older batches cannot restore them. Siblings in the same batch still merge.
- The root run keeps one durable call chain. Before a shell approval is published, and as each delegation is reserved, the chain records every in-flight sibling and every completed sibling. A later sibling does not replace an earlier sibling's approval. Each approval answers only its own command.
- A restart reserves the original conversation lane and resumes each in-flight delegation on its saved conversation, child run, tools, model, and opening transcript. Completed results are reused. A provider call is repeated only when no tool effect was recorded. An unrecorded tool, shell, or process stays unknown and is not run again. A process start that already has a receipt returns that receipt. Legacy delegations without a policy version re-resolve tools and model from the same current teammate definition, intersect any saved non-empty tool list, and refuse to resume if that definition cannot be resolved.
- Full Access stays outside this checkpoint. A Full Access shell in flight at crash time is marked unknown and surfaced. It is not replayed and it is not resumed as continuing work.
- A background session cannot delegate, and it says so.

Why: a recoverable turn used to run delegations one after another so one approval had one continuation. One chain can hold several siblings without replaying a finished or uncertain effect.
