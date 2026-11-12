# Operator surfaces and generated UI

The operator reaches RushDino through one browser workspace that the server
itself hosts, reachable remotely only over Tailscale. Inside a conversation,
agents present replies with inline components written in the reply itself;
historical snapshots of live Projects, Tasks and Workflows stay in
server-owned OpenUI panels. Neither may run model-written code. Work that needs
real code gets a Studio: a sandboxed app that agents build and the operator
permits, behind its own origin, CSP and bridge.

## Routine feedback stays inline (ADR 0089)

Routine errors, connection updates and contextual guidance remain within the
section or form that owns them, with their specific message and recovery actions.
They use an inline Alert appearance or unframed text instead of another card.
Approval boundaries, floating toasts and full-page empty states retain the
surfaces required by their interaction. The shared Alert still defaults to its
boxed appearance; inline feedback is an explicit supported variant.

Why: nested notification frames looked like additional inputs and competed with
the content being edited. The web design system records the same rule.

## Main chat returns one final answer (ADR 0082)

Main chat offers no `message` presentation tool. It shows the final answer once,
while tool activity remains available in the trace. Intermediate model prose and
generated acknowledgements are not shown. Existing rich messages remain readable;
new Main-chat replies cannot create OpenUI panels through the old tool. Other
conversation surfaces retain their own tool and delivery policies.

Why: the operator wants one final response instead of multiple progress messages.

## GPT model choices (ADR 0080; superseded by ADR 0081)

Chat and Settings no longer offer model selection. Provider connections remain
available in Settings. Historical model metadata and pinned execution records
remain intact; Experiments retain their explicit model comparisons.

## Learning review and comparison (ADR 0070)

- Learning shows Dreamer changes and skill proposals by global or Project scope, plus a workspace-wide list and navigation count of pending skill reviews. A review link opens the proposal in its scope; a missing proposal is explained.
- Skill review shows the diff, evidence and unevaluated status. Acknowledging or dismissing records review only and does not apply the skill; a changed base is reported as a conflict.
- Experiment results distinguish mixed Epochs and expose each cohort separately. Trial completion describes execution, not output quality.

Why: operators need to inspect proposed changes in context without mistaking review for application or pooled trials for comparable results.

## Browser dictation (ADR 0072)

- The web chat composer uses the server's dictation service through the authenticated browser session. It retains the draft and inserts transcription at the selection; stopping finalizes the current phrase before the message can be sent.
- While recording, the composer’s bottom toolbar shows a waveform from the active microphone stream; metering never plays audio or opens a second microphone.
- A failed dictation session releases the microphone, retains the draft, and presents the service’s actionable error as a dismissible inline message inside the composer so the operator can retry.
- The development gateway forwards only the dictation WebSocket after the same browser origin and session checks as the API. The service remains available when its macOS, Codex CLI and connected OpenAI requirements are met.

Why: an operator can dictate into the same draft they review and send, without exposing backend credentials to browser code.

## Workflow commands (ADR 0073)

- `rushdino workflow create|update` manages Workflow definitions, and `workflow list` lists them. Operator approval remains required before a Task can use a version. The former `workflow reusable` and `workflow catalog` aliases are removed.
- `workflow get` reads a definition; `workflow run` inspects and controls execution records by run ID. Earlier run-control commands remain compatible.

Why: creating and listing a Workflow must address the definition a Task can use; a run is the history of carrying out work, not another kind of Workflow.

## One Workflow workspace (ADR 0074)

