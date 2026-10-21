# RushDino Architecture

RushDino is a local AI workspace: Main presents one outward identity while
shared teammates selected by role carry out the user's work.
[GLOSSARY.md](GLOSSARY.md) defines the vocabulary and marks planned concepts.
The code is the implementation reference; accepted ADRs may describe work that
is still planned.

## Architectural Model

The native macOS app operates a local Rust runtime. SQLite owns durable run,
policy, approval and delivery state; workspace files own instructions and
Documents. Derived indexes, Knowledge and trace projections do not replace
those sources of truth.

| Boundary | Owns |
| --- | --- |
| macOS app | Operator interaction, server launch, authenticated transport |
| Local web app | React operator interaction; the server's web listener or the loopback dev gateway admits same-origin requests as the operator without exposing HMAC credentials to browser code |
| Server | HTTP/WebSocket adapters, provider resolution, Workflow dispatch/store, Telegram gateway |
| Agent runtime | Turns, conversation completion, queues, cron lifecycle, Epochs, kill switch, tools, Library, Specs and Trials |
| Providers | LLM transports, model catalog/tiers and subscription quotas |
| Security | Authentication, policy, path confinement and task grants |
| Supervisor | Confined process execution, journaling and recovery |
| Common | Shared contracts/configuration, schema migrations, Jev and bundled assets |

