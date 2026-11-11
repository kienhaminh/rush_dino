# Team and conversations

The operator talks to one agent, Main, in one writable conversation. UI actions run in separate background sessions the operator can read but not write. Agent definitions are shared across the whole system and used through isolated, Project-scoped sessions; a Project owns context and work, not a designated PM. Main picks a teammate by role for each task, or does the work itself, and turns teammate results into one answer. Agents run their tools without approval, except a shell command rated risky, and ask the user a question only when the answer changes the work.

## One Main conversation (ADR 0010, 0013)

- The operator has one writable desktop Main conversation. Creating a desktop conversation returns Main idempotently; older desktop conversations stay readable.
- Main is for messages the operator types. Requests and results the operator sees in Main are those typed requests and their results.
- Private agent transcripts are execution state, not conversations the operator joins.
- Main's model context groups completed tool calls with their results even when other messages arrive between them. An incomplete tool round is withheld from the context, while the full transcript stays stored.

Why: one outward identity keeps the operator's conversation coherent. A second place to converse would split it.

## UI actions run in background sessions (ADR 0013)

- A UI action (Project initialization or retry, Spec generation, a machine or disk review, an automation investigation) starts a background session, optionally bound to a Project. It never touches Main's draft, selection, transcript or queue.
- A background session is a conversation with its own run lane. The operator can read it and see its state, result and failure, but cannot write to it; it takes no follow-up message.
- A Project-bound session is a request to that Project's coordinating session and shows in Project Activity through the run's Project binding.
- A general session runs with the Operator prompt and a note that it executes a UI action. Its request must name a known kind, and the kind fixes a short, declared tool list (today `bash` and `read` for every kind, reading RushDino through the `rushdino` CLI; ADR 0045). A kind cannot be combined with a Project. A conversation without a kind has no tools; each new kind of general action needs its own tool list.
- Each terminal result is delivered once to the originating conversation: Main for typed requests, the session for UI actions.
- A background session runs its tools without asking (ADR 0016) and stops on the kill switch like any non-interactive run.
- **Not Main, and read-only through the CLI.** The runner starts a general session's turn as `Turn::Background` (`caller::Turn`), so its shell's caller token (ADR 0061), and any Background process it starts, is never Main although it is actor `main` at depth 0 (ADR 0064). It gets 403 `operator_only` from every Main route and 403 `read_only` from every agent route that changes something, `run start` included; it reaches only reading routes: every agent `GET`, the command catalog with only catalog and system reads, and recall without the inbox (`api_routes::reads`). It lists and opens no general session or run, its own included (ADR 0064). A Project-bound session's request runs as Project Main but not as Main: it keeps the agent tier inside its Project (Spec generation drafts a Spec) and gets no Main route and no turn.

Why: UI actions in Main blocked typed messages and mixed machine-made prompts into the operator's conversation. Invisible sessions were rejected because the operator must see progress and failures. Writable sessions were rejected because they split the one outward identity; follow-ups go through Main instead. A background session reads untrusted content (a folder, a failing automation's output) with nobody watching; as Main it could have managed the workspace or put words in the operator's chat, so its CLI authority matches its read-only tool scope. Rejected: giving it the whole agent tier (Tasks, Workflows, cron, processes and inbox messages are writes no UI action needs).

## Shared agent definitions and isolated sessions (ADR 0024, 0010)

- Agent definitions belong to the whole system: instructions, skills, tools and model preferences. They are not copied per task or Project, and creating a Project creates none.
- Session identity, transcript, workspace, queue and authority are independent of the definition. Project A never inherits Project B's conversation or permissions because both use the same agent.
- Of agents, only Main creates or changes a lasting definition, and only on an explicit user team-management request. Project-scoped sessions may inspect definitions but cannot create or change the shared team, control another Project, or control Main's global team.
- A specialist inherits its Project scope and parent run while delegated. It cannot manage the team or Workflows.
- Inbox messages queue per teammate and originating conversation: work for one teammate from different conversations runs side by side, each queue in its own inbox transcript, while messages from one conversation keep their order. Messages without an origin (the HTTP route) share the teammate's one queue.
- In a recoverable Main turn, `delegate` calls to different teammates in one tool batch run together, up to four top-level slots (ADR 0093). Every other tool stays in call order. Two delegations to the same teammate take turns, since each teammate has one session. Nested delegation stops at depth 3. Independent conversation lanes remain concurrent. Full Access turns do not use this checkpoint.
- Deleting a Project never deletes a shared definition. Migration kept existing Project-specific definitions, with their customizations, as reusable definitions; agents are never merged by similar names or prose.
- Project-scoped sessions receive the installed skill index, Workflow guidance and the Project context snapshot: Project instructions, approved Spec criteria and changed sections, refreshed at Epoch boundaries (ADR 0023). Their file tools edit drafts and working documents in their own managed Library; approved Specs and uploads stay read-only.
- Existing security, tool fencing and kill-switch contracts apply to every session. A worktree or session is not itself an OS sandbox.