- The web Workflow page shows saved, fixed definitions (ADR 0084) as a card grid: name, purpose, step count, completion-check count, version, a badge when a definition is a draft or disabled, and an Edit button that opens the editor directly. Opening a card shows the definition at `/workflows/library/:id`: a canvas of its saved steps, each step's instructions, data and checks, the Workflow's Done-when checks and the Tasks that use it (pinned to it, or whose latest phase runs it after the Coordinator chose it), before any run. A Task phase that runs a saved Workflow links its name to this page; Task-local adaptive phases have no definition to open. An enabled, approved Workflow can be selected directly for a new Task. Recent Tasks live in Inbox; execution records stay discoverable from a Project's Executions and the run inspector, their existing links work, and the former definitions page redirects to this workspace.
- The web Task page follows the macOS Task pane: a header with the Project, the running phase or settled state, elapsed time, request, coordinator line and Done when, then one rail of Preparation and each phase. A phase shows its Workflow, Fixed or Adaptive, state and time, and folds open to its steps; a step folds open to its instructions, output, error, checks and script executions, and a failed step opens itself. The Inbox List view shows the Task list (title, age, one mark per phase and the phase or state) beside the selected Task, kept in `?task=`; search, the Project filter and New task sit at the top of the list column, as in the macOS pane; on phones a row opens the Task page instead.
- A definition's approval and a run's execution history keep their separate identities and lifecycles; bringing them together does not approve a version or alter existing runs.

Why: operators need one place to find Workflows and their execution history without losing approval or recovery guarantees.

## The server hosts the browser workspace (ADR 0031)

- One binary. The server embeds the built web app and serves it on its own
  listener when the web workspace is enabled. It is off by default; init asks,
  or a flag decides.
- That listener is the gateway and applies the same checks: an allowed `Host`,
  a matching `Origin`, same-origin fetch metadata, and a same-origin `Origin`
  for writes. An API request also needs an explicit browser session credential,
  which only a one-time launch link from `rushdino open` starts (ADR 0063); a
  request carrying a caller token is refused. Admitted API requests run as the
  operator. The API listener always requires HMAC.
- Tailscale is the only remote way in. Enabling the workspace requires a running
  Tailscale with a MagicDNS name and publishes through Tailscale Serve. The
  listener binds only loopback or Tailscale addresses, and Funnel requests are
  refused so the workspace is never public. Tailnet ACLs decide who reaches it;
  a browser there still needs a launch link (`rushdino open --tailnet --print`).
- All tailnet traffic arrives on loopback and shares one rate-limit bucket.
- The Bun gateway stays for frontend development and a desktop-launched backend,
  with the same launch link and signed, restart-persistent sessions (ADR 0063).
- Local development reuses `~/.rushdino` by default, including config, provider
  credentials and database, so starting dev preserves the operator's setup.
  An explicit `RUSHDINO_HOME` selects a different home; tests use isolated homes.
- Workspace navigation uses browser history paths such as `/chat` and
  `/settings?section=providers`. Legacy hash links are upgraded before the router
  starts. Both web hosts serve the app shell for workspace paths on direct entry
  and refresh, while missing assets and API routes retain their own responses. Each browser must open its own one-time launch link for a session.
- The web design system is built on the installed shadcn Base Nova components.
  Appearance belongs in component variants, with theme values in the shared
  tokens; screens own layout. `@shadcn/lint` enforces theme colors and component
  contracts across all screens, with a zero-warning lint gate. Web interface icons
  use Lucide React; provider logos and mascot artwork retain their own assets. Component source
  owns its variants; fixed mascot artwork keeps its literal palette. Icon controls
  use a 16 px default glyph and 12 px for dense details, independent of hit-area
  size and root typography; standalone icon sizes are 20, 24 and 32 px.
  Tokens
  live in `web/src/styles/tokens.css` and reach Tailwind utilities through
  `theme.css`; charts draw from the shared `--chart-1..8` series. App-wide
  shell, prose and layout styles sit in `web/src/styles/`; a feature's own
  stylesheet sits beside its component and is imported there.