See [schema ownership](docs/schema.md) for persisted state and production owners.
Use the [logical module and test ownership map](docs/testing.md#logical-modules)
when deepening an operation or consolidating its tests across these layers.

## Task processing

Tasks own the request, criteria and phase history. Reusable Workflows describe
one processing phase; an agent chooses a Workflow and plans a bounded execution
graph for the Task's current evidence. Each phase retains its process version and
child graph. The orchestration controller advances only from settled results;
completion requires evidence for the Task criteria. Unknown effects require
review through the existing execution recovery controls.

Settled failures feed outputs, errors and validator reports back to planning.
Adaptive script repairs add immutable batches in the same phase while retaining
prior evidence; fixed workflows require explicit review and recovery. Legacy
phase routing retains its separate repair phases. Captured outcomes cannot be retried underneath a subsequent
decision, and failed phases cannot supply completion evidence. Interrupted
planning or uncertain execution still requires operator recovery and Resume.

The web Tasks board and agent `task` tool share the Task service. The Workflows
catalog uses `/api/processes`; legacy `/api/workflows` remains the graph execution
API and audit screen. See [ADR 0028](docs/adr/0028-task-process-phases.md).

The [script workflow runtime](docs/design/workflow-scripts.md) makes each
node execute a script with explicit inputs, outputs and a required node validator.
PM can create fixed Workflows with reviewable, reusable versions or adaptive
Workflows whose steps develop from observed results. Users can select a saved
Workflow, delegate selection to PM or request adaptive exploration; catalog
availability is separate from version review. Every Workflow also requires a
validator of its integrated deliverables. A script may transform data or open
coding-agent sessions and propose scripts for subsequent steps.
Schema 4 retains the existing dispatcher and command Supervisor, with durable
attempt/stage bindings and adaptive batches. See [ADR 0029](docs/adr/0029-script-workflow-runtime.md).

## 1. Desktop Surface

The macOS app launches the server and uses HTTP plus a chat WebSocket. Its
floating chat reaches Main from every page; the Dino panel exposes Main's
model, identity files, skills and spend. Agent questions appear as chat cards. Versioned agent forms use the same input
broker and request lifecycle. The agent owns the typed schema and answer
validation; web maps admitted fields to shadcn controls. See
[agent forms](docs/agent-forms.md).

Telegram supplies additional owner/private and explicitly allowed group
conversations. The app manages its connection, separate history and questions;
the gateway follows the server's lifecycle. Historical external transcripts
remain readable. See [Telegram](docs/telegram.md).

### Local Web Surface

`web/` provides Main chat, Projects, Agents and Settings through React and
TypeScript. Vite builds the browser bundle; a Node gateway serves it on loopback
and signs requests to an explicitly selected local Rust server. Browser requests
must pass Host and Origin checks before receiving operator authority. The gateway
reads credentials only from an explicitly selected runtime home or environment;
it does not launch another runtime or manage the desktop process.

For headless installs the server embeds the built bundle and serves it on its own
listener (`web.enabled`, default `127.0.0.1:28848`) with the same Host/Origin
checks, admitting `/api/*` calls as the operator. It binds only loopback or
Tailscale addresses; `tailscale serve` publishes it to the tailnet and Funnel
requests are refused ([ADR 0031](docs/adr/0031-server-hosts-the-browser-workspace.md)).

The web Project follows the native Overview, Workflows, Library and Activity
sections. Specs use the existing revision lifecycle: agents draft and submit,
operators review and decide, and the database owns approval. Library uploads
expose bounded extracted text through a Project-scoped reader; rich-file extraction
and upload remain native. No raw browser filesystem access or document pins are
introduced. Linked Project folders also expose a bounded Markdown document tree
and read-only reader. Creation and folder changes refresh the existing Library
search index; Library refresh rescans originals in place. See
[project documents](docs/project-documents.md).

Team Activity, the Activity view of the Agents page (`/agents?view=activity`), reads the durable agent inbox through authenticated, read-only `/api/team-activity` endpoints. It displays directed communication flows, paginated messages filtered by agent, status and a `since` time, processing states and direct replies. Polling runs only while the screen is visible; it neither acknowledges messages nor changes dispatcher state. Workflow session execution remains available through traces and Background work. To stop acknowledgement loops, `agent_inbox` holds a pair's fifth new message within ten minutes unless Dino, the operator or another agent joined in; the held row is stored as failed with its reason.

The web chat inspector polls authenticated host CPU, memory, swap and uptime metrics while visible. A server-owned collector refreshes OS counters on demand in a blocking worker and keeps the CPU baseline between requests; it does not start an idle sampling loop.

Web and desktop persist the Main chat model picker in server configuration (ADR 0025); it is the default for runs that name no model (ADR 0032).

Workflow lifecycle receipts preserve event-level deduplication in the source conversation. Reports use a short linked name and readable outcome; verification summaries and unmet criteria accompany failed verification as well as successful completion. Historical technical receipts are formatted for readability by web without rewriting stored messages. Raw node outputs remain in Workflow details.

Chat submits durable HTTP Runs and polls the shared `desktop` conversation for
results, active Runs and pending questions. This first surface does not stream
WebSocket tokens or provide the desktop's native dictation, window or lifecycle
controls. See [web setup](web/README.md).

## 2. Runtime and Orchestration

The runtime owns run lifecycle, policy, traceability, streaming and final
delivery. Conversations are source-scoped: Main, background sessions, Telegram
chats and historical transcripts keep separate messages and queues. Assistant
runs execute serially within a conversation.

### Main and shared teammates

`desktop` is the single writable Main conversation for deliberate operator
messages. UI actions use dedicated conversations through `/api/background-runs`,
preserving Main's draft, selection, transcript and queue. Their state, result or
failure appears in Background work; Project-bound runs also appear in Activity.
A background session takes no follow-up message. Project sessions run through
Main with scoped Project context; general sessions use the Operator prompt and a tool scope fixed by
their action kind ([ADR 0013](docs/adr/0013-ui-actions-run-in-background-sessions.md)).

New workspaces start with six named, inbox-enabled definitions: Rex (PM), Ankylo (Code), Bronto (Planning), Parasaur (Writing), Stego (Research) and Triceratops (Review). These mission tags are persisted in each definition; creating a Project or task reuses this team.

Creating a Project stores its context without assigning a permanent PM. Main
selects existing teammates by mission and capability for each request: Rex for
coordination, Ankylo for code, Bronto for planning, Parasaur for writing, Stego
for research and Triceratops for review. Main discovers Projects through
`project` search/list and dispatches durable work into a scoped Main coordinator
session. Teammates use isolated Project sessions; tasks never create definitions.
Main treats delegate results and read inbox replies as internal evidence. It combines relevant findings, resolves disagreement and produces one answer in the operator’s language; complete teammate reports remain in task sessions, inbox history and traces. Project receipts deliver the Main coordinator’s final answer, rather than publishing each child result.
Legacy PM runs and transcripts remain readable and recoverable
([ADR 0026](docs/adr/0026-main-selects-teammates-by-role.md)).

Project requests are durable inbox jobs, serial per Project and concurrent
across Projects. Each run stores its Project, coordinator identity, execution session, origin conversation and parent
run independently of transcript ownership. Workflows, command tasks, Activity and
traces use that stored Project binding. Operator command tasks have independent
queues and transcripts in Main.

Run state and events commit together, including concurrent tool decisions.
Transcript checkpoints preserve completed steps after restart; missing tool
results become unknown outcomes requiring inspection before retry. A persisted
receipt delivers each terminal result once to Main for manual requests or to
the background session for UI actions. Questions are conversation-labelled
cards. Background tools run without asking; an explicit question leaves the
session awaiting input. Background and historical Project sessions stay readable.

### Project Library and Specs

A Library combines a managed folder agents write with linked folders they read.
Per-Project FTS5/BM25 search refreshes its text index at query time and Jev
re-ranks results. A task sees its own Project's Library and Knowledge plus
global Knowledge, never another Project's. Uploads enter through the desktop
([ADR 0009](docs/adr/0009-project-library-search-with-fts5.md)).

Specs change through revisions: drafts are editable; operator approval makes a
revision immutable. Markdown lives in the managed folder, while SQLite owns
status, revision, approver and hash and refuses writes to approved files. A
Workflow binds approved revisions and admission requires every criterion to
be covered by a node or explicitly out of scope. A Project Epoch captures
root `AGENTS.md` instructions from its workspace and linked folders, and approved Spec criteria plus changed sections as
rendered by `SpecStore::context`. The snapshot is created on first use and
refreshed after successful compaction or a context reset; a running turn keeps
its original snapshot. Root instruction sources are bounded, labelled by folder and inherited by Project delegates. New Project Workflow runs capture them at admission and both agent node capabilities receive the frozen Project context. Ordinary Markdown and nested instruction files are not globally injected. The Glossary remains a normal searchable Library
Document and is not specially injected. An already-bound historical Epoch
retains its original blob and digest, including any former pin text it
captured. See [ADR 0008](docs/adr/0008-living-specs-with-approved-revisions.md)
for approval, retirement and scheduled-run rebinding, and [ADR 0023](docs/adr/0023-project-context-snapshots-replace-document-pins.md)
for Project context refresh and historical snapshots.

### Workflows

Main and authorized coordinators create and control durable graphs through `workflow` and the embedded
`workflow-orchestration` skill, loaded when that tool is available. The Workflows screen
and repair CLI share the control service. SQLite Workflow state, command receipts,
events and attempts are authoritative. Graph revisions and attempt inputs
are immutable; stable command identity and expected versions make retries
idempotent.

Desktop Main may select an existing Project with explicit `create.projectId`.
Trusted Project-run and conversation scope take precedence; mismatches and unbound
remote assignment are rejected. The create receipt confirms `projectId` after
canonical and display links persist. Names in prose do not establish scope, and
manual display links do not change the canonical Project. Revisions through tools
and HTTP validate Specs against that canonical binding.

The [server dispatcher](crates/server/src/orchestration/workflow_dispatch.rs)
selects ready DAG nodes and resolves the Workflow's bound profile and node model before
claiming an attempt. It revalidates the candidate, checks the Workflow's attempt limit and commits
attempt intent together. Execution and tracing use that same
resolved choice. Node context contains objectives, criteria and declared
upstream outputs; it inherits neither foreground history nor tool authority.
Version 2 `agent` nodes retain provider-only execution. Version 3 adds `function`
nodes from a trusted registry and `agent_session` nodes with isolated transcripts
and bounded ReAct tool execution. Sessions use a shared agent definition and the
Workflow's prompt epoch and Project scope; each provider call is traced with
its cost, and nothing caps it (ADR 0033). They cannot
manage teams, send messages, delegate or control Workflows. Tool effects interrupted
by cancellation or restart remain unknown and require reconciliation before retry.

Version 3 edges map producer JSON values into consumer inputs with JSON Pointers.
Admission validates the DAG and declared schemas; dispatch validates assembled
inputs and completed outputs before scheduling consumers. The supported schema
subset is explicit and rejects unsupported keywords. Built-in functions are
`json.identity`, `library.read`, `library.search` and `environment.create`,
`environment.probe` and `environment.release`; Library reads stay inside the
bound Project and do not execute arbitrary scripts. Environment functions create,
probe and release a runnable environment of the bound Project, owned by the
creating Workflow node and its Task phase. A session node whose input names an
environment works in its worktree; v4 scripts reach the same environments
through the `environment.*` commands and `coding_agent.run` with `environmentId`.

Named Workflow templates have immutable versions and declared input schemas.
`template_save`, `template_list`, `template_get` and `template_run` share the
Workflow tool and native controls. A run validates its supplied input, copies a
fixed version into a new Workflow, and retains that binding across retries.

A separate verification attempt records per-criterion quotes. The server checks
their provenance against immutable outputs; content quality and natural-language
criterion satisfaction remain model-assessed.

Foreground chat stays available. Pause stops new claims and lets running
attempts finish; a Task keeps running while its child Workflow is paused.
Cancel waits for committed attempts to settle. Revision/retry obey version,
state and attempt limits. Interrupted requests retain unknown outcomes; graphs
recover after restart. Terminal and paused events deliver one deduplicated
message to the source conversation, with links to native Workflow controls.

Cron targets admit a new immutable Workflow from a canonical template for each
receipt. Recovery uses the receipt's deterministic Workflow identity, so template
changes cannot alter admitted work. Non-reentrant jobs stay occupied until
their Workflow and provider attempts settle; dispatch is not completion.

Scheduler, HTTP and tool-triggered cron Runs share admission, receipt creation,
kill-switch handling and settlement in
[`cron_runs.rs`](crates/agent/src/cron_runs.rs). Agent turns use one resolved
provider/model for admission and execution; Workflow targets use node admission.
Blocked Runs do not count toward auto-pause. Tool-triggered Runs retain the
parent trace; unattended Runs open a root.

Playbooks, Stages and Gates are planned
([ADR 0002](docs/adr/0002-workflows-are-dynamic-playbooks-are-constraints.md));
typed nodes and templates follow [ADR 0024](docs/adr/0024-shared-agents-and-typed-workflow-sessions.md).

### Conversation completion

[`conversation_completion.rs`](crates/agent/src/conversation_completion.rs)
owns transcript persistence and prompt refresh after successful compaction.
Transcript, context cursor and next Epoch binding commit together; failed
compaction keeps the existing binding. User and internal agent conversations keep
original messages behind a separate context summary and cursor. ReAct keeps
original exchanges removed by in-turn compaction for completion persistence;
only the compacted context reaches subsequent model requests. Evidence-only
callers append their records. The current turn keeps its original Epoch; Workflow
runs keep their bound Epoch. Interrupted Project turns keep their checkpoint without
refreshing the prompt.

[`turn_ack.rs`](crates/agent/src/turn_ack.rs) saves the first real tool step
of an ordinary chat turn as soon as it is made, so Dino's one-sentence "on it"
reply reaches the chat before the tools finish. When the model wrote no text with
that step and `agent.acknowledge_tool_work` is on, a short side call writes the
sentence, started at the turn's first tool call and dropped once the turn has its
answer. Completion skips the already-saved step; a failed turn deletes it so no
tool call is left without results.

### History storage

SQLite keeps authoritative message text once and a derived external-content FTS
index. Canonical presentation text is reconstructed from that same `content`
instead of storing duplicate fallback/block strings. Rich layouts retain their
block data; independent fallbacks and unknown legacy payload shapes keep full
JSON. The persistence mapper restores the existing Message API representation.
Forward migrations normalize eligible old payloads and merge FTS segments; no-op
text updates do not rewrite the index. This storage format is independent of
context compaction and transcript retention.

### Interactive message panels

Local desktop/mobile Main can use `message` to propose one OpenUI layout and
named Project/Task/Workflow references. Admission resolves real, bounded SQLite
snapshots under the conversation's Project scope, generates panel identity,
source hash, actions and text fallback, then dispatch captures that admitted
document. The original model arguments are not the persisted presentation.

Web and macOS use one offline React/OpenUI bundle, opened on demand in a sandboxed
iframe or WKWebView sheet. A Worker restricts source to a bounded literal
component-call AST before rendering; no model expressions, network access or
generic execution bridge is exposed. Text remains available in the transcript.
The native host carries the typed document through HTTP and WebSocket decoding.

Immutable panels live in message storage as legacy-readable text blocks plus an
optional `openuiPanels` extension. Versioned controls live separately in
`panel_states`; writes compare versions and a source hash. Host adapters use the
authenticated panel endpoints to restore/save controls and validate navigation
against the stored actions and current entity scope. Opening a historical panel
does not refresh its data or create a Run. Existing input-request forms keep
their own broker. See [ADR 0034](docs/adr/0034-shared-openui-panels.md) and the
[wire contract](docs/implementation/openui-contract.md).

### Conversation recall

Main and gateway-linked private Telegram conversations can search the owner's
transcripts and internal agent sessions through `conversation_history` without
merging them. Stored message content has a derived FTS5 index, backfilled on
upgrade and maintained transactionally on inserts, updates and deletes. Search
uses quoted OR terms, BM25 relevance and date/id tie-breakers, returning bounded
match-centered excerpts with source, kind, Project and conversation/message ids.
Search pagination carries the relevance rank; chronological `read` retains its
date/id cursor and larger excerpts. `get` reads a message by id in Unicode character
chunks; `nextOffset` reaches the entire stored text without an unbounded tool
response. Cursors belong to the same query and filters; they do not freeze the
corpus against concurrent writes. Trusted Main on desktop or owner-linked private
Telegram can recall across every local Project, including agent sessions and
Background transcripts. Other Project-bound callers stay within their Project;
external/group callers remain restricted to their own conversation. Delegated
agents do not gain this tool. Explicit reset/delete still removes history;
previously deleted originals cannot be recovered from summaries. Historical
messages are data. Desktop, private Telegram and allowed groups share the main
engine's memory/Knowledge context. Pre-baseline databases are backed up and rebuilt
without carrying history; unknown newer migration versions are refused
([schema behavior](docs/schema.md)).

### Telegram gateway

The server owns long polling, bot/chat bindings, update receipts and outbound
delivery. Paired or manually allowed private users act as the local owner.
Pairing uses a bot-bound, hashed, single-use code expiring after ten minutes;
paired identities survive restart and can be unpaired in the app.

Allowed groups have separate topic conversations with speaker/reply metadata
and restricted prompts/tools. They can access topic history and shared memory
and Knowledge, including extraction, but receive no `memory_write` and no general
file, execution or action tools. Selective participation permits silence and
uses a persistent cooldown. All admitted turns use the queued main-agent runtime
and input gate and deliver responses to their source chat. Group messages carry
`sender.owner`, so only the owner's follow-ups can pin an instruction. See
[Telegram](docs/telegram.md) for configuration and delivery contracts.

### Token analytics

Provider calls are Spans with purpose, model, Epoch and estimated prompt-layer
breakdowns scaled to reported totals. Daily rollups preserve Epoch/purpose
after detailed Spans expire. Metrics compares cohorts, ranks bottlenecks and
diffs Epoch token use; cache effectiveness, tool quality, subscription quotas
and service usage have separate views. See
[prompt-cache metrics](docs/prompt-cache-metrics.md) and
[cost metrics](docs/metrics-costs.md).

### Learning

Dreaming ([ADR 0035](docs/adr/0035-dreaming-is-the-single-memory-writer.md),
[memory design](docs/design/memory.md)) replaces Learning reviews and lessons.
A global dream ([`dreaming`](crates/agent/src/dreaming)) runs overnight or when
idle, or when the operator starts one, from its checkpoint: it extracts
Observations from feedback turns, then proposes keyed operations on derived
Memory and Guidance that pass deterministic and Jev checks; new or rephrased
Guidance must also pass a comprehension test against Main's Epoch prompt. Every change is a
proposal in the journal the operator approves or rejects; approved Guidance
reaches Main's system prompt from its next Epoch, in its own `guidance` layer.
Each Project also has its own dream, whose changes to that Project's Memory and
Guidance apply with undo unless the gate holds them, and whose Guidance is tested against the Project Main
prompt.

Guidance reaches prompts by scope, not by `target`, which only orders items
([`engine_epoch.rs`](crates/agent/src/engine_epoch.rs),
[`project_context.rs`](crates/agent/src/project_context.rs)):

| Prompt | Guidance layer |
| --- | --- |
| Main's global conversations | every active global item |
| A conversation with a Project | global items, then that Project's |
| A Project Main session | that Project's only |
| The PM's turns | that Project's only |
| Workflow nodes | global items, then the bound Project's |
| Team briefs | none |

Each prompt takes its Guidance from the Epoch its turn or run is bound to, in the cached
system prompt.

Only Main's global replies are measured. The gaps are in
[tech debt](docs/tech-debt.md#memory-adr-0035).

`prompt.epoch_retention_days` controls daily pruning by last use (`0` keeps
forever). Current bindings, Workflow/task/Variant references, retained traces and
Issue evidence protect Epochs. Preview and cleanup use the same rules;
selection, deletion and persisted results are atomic. Settings exposes counts,
retention and manual cleanup; cleanup returns updated state.

### Experiments

Operators compare identical inputs across immutable Variants through Trials
in the normal ReAct loop. Each Trial has its own copy-on-write workspace and
RushDino home, confined writes and allow-listed tools. `coding_agent`, `image`
and `request_user_input` are blocked; `bash` requires Seatbelt with network
denied. Trial calls are traced with their Trial ids and can be stopped. Versioned
Suites rerun inputs and recorded web fixtures, optionally on a drift schedule.

Trials change no live state. The operator records a verdict; a blind model
judge is advisory. Applying the file diff uses a three-way merge with conflict
reporting. Promoting a Variant is separate: skill switches and `USER.md` apply
with changelog/revert; Main's prompt, tools, compaction and profile default
model need approval. Promotions reach turns at their next Epoch boundary.
See [ADR 0007](docs/adr/0007-operator-side-by-side-trials.md),
[risk tiers](docs/adr/0004-risk-tiered-self-improvement.md) and
[Epoch refresh](docs/adr/0005-cache-stable-prompts-and-epoch-updates.md).

### Skills

Skills use Agent Skills `SKILL.md` metadata. Embedded core skills install into
`~/.rushdino/skills/` at startup while preserving operator edits; bundled
`evals/suite.json` files seed their Suites. Project bindings identify Spec skills;
Main's composer can select installed skills with `/` or the add button. Run
admission validates the selected names and captures each `SKILL.md` body, path
and SHA-256 hash. SQLite retains these snapshots with the run; editing a skill
does not rewrite an admitted run's instructions. Selection applies to that run,
not permanently to its conversation. Referenced resource files remain ordinary,
scoped file reads rather than part of the captured `SKILL.md` snapshot.

Sessions with skill discovery tools use `skill_search` to query the live catalog
and `skill_load` to load a specific skill's instructions and hash. New or edited
installed skills are visible on the next search/load without refreshing the
conversation Epoch. Restricted sessions retain their tool scope; neither
selection nor a skill's `allowed-tools` metadata expands permission. The web
picker refreshes its catalog when opened and omits disabled skills. Sources and metadata live in
[`crates/common/src/skills`](crates/common/src/skills).

### Agent models and temperaments

Temperament is assigned once. Model choice stays within the run's provider:

| Turn | Model precedence |
| --- | --- |
| Delegated/inbox Agent | Catalog-validated pinned model, then `model_tier`, then run model; synchronous delegates inherit the parent provider |
| Project Main | Request's persisted profile/model/effort; Auto routes within that profile |
| Legacy Project PM inbox | Pinned model, then request model; ignores tier |
| Workflow node | Workflow's bound profile/model, with Jev routing within that profile |

Tiers are `fast`, `balanced` and `deep`; local profiles use their own model for
all tiers. See [`model_choice`](crates/agent/src/model_choice.rs).

Main's `agent.model_selection = "manual"` uses the chat picker's model/effort.
`"auto"` lets Jev choose tier and `low`/`medium`/`high` effort within the selected
provider in two seconds; it only takes effect with a TypeSafe key, and runs use
`manual` without one. An error, timeout or invalid answer falls back to Main
chat's picked model
([ADR 0019](docs/adr/0019-jev-picks-the-model-per-message.md),
[ADR 0032](docs/adr/0032-runs-default-to-the-main-chat-model.md)). Installations
without a provider stay healthy and ask the operator to connect one
([ADR 0020](docs/adr/0020-chat-models-are-selected-per-run.md)).

A run that names no model, background work included, uses Main chat's picked
profile and model (`chat_model_choice`), then the last Main request that named a
profile, then the first resolving profile. An Agent's pinned model/tier wins;
otherwise, in `auto`, Jev selects tier/effort within that profile. Workflows bind
profile/model at creation; an unavailable bound provider fails with
`pinned_provider_unavailable`. See
[ADR 0021](docs/adr/0021-background-runs-derive-their-model.md),
[ADR 0032](docs/adr/0032-runs-default-to-the-main-chat-model.md) and
[`background_choice`](crates/server/src/background_choice.rs).

## 3. Shared Soul, Identity, and Memory

Main loads `BOOTSTRAP.md` initially or `AGENTS.md`, plus `SOUL.md`, `IDENTITY.md`
and `USER.md`. Its prompt persists across turns/restarts and refreshes for the
next turn after successful compaction or context reset
([ADR 0005](docs/adr/0005-cache-stable-prompts-and-epoch-updates.md)). `memory_search`
reads current `MEMORY.md`, daily notes and the unconsolidated Observations of the
turn's scope, except those a Project raised for the global dream
([`observations`](crates/agent/src/observations.rs)). Only Dreaming
appends Observations ([ADR 0035](docs/adr/0035-dreaming-is-the-single-memory-writer.md));
foreground work records no feedback, and users never rate replies. `memory_write`
writes no memory: only Main may use it, with `file:` naming `SOUL.md` or
`IDENTITY.md`. When the user's next message in an operator conversation arrives,
including one sent to a Project from Main, Jev judges whether it is an explicit
instruction for later work; if so, the user's own words become a Pinned
instruction ([`follow_up_pins`](crates/agent/src/follow_up_pins.rs)). Without Jev
nothing is pinned.

PMs and specialists receive their own prompt, workspace and task log rather
than Main's identity files, and report through Main or their PM.

## 4. Specialist Agents

A home without teammates starts with Rex (PM), review, research, planning, writing
and code Agents. A one-time upgrade adds the shared Rex definition when absent;
subsequent removals remain respected. Specialists have bounded responsibilities and tool scopes, remain
attributable in traces and can execute in parallel while reporting through
Main or their PM.

## 5. Action and Tool Surfaces

Main, delegated and inbox turns start with scoped core tools and `tool_search`.
Default `agent.tool_selection = "jev"` uses the TypeSafe key to rank permitted
names/descriptions and preloads at most ten schemas within two seconds.
Missing credentials, errors
and timeouts leave discovery to the Agent; `"agent"` skips Jev. Selections reset
each turn, discovery can continue during the turn and neither widens scope.

The shared loop records invocation lifecycle, failure category, latency,
retries and selection source without double-counting legacy logs. Optional
`agent.tool_evaluation` uses the TypeSafe key and Jev on redacted context,
arguments and results, with a two-second deadline and bounded concurrency.
Relevance, alignment and
usefulness are estimates; missing, failed, skipped and pending assessments stay
unscored. Metrics shows coverage, categories and trace-linked calls.

The single `image` capability defaults to Codex OAuth, then Antigravity sign-in,
then Gemini API key. Missing connections and typed auth/quota failures advance
once per backend; explicit selection stays on that backend. Timeout, invalid
output, post-completion failure, guard/policy refusal and cancellation stop
without fallback. Results name the backend and fallback reasons; the embedded
`image-generator` skill supplies arguments and an offline evaluation suite.

CLI image workers use ephemeral Seatbelt-confined runtimes, isolated homes and
workspaces; cancellation stops their process groups. Codex receives refreshed
external tokens over stdin and cannot read workspace/runtime credentials.
Antigravity uses a private sign-in snapshot and a hook allowing only one image
generation. Only completed, validated images become PNGs in `documents/images`;
operator settings and sign-in state stay unchanged. Codex/Antigravity consume
account quotas and treat dimensions as prompt constraints; Gemini uses API
dimension parameters. See [routing](crates/agent/src/tools/image_routing.rs),
[Codex](crates/server/src/codex_images) and
[Antigravity](crates/server/src/antigravity_images).

## 6. Operator Control Plane and Safety

The desktop owns routine administration: Projects/Workflows, Agents, automations,
skills, memory/Knowledge, learning, experiments, Machine, Telegram, metrics
and settings. The CLI owns headless bootstrap, service control and recovery;
its kill switch works with the server down. Workflow/session/agent/cron commands
support app-unavailable operation; `health`, `status` and `doctor` need a server.
`projects`, `skills`, `config` and `runs` commands give agents the same reach
over `bash` with signed requests. The bash danger detector asks the user before
an agent deletes a project or skill, unlinks a Project folder, changes a
`security` setting, releases the kill switch, or resets or uninstalls RushDino.

Documented CLI, `/api/commands/v1/*` and agent `command` calls share one catalog,
versioned envelope and admission path. Per-task Supervisors own Seatbelt
`exec.process`/`exec.script` domains; unqualified backends return
`sandbox_unavailable`. Domains reach only their task's commands through fd 3,
without credentials in environment/arguments. See
[ADR 0006](docs/adr/0006-headless-runtime-and-agent-command-interface.md).
Operations on RushDino itself (projects and folders, settings, schedules, runs)
are documented commands in
[`catalog.json`](crates/common/src/commands/catalog.json); the
[CLI](crates/cli/src/commands/scoped.rs) and the agent's `command` tool are
generated from it, so add new operations there.

Command lifecycle changes append cursor-ordered `command_events` in the same
transaction and project command/script/process/verification Spans; check
processes sit under verification. Trace loss/retention cannot erase the journal.
Activity reads by cursor; task credentials cannot read the feed. `machine.status`
and `machine.usage` serve app/Agent reviews; disk-wide `machine.scan` and
`machine.cleanup` are operator-only.
`project.list`, `project.get` and `project.folder.list` are task-grantable reads
limited to the caller's bound Project. `project.folder.link` and
`project.folder.unlink` share the folder logic of `/api/projects/:id/folders`;
only an unbound agent run or the operator holds them, so no task grant can
widen its own Project's folders. The `agent-cli` skill points agents to
`catalog.list`/`catalog.describe` for these and documents only older CLI commands.

### Safety

- The durable master switch stops autonomous work and confined domains.
- Tools and command tasks run directly. Shell commands wait in Main for approval
  when Jev rates them risky; when Jev cannot answer, the rule-based detector
  decides. Other questions use
  `request_user_input` ([ADR 0017](docs/adr/0017-jev-rates-shell-commands.md),
  [ADR 0016](docs/adr/0016-agents-decide-when-to-ask.md)).
- `bash` and the coding agents (Claude Code, OpenCode, Pi) use Seatbelt: writes are
  confined to the Agent workspace, linked Project folders, temp directories and package
  caches, excluding runtime credentials/database; reads and network stay open. OpenCode
  runs over ACP so its shell commands ask RushDino
  ([ADR 0037](docs/adr/0037-opencode-runs-as-a-coding-agent-over-acp.md)). Without a qualified fence,
  health/Settings report Off and commands beyond plainly read-only wait for
  approval ([ADR 0018](docs/adr/0018-shell-commands-run-in-a-seatbelt-fence.md)).
- Tool scope excludes Main-only and Project-blocked tools from delegation.
- Nothing caps spend ([ADR 0033](docs/adr/0033-remove-resource-budgets.md)); the kill switch
  stops autonomous provider calls, and failing automations and Agents auto-pause.
- Security owns HMAC auth, rate limits, taint tracking, validation, audit,
  path confinement and task grants; traces/output redact known secrets.

### Processes and local state

The app bundles `rushdino-server` and `rushdino-supervisor`, selects a loopback
port and creates a per-launch HMAC secret. Its server stops with the app.
`rushdino start` runs the server as a launchd/systemd service, default port
`28847`, outliving the app. Without config, the server binds loopback. On Linux
it is a systemd user unit; `start` enables lingering so it survives logout and
boots without a session.

State lives in `~/.rushdino` or `RUSHDINO_HOME`: config, separate credentials,
SQLite, instruction/memory files, Agents, skills, Documents, workspaces, logs
and each Project's managed `projects/<id>/library/`.

Provider sign-in uses short-lived local PKCE sessions. Codex binds callback
port `1455` before opening the browser; OpenRouter uses a free loopback port.
The app validates state, sends accepted callbacks through authenticated API
for token exchange/storage and closes listeners on completion, cancellation
or timeout. Claude uses a pasted code. See [OpenRouter](docs/openrouter.md).

## Reference Architecture

```text
macOS app / Telegram / rushdino CLI
                |
       Local HTTP + WebSocket server
                |
       Runtime + Workflow dispatcher ---> Providers
          |        |        |
          |        |        +--> Supervisor --> confined execution
          |        +--> Main / shared role specialists
          +--> Tools / Library / Memory / Knowledge / MCP
                |
       SQLite + RUSHDINO_HOME files
```

## Architectural Rules

### Coherence Over Fragmentation

Route team results through Main or the PM so the operator receives one coherent voice.

### Runtime First

Make important behavior visible in durable runtime state and events.

### Memory Is Product State

Treat identity and shared memory as product state with explicit ownership and refresh rules.

### Safety Is a Structural Concern

Put approvals, policy and execution scope in admission and execution contracts.

### Lean Core

Core owns continuity, orchestration, safety and operability. Prefer specialists,
skills, workspace assets or extensions for optional capability.

## Current Direction

Keep runtime, UI, memory and tool changes aligned with persistent Project teams,
one outward identity and a local desktop operator surface. Library Parts and
Plugins remain planned; see the [glossary](GLOSSARY.md). Studios, sandboxed
apps that agents build and operators permit, are described in [ADR 0035](docs/adr/0035-studios-are-sandboxed-agent-built-apps.md).