Why: per-Project copies of agents drifted and multiplied. Sharing definitions while isolating sessions keeps one team without leaking context or authority between Projects.

## Main selects teammates by role (ADR 0026, 0024, 0010)

- A Project owns context and durable work, not a designated PM. Creating a Project assigns no agent.
- Main coordinates Project requests in a separate, Project-scoped transcript. It can handle simple work directly, delegate focused work, or create a durable Workflow.
- Main selects an existing teammate by its mission tags and capabilities. The starter roles are Rex (coordination), Ankylo (code), Bronto (planning), Parasaur (writing), Stego (research) and Triceratops (review). Rex is chosen when coordination helps, not for every Project request.
- Each execution keeps its own Project binding, policy, limits, trace, cancellation and result receipt. The origin delivery session is recorded separately, so questions return to the operator and results stay in the originating conversation. Team administration still requires explicit operator intent.
- Legacy PM assignments only drain their active runs and never authorize new ones; legacy execution keeps its captured prompt and capabilities, and its sessions and transcripts are kept. A pristine bundled Rex upgrades to advisory coordination instructions and a bounded tool list; customized definitions keep their instructions and configuration; removed teammates are not recreated.
- Prompt edits, including RushDino's own, wait for the normal compaction or reset boundary, and a running turn keeps its captured Epoch (ADR 0042).
- Project coordinator sessions refresh before a new request; an interrupted request keeps its captured snapshot.

Why: a permanent PM per Project funnelled every request through one agent whether or not coordination was needed. Selecting by role lets simple work stay simple and puts specialists where they fit.

## Main synthesizes teammate results (ADR 0026)

- Main turns teammate results into one operator-facing answer instead of forwarding or concatenating reports. Raw replies stay as evidence in isolated sessions, inbox history and traces; full original material is shown only when the operator asks.
- An asynchronous Project report is internal evidence for the originating Main, not a message copied into the chat. Main reads it with the current chat context and answers in a separate, traced turn that is serialized with foreground turns and has no tools, so it cannot redispatch work and an interrupted synthesis can resume safely.
- Admission and completion are durable. A restart resumes an unfinished synthesis with its saved model; an answer already committed is not regenerated, and engine reload does not re-admit work still owned by a live conversation lane. If the model fails or is cancelled, the operator gets a short status, never the raw report. The master switch holds new synthesis work.
- Background sessions keep their own isolated result delivery. Ordinary async inbox messages still need Main to read its inbox; synchronous delegation returns results directly to the calling turn.

Why: forwarded reports read as several voices and bury the answer. One synthesized answer keeps Main the single outward identity while the evidence stays traceable.

## Ownership, durability and recovery (ADR 0010, 0024)

- A run records its Project binding, the origin conversation and the parent run. A Workflow stores its canonical Project binding separately from display links. Commands resolve the same bindings.
- Requests survive restart through a durable inbox and transcript checkpoints. An interrupted tool with no recorded result has an unknown outcome and must be inspected before retry.
- A result receipt and its conversation message commit together, so recovery never duplicates a final message. Run updates and their events commit atomically, so parallel tool activity cannot overwrite a pending decision.
- Projects run independently; each Project session serializes its own requests. Operator command tasks use independent execution queues.
- Active Project runs and Workflows must be stopped before a Project is deleted.
- Workspace and ownership invariants are enforced by code; provider choices and document quality remain model assessed.

Why: unattended work must recover from restarts without silently replaying side effects or repeating answers.

## Delegated repository worktrees (ADR 0067)

- Eligible direct delegations use a separate branch and worktree containing a snapshot of the linked Git checkout, including its uncommitted tracked and non-ignored untracked files. The original checkout and index are not changed. Unsupported snapshots fail closed.
- A successful assignment commits only its own changes. Changes overlapping the original dirty snapshot require manual review instead. Worktrees and branches are retained; the result identifies their location and commit. No merge is automatic.
- Worktree shells are confined to the assigned worktree even under Full Access, and background process starts are unavailable there. An active assignment cannot be removed. The operator can inspect and safely remove retained worktrees with `rushdino worktree list` and `rushdino worktree rm`, scoped to a Project and linked folder; removal preserves the branch and refuses changed work.
- Repository configuration may cap linked worktrees; RushDino's cap is two. Snapshot creation does not run repository setup hooks.

Why: concurrent specialists need independent changes and an inspectable handoff without overwriting the operator's checkout.