- Lint enforces the tokens on both sides. In TSX, `@shadcn/lint` rejects raw
  colours, arbitrary values other than layout, unknown classes and
  inline styles other than measured geometry; Tailwind's text and radius
  scales are reset to the DESIGN.md roles, and the allowed class list is read
  from the app's own stylesheets. A colour that is data passes through a CSS
  custom property (`--swatch`, `--heat`). In CSS, Stylelint allows only
  `--type-*` sizes, `--corner-*` radii, `--motion-*` durations, weights
  400–600, token colours, zero-blur rings or `--elevation-float` shadows, and
  padding, margin and gaps on the 4-pt grid; raw values live only in
  `tokens.css`. The root is 16 px, so Tailwind's spacing unit is 4 px.

- Home has a collapsible left sidebar with Main chat and saved Telegram
  conversations. Once chats exist, the sidebar lists each one directly, without
  a second generic Conversations row. Private chats use the paired account name
  when available and never display a raw chat ID as their title. Opening Telegram
  selects its most recently active conversation;
  a paired account without messages waits for its first conversation and opens it
  when polling discovers it. Bot connectivity and account pairing are separate:
  a connected bot alone does not authorize a Telegram account or create history.
  Telegram histories remain separate read-only views; messages and answers stay
  in Telegram. The transcript shares Main’s user bubbles, answer layout, timestamps
  and copy controls, with date markers and the same scroll owner. Telegram remains
  read-only on web; interactive reply widgets are not rendered there. Tool-call
  preambles stay in the diagnostic trace instead of appearing as extra Telegram
  replies. A collapsible right panel shows that Telegram conversation's Context window and recent assistant-run traces, including a live trace while working. On narrow screens it opens as a sheet with a fixed close action. The panel never reads Main's run list. Legacy messages
  may be in Main, according to the version that
  recorded them; connection setup does not import Telegram's remote history.
- Settings → Channels owns channel configuration, bot credentials, account pairing
  and channel metrics. System-wide auto compaction controls belong in Settings → General: enabled state, inactivity in minutes and context threshold as a percentage, with validated values and an explicit Save action. The Telegram activity view reads the existing metrics API
  with a selectable 24-hour, seven-day or 30-day local-time window. Credentials
  stay in secret storage; saved tokens can be reused without replacing them.
  Pending pairing remains visible after refresh and offers a fresh link when the
  page no longer holds its short-lived link. Completed pairing is read from saved
  account state, independently of a page's previous mutation. Home links to these
  settings when pairing is incomplete; it never presents a connection form.
  Telegram metrics preserve the API's connection details, recorded timelines,
  delivery and attention states, response stages, model usage and per-conversation
  breakdowns. A conversation filter scopes activity; connection history remains
  channel-wide. First/last successful connection dates and the latest 100 saved
  transitions are available independently of the selected activity window.
  Old Main messages are not relabelled from their wording or timing alone:
  a Telegram chat and turn provenance are required before moving transcripts or
  attributing usage. A historical connection is not evidence of a chat exchange.
- Telegram uses the typing indicator while an ordinary request runs, without
  adding a reaction to each message. A thumbs-up is reserved for an accepted
  answer to a pending input request; failures and completion still use their
  existing messages. Feedback remains best effort and never blocks delivery.
- Settings keeps one centered, scrollable column and the existing navigation.
  Grouped rows use the shared Card surface with a flush variant; each group
  owns one inset so nested forms do not accumulate padding. Identity descriptions
  explain the files without exposing their contents in the overview. Provider
  rows separate the name, status and catalog details. TypeSafe credentials live in
  Providers under Decision, alongside AI connections, with the same connection
  indicator and explicit test action. A saved key alone is unverified; editing
  it clears the previous check. Key entry lives in the provider's edit dialog.
  TypeSafe uses its official brand mark, identifies Jev, and links to the official
  API-key quick start from both the provider row and key dialog.
  Neutral states and catalog
  counts use quiet text. Connection tests show a spinner beside the provider name;
  fresh success briefly shows Connected before settling to a circular check.
  The standard Lucide CircleCheck stays anchored while the acknowledgement
  surface recedes; both strokes remain 2 CSS pixels, independent of the icon
  viewBox. The settled indicator occupies only its icon footprint.
  Restored success stays compact, failures retain a semantic badge, and reduced
  motion skips the shrinking transition.
  Usage names its quota window separately from the subscription plan, with the plan inline in the heading. Codex’s seven-day window is labelled “Weekly usage” in both Settings and the rail tooltip. Actions wrap
  below the name on narrow screens, and usage stays attached to its provider.
- Metrics uses the Settings heading and shared icon scale. Empty periods keep
  numeric summaries but omit empty sparklines and repeated empty state groups.
  Independently recorded activity stays visible when another ledger is empty;
  missing cache measurements display unavailable rather than a zero hit rate.
  Secondary summaries separate values from supporting text; conversation counts
  explicitly mean newly created conversations, and tool error rates appear only
  when there are tool calls in the selected range.
- The desktop rail shows only subscription providers with a successful recorded
  connection check, using the same connection state as Settings. Unchecked or
  failed providers are hidden; connection checks are read without probing the provider.
  Connected provider logos appear inside quota rings
  above Settings. Rings show the lowest remaining percentage across quota windows;
  below 15% both the rail ring and Settings Providers quota bar use danger red.
  The ring keeps a red track at zero remaining.
  Tooltips give each quota window one row with right-aligned remaining percentage
  and a secondary reset countdown, without repeating the aggregate percentage.
  The rail and Settings Providers share the same reset countdown component.
  The countdown refreshes while visible; its title preserves the exact timestamp.
  Unknown quotas stay neutral and stale measurements are identified. The rail shares the Providers query cache
  and refreshes usage once per minute; clicking opens Providers.
- Context breakdown follows the actual provider/model recorded on the request
  trace, including older turns whose usage ledger recorded the configured default.
  It still selects only the latest successful primary call, excluding side calls
  and delegated work. “View context” opens grouped text captured from that call's
  application-side request before provider formatting, not reconstructed history.
  Snapshots are redacted before persistence, capped at 256 KiB of text with explicit
  truncation markers, omit media, and are fetched only on demand through an
  operator-only endpoint. They are deleted with their owning trace span. Historical
  calls without snapshots show only their labelled saved excerpt. The reader renders
  prompt Markdown, separates recorded message roles and tool definitions, and folds
  parameter schemas. A Raw view preserves the saved text for inspection.
  Context actions share a footer without a divider: inspect the recorded request or compact
  older session history when the latest context usage exceeds 75%. The button shows
  pending and compacted states; unchanged and failure are reported inline;
  usage remains the last recorded measurement until the next message.
- The macOS composer shows a chip when the bound prompt snapshot differs from the
  current files (`pendingChanges`) and applies it through
  `POST /api/conversations/:id/refresh-prompt`, which rebinds the Epoch without
  clearing stored messages. Compaction and context reset remain alternate boundaries.
  The indicator refreshes while idle and after identity or preference saves. Apply
  results and errors belong to the conversation selection that initiated them;
  changing conversations cannot publish an earlier selection's result into the new one.
- The Context panel reports prompt caching as cache-read tokens divided by all
  input tokens across the latest turn, independently of context-window occupancy.
  Missing or inconsistent usage is unavailable, not a zero-percent cache hit.
  When collapsed, Context shows a compact occupancy bar in its header using the
  same latest-call measurement and window limit as the expanded panel; missing
  measurements remain unavailable rather than appearing empty. Missing allocation
  or provenance details do not add diagnostic notices to the Context panel.
- Chat trace icons and labels describe the recorded tool and explicit action,
  including historical tools. Creation, updates and deletion remain distinct;
  failed or cancelled calls never receive success labels, even in grouped rows.
  Unknown actions stay neutral. Shell commands retain their terminal identity
  and command detail; connector calls use a connection icon, not a teammate.
  Live steps remain above the first answer even when it is persisted before the
  run finishes; they never trail the answer during that handoff.
  The inline divider belongs to the Working/Worked header and stays above the
  steps in both expanded and collapsed states.
  Successful answer-only turns omit the inline work summary and its divider.
  Tool calls and delegation retain their steps; active, failed and cancelled
  runs remain visible. The diagnostic trace still exposes model calls.
  A subtle divider separates inline steps from the answer in both expanded
  and collapsed states.