## Agents decide when to ask (ADR 0016, 0017)

- Shell authorization follows the operator-selected per-run security level (ADR 0066). Command tasks remain separate and do not wait for approval. A Decisions panel is not built.
- Direct delegation, agent-started process callers, Project relays and inbox queues inherit the run's security level and original operator request. Task and Workflow starts refuse elevated levels until their own durable propagation supports them.
- Under Standard, a risky shell command shows an Allow/Deny card in the run's chat; a run without a chat fails the command. Auto Review and Full Access follow ADR 0066.
- Nonblocking progress for private Telegram uses `send_message` within its current Main run (ADR 0090); it never asks a question or captures an answer. Otherwise an agent asks the user only through `request_user_input`, a question or form card in the chat while the run waits for input, and only when the answer changes the work.
- Question cards treat select and multiselect options as suggestions and offer a typed Other answer. Form cards keep closed option membership; both surfaces follow the server's `kind` discriminator.
- Telegram has no question card: the run asks in plain text, and the next message from the same user in that chat answers it. Other users or chats start their own run, and a question answered elsewhere or timed out no longer catches the next message. An authorized Telegram account can start any command an agent can run; Telegram groups have no local tools.
- A secret is never typed into a chat field, because the value would reach the model. Credentials are entered in Settings.
- An agent stays bounded by its tool scope, its Project scope, the kill switch and auto-pause. Shell confinement and credential protection depend on the selected security level (ADR 0066); other process and script confinement is unchanged.
- Approval gates on artifacts, such as Spec revisions, are separate and unchanged.

Why: approving every tool call made the operator an inbox. Shell checks remain separate from artifact decisions; ADR 0066 adds an explicit choice of shell security for each chat run.

## Parallel delegations share one recoverable chain (ADR 0093)

- In one recoverable Main turn, only `delegate` calls to different teammates in the same tool batch run at the same time. Four top-level slots and depth 3 stay. The same teammate stays serialized on its one session, at every depth; a delegation whose wait would come back to its own caller (a teammate delegating to itself, A → B → A, or two chains each waiting on the other) is refused at once. Every other tool stays in call order.
- Checkpoint call-key and pool bindings heap-allocate their inner futures so recovery does not multiply inline tool-call state at each delegation depth; the maximum chain must fit the standard 2 MiB worker stack.
- Teammates in that batch do not write the same workspace at the same time. Overlapping write scopes take turns, so recovery can attribute each effect to one teammate.
- Within one runtime home, agent shells with effective write access to temporary directories share one temp write scope, including the implicit temp roots of an ordinary fence and unconfined shells. The execution owner holds a cross-process lock until the shell ends, including detached workers across server restart; a resumed waiter does not acquire another lock. Authorization completes before execution waits for this scope. Workspace-only fences outside temp retain parallel execution. This deliberately trades ordinary shell concurrency for attribution of shared temp effects, without parsing commands to guess their destinations; it does not coordinate external programs or Background processes.
- A literal `rushdino run wait` tool invocation uses the runtime directly, with the same CLI argument grammar and session visibility, without starting a shell or acquiring temp. A temp-capable agent process cannot use the blocking HTTP wait for an unfinished run; wrapped CLI waits fail with instructions to use the literal call. Operator waits, terminal snapshots and zero-timeout observations remain available. Arbitrary polling loops or external file dependencies are not made deadlock-free by this scope.
- Tool ordinals belong to one ReAct iteration. A newer batch replaces the previous batch’s effect records; late snapshots from older batches cannot restore them. Siblings in the same batch still merge.
- The root run keeps one durable call chain. Before a shell approval is published, and as each delegation is reserved, the chain records every in-flight sibling and every completed sibling. A later sibling does not replace an earlier sibling's approval. Each approval answers only its own command.
- A restart reserves the original conversation lane and resumes each in-flight delegation on its saved conversation, child run, tools, model, worktree, and opening transcript. Completed results are reused. A provider call is repeated only when no tool effect was recorded. An unrecorded tool, shell, or process stays unknown and is not run again. A process start that already has a receipt returns that receipt. Legacy delegations without a policy version re-resolve tools and model from the same current teammate definition, intersect any saved non-empty tool list, and refuse to resume if that definition cannot be resolved.
- Full Access stays outside this checkpoint. A Full Access shell in flight at crash time is marked unknown and surfaced. It is not replayed and it is not resumed as continuing work.
- A background session cannot delegate, and it says so. An incomplete Workflow session fails closed. The user-facing message says the session was not resumed and why. Resuming a Workflow session is a follow-up.

Why: a recoverable turn used to run delegations one after another so one approval had one continuation. One chain can hold several siblings without replaying a finished or uncertain effect.