- Chat's welcome screen, transcript and composer share the same horizontal
  centre in the space outside the desktop runtime panel. Closing the panel
  returns that space to Chat; the mobile overlay reserves no conversation width.
- Chat motion follows actual state changes: persistent accordion chevrons and
  panel tracks explain expansion, meters interpolate through transforms, and
  changed status labels and send/stop icons settle in place. Transitions last
  160–200 ms and respect reduced motion. Transcript streaming and scroll anchoring
  remain owned by MessageScroller; polling does not replay whole panels.
- Sending a chat message moves the draft into the transcript immediately.
  The outgoing bubble remains until the conversation contains its persisted
  counterpart, not merely until Run admission succeeds. Failed sends retain
  their text, selected skills and retry affordance across navigation and reload,
  independently of a newer draft. Only ledger persistence or explicit dismissal
  clears that recovery record; dismissal unlocks the newer draft without sending
  it. An uncertain response requires explicit confirmation before resending;
  polling must not duplicate the outgoing bubble.
- The skill picker treats the composer textarea as its input: moving focus or
  clicking back into it keeps suggestions open. Escape and interactions outside
  the input and popup dismiss suggestions. The suggestion menu uses compact
  Popover spacing with embedded Command content to avoid stacked container padding.


Why: a headless server has no Bun, and the loopback-only Bun gateway left
servers reached over SSH or Tailscale without a UI. An SSH tunnel was rejected
as the supported path because each operator would have to get forwarding and
ports right.

## Inline components are the default way to present a reply (ADR 0038)

- A final reply stays Markdown. A line starting with a known component tag opens
  an interface block; prose and components alternate freely. Code fences,
  unknown tags and lowercase HTML stay text.
- The server compiles the reply once, when it is recorded, into UI blocks. The
  compiler is pure (no database, network or tool context) and repairs rather
  than rejects; repairs go to tracing, never to the UI. A reply without
  component tags compiles exactly as before.
- The catalog is fixed and versioned: layout, content, charts, inputs, a send
  button and state declarations. Spacing and tone are design tokens, never raw
  CSS. There is no escape hatch for arbitrary markup or code.
- Props take strings, flags or expressions. Expressions are data plus
  arithmetic over declared names and a short list of pure functions: no loops,
  assignment, lambdas, network, HTML or JavaScript.
- The compiler's bounds on size, depth, node count and literals are the security
  boundary. The compiled block is data the client interprets with the app's own
  components, in the page and without an iframe; nothing the model wrote
  executes.
- State lives in the message, is shared by every block of the reply, and
  recomputes locally without a model call. Input values are not saved:
  reopening starts from the declared initial state.
- Inputs never call the agent. Only a send button, on an operator click, posts
  its message as an ordinary user message in the same conversation. The
  input-request broker is not used, because nothing awaits an answer once the
  reply is recorded.
- Inline data is model-authored presentation, not a record: it never creates
  actions, identifiers or Open buttons.
- Every UI block carries a text fallback at its initial state, storage stays
  readable by older binaries, and clients without a renderer show the fallback.
- The web and server evaluators must give the same answers, held to shared
  parity cases, because the client computes what the server used for the
  fallback.
- Readers never see raw component tags. Compilation happens once, when the
  reply lands; a client that streams reply text must hide component lines until
  then. Streaming compilation is later work.

Why: the compiled block is data, not code, so it renders in the page with the
app's own components instead of an iframe, and nothing the model wrote runs.

## OpenUI panels show live entities with server-owned data and controls (ADR 0034; Main creation superseded by ADR 0082)

- Panels are no longer the default reply presentation (ADR 0038) but remain the
  only way to show authoritative Project, Task and Workflow snapshots with
  admitted actions.
- Historically only Local Main attached a panel, at most one per completed message, through the message tool, giving layout source and named entity references. The server resolves
  bounded snapshots inside the conversation's Project scope; the model cannot
  supply authoritative rows, identifiers, hashes or actions. What is recorded is
  the tool's admitted result, not its arguments.
- Web and macOS render the same offline bundle in an isolated frame (sandboxed
  iframe, WKWebView), inline below the agent's explanation. On web a panel has
  no chrome (no border, header or footer) and its frame grows to its content, so
  it reads as part of the reply.
- A panel mounts only near the viewport and unmounts when scrolled away, keeping
  its height; until mounted it shows the server text snapshot. A long
  transcript therefore holds a bounded number of renderers.
- Before rendering, only a bounded static component-call tree is admitted. The
  registry has no network, HTML, JavaScript or mutation capability; no arbitrary
  expressions, Query/Mutation or generated code is admitted.
- Agents choose a fixed template first, supplying only a title and a binding,
  so layouts stay consistent across models; the Worker checks that each entity
  template is bound to its own entity kind. Free composition is the fallback.
- The message stores an immutable source and snapshot with a complete
  server-generated text snapshot. Storage stays readable by older binaries.
  Snapshots hold at most 200 rows, counts describe those rows, and reopening
  does not refresh data.
- Interaction state is separate, versioned and persistent across restarts,
  shared between web and native with optimistic concurrency; conflicts reload and
  are disclosed. It is not Task or Workflow business state. Live sync between
  clients is not part of the contract.
- Actions go through authenticated host APIs and require the stored panel, a
  matching source hash, an admitted action and a current in-scope entity. The
  catalog only opens existing entities: no Runs, commands, or bypass of the
  input-request broker. Existing forms keep their lifecycle.
- This is final-message presentation, not streaming. Telegram and internal agent
  sessions keep their text behavior.

Why: panels show records and offer actions, so both come from the server,
never from the model.

## Studios are sandboxed agent-built apps (ADR 0035, Studios)

- A Studio is a local app inside RushDino: a manifest of permissions plus an
  HTML, JavaScript and CSS bundle. Agents write and change it; the operator
  approves what it may reach. The sandbox, not code review, is the security
  boundary. The no-code rule for panels does not apply to Studios.
- Isolated runtime with an opaque origin: on web an iframe sandboxed without
  `allow-same-origin`, on macOS a WKWebView with its own URL scheme and no
  shared website data; each document has its own CSP. The opaque origin fails
  the API's Host and Origin checks, so a Studio can never call the API or reach
  operator credentials. Its read-only frame file loads are protected by a frame
  key instead.
- One bridge: a Studio reaches RushDino only through the versioned Studio
  bridge, validated against approved permissions. It offers the Studio's own
  storage, the bound Project's files, messages to the session's agents, and
  publication of app state and Studio actions.
- Permissions, not code, need approval. Each change is an immutable Studio
  revision. A revision keeping the approved permissions takes effect at once
  and the open Studio reloads; one that widens them waits for operator
  approval. Earlier revisions stay available for rollback.
- No network by default. Approved manifest domains become the only allowed
  sources for connections, media and assets. Nothing else leaves the machine.
- Host capability stays with agents. A Studio cannot run commands or call host
  tools; such work goes through a Run in the Studio session. Planned (not
  built): the approved revision may widen that Run's tool scope under the same
  approval. Disabled tools, agent
  allowlists, the kill switch and the dangerous-command check (ADR 0017) still
  apply.
- Pairing through Studio actions: an open Studio publishes a bounded state
  summary and named, schema-typed actions for its session's agents. Actions
  exist only while the Studio is open and never reach other conversations.
  Agents cannot read the state or call an action yet: the `studio` and
  `studio_action` tools were removed (ADR 0045), and Studios get their own
  agent mechanism later. Operator input in the app may submit messages that admit
  ordinary Runs. In a Project-bound session that is a Project request
  (ADR 0026): the Project's Main coordinates it and selects teammates, with the
  Studio session as root chat, so the answer returns there.
- A Studio is installed once per workspace. Opening it may bind the session to
  one Project, scoped exactly like a Project session. Each Studio and Project
  pair has its own conversation.
- Local sharing only. Planned (not built): export carries manifest and bundle without data; an import
  starts with no approved permissions. A marketplace waits until packages can be
  signed and reviewed.

Why: no fixed component set covers every kind of work, so a Studio must be
code, and only a real sandbox makes code safe to share the surface with.
Rejected: a manifest over the panel registry (every new kind of work would wait
for new components), reviewing every code change (stalls pairing and is a weaker
boundary), host tools callable from the app (bypasses the Run, trace and
recovery model), and Studio as a Plugin (it contributes nothing to the runtime).

## Private Telegram supports deliberate progress and linked outcomes (ADR 0090)

- Main communicates with the operator proactively through `send_user` (and `send_message` in a paired private Telegram conversation) for status updates, milestones, blockers, and the final answer; plain model text produced alongside tool calls stays internal reasoning, and the ReAct loop stops automatically when the model returns no tool calls (falling back to final plain text only if `send_user` was not called or non-presentation tools ran after an earlier `send_user`). Questions still use `request_user_input`; a progress message does not suspend the run or capture the next incoming message.
- The tool accepts text only. Its active run determines the destination; a model cannot name an account or another chat. Groups, delegates and background agents do not receive this capability. The broker verifies the private update, current run and current owner; delivery rechecks the connection and authorization.
- Updates are bounded to 2,000 characters, three distinct updates per run, at least 15 seconds apart. Replaying the same text in the same run keeps one intent. Routine preambles and heartbeats stay silent. A final answer identical to the latest deliverable update is not sent again; a different final answer is delivered normally.
- Canonical Project/Task result synthesis and Workflow outcome publication commit a notification intent with their message. Outcomes originating in a private Telegram chat return there after the original turn ends, including failure or attention states already reported in that transcript. Main-origin work is not broadcast to whichever Telegram chat happened to be used last. Tasks retain their validated origin at admission; Task-owned Workflow batches keep that origin but do not send separate outcome notifications. Existing historical outcomes are not backfilled.
- Project relays derive an omitted origin from authenticated Main's root chat, falling back to its current chat. An explicit conflicting origin is refused; private Telegram admission verifies the originating live run and private binding.
- Progress delivery events are stored separately from model messages so they cannot split assistant/tool-result groups. The channel's transcript projects these events and hides an identical final duplication. Outcome messages remain the ordinary canonical transcript messages. Channel metrics include these proactive deliveries.
- Reset clears the conversation's progress events and retracts pending intents. Identical progress/final presentation uses a message link committed with the final answer, never lossy trace links. A bot change pauses the originating run's final delivery until its own connection returns; it never changes the destination.
- The durable outbox retries confirmed non-delivery and resumes eligible pending work after restart; deterministic intent/chunk identifiers prevent replayed publication from enqueuing a second notification. Unconfirmed Bot API sends are not replayed (ADR 0091); MTProto retries retain the original random ID (ADR 0092). Revocation cancels pending delivery; disabling the channel pauses it.

Why: a phone conversation needs useful updates and the results of work the user already requested, without turning every internal step into another message or leaking work across conversations.

## Bot API delivery does not automatically repeat an unconfirmed send (ADR 0091)

- Each outgoing chunk is atomically claimed as unconfirmed before HTTP begins. A valid successful Telegram Message acknowledgement marks it sent; a verified negative API envelope or a connection-establishment failure permits retry. Request timeouts, truncated or malformed acknowledgements, ambiguous responses and interrupted workers keep the unconfirmed state across restart. The HTTP client has no independent automatic retry policy.
- Claiming rechecks the retry deadline and observed attempt count, so concurrent or stale workers cannot resend a chunk or bypass Telegram's retry delay. A potentially delivered chunk is never relabelled as pending merely because its process stopped.
- An unconfirmed chunk holds the remaining chunks of its own logical message. Independent later messages remain deliverable; ordinary pending replies retain their conversation order. An identical final answer also recognizes potentially delivered progress and does not create a second send.
- Settings → Channels reports unconfirmed logical replies separately from sent, pending and retrying replies. Their uncertainty and canonical conversation text remain visible; they are not presented as successful delivery.
- This chooses avoiding automatic duplicates over guaranteed delivery when the remote outcome is unknowable. A crash after the local claim but before the HTTP request can leave an unsent reply unconfirmed. The canonical reply remains readable in RushDino; this is not a claim of exactly-once remote delivery. A manual new send must be an explicit operator action, never an automatic recovery step.

Why: Telegram's [sendMessage API](https://core.telegram.org/bots/api#sendmessage) returns the remote Message on success and offers no caller-supplied idempotency key. Replaying an unacknowledged external side effect cannot establish whether the first call already succeeded.

## Optional MTProto delivery with durable random IDs (ADR 0092)

Telegram's operator-selected send transport may be Bot API (the compatible default)
or MTProto. Receiving updates, pairing and access control continue through Bot API.
MTProto is outbound-only: every RPC, including the vendored sender's initialization
and reconnect query, uses `invokeWithoutUpdates`; it never starts an update receiver.
The minimal pinned `grammers-mtsender` patch is documented in `vendor/grammers-mtsender/RUSHDINO.md`.

Before an MTProto RPC, the outbox atomically binds the transport and a nonzero
`random_id` to the original bot, destination, topic, reply and text. The identity
cannot change after claiming. Unacknowledged attempts retry the same ID; startup
recovers interrupted MTProto sends without manufacturing a new message identity.
Only a matching server acknowledgement completes delivery; a duplicate-ID-in-flight
error remains pending. Flood waits retain the requested delay. No error falls back
to Bot API, and switching transports pauses previously bound work rather than
replaying it through a different protocol. Legacy Bot API rows remain pinned to
Bot API, including uncertain sends governed by ADR 0091.

API ID, API Hash and protocol-managed authentication keys live in owner-only
`credentials.toml`. Settings masks the hash/session, forbids session injection and
clears the session on credential rotation. Session writes merge under the shared
configuration lock and refuse to overwrite rotated credentials. The outgoing login
must match the bot identity bound to the outbox. Connection testing uses saved
credentials, sends no messages and returns sanitized errors.

Why: MTProto's [messages.sendMessage](https://core.telegram.org/method/messages.sendMessage)
accepts the caller's random ID, allowing safe replay after a missing acknowledgement;
Bot API has no equivalent. [invokeWithoutUpdates](https://core.telegram.org/method/invokeWithoutUpdates)
keeps the sending connection from subscribing to the existing bot's update stream.
Live coexistence and peer reachability still require a controlled Telegram check
with operator-provided API credentials; local protocol/storage tests do not establish
remote service behavior.

## Agent avatars use initials (ADR 0097)

Web and native agent avatars show the uppercase first display-name character,
falling back to the canonical ID, then `?` for an empty identity. Agent personality
and role routing are unchanged. The branded Dino mascot keeps its own assets and
animation; it is not a generated teammate drawing.

The avatar-generation skill, starter SVG/Lottie drawings, serving endpoint and
per-agent animation/loading state are removed together. Existing home drawings
are left on disk. Asset synchronization removes only retired skill files whose
hash still matches their installed manifest; customized and untracked files stay.

Why: generated teammate animation is deferred pending a replacement mechanism.
Its geometry checker dominated integration-test CPU and no longer protects a
supported product feature. The checker and its tests are removed rather than
skipped; starter-team identity, temperament, creation/removal and restart contracts
remain tested. Optimizing the retired checker or keeping a hidden generation path
would retain the cost and an unsupported contract.
