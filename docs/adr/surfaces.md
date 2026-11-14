# Operator surfaces and generated UI

The operator reaches RushDino through one web app that the server
itself hosts, reachable remotely only over Tailscale. Inside a conversation,
Main speaks to the operator through `send_user` (ADR 0090). No reply may run model-written code.

## Routine feedback stays inline (ADR 0089)

Routine errors, connection updates and contextual guidance remain within the
section or form that owns them, with their specific message and recovery actions.
They use an inline Alert appearance or unframed text instead of another card.
Approval boundaries, floating toasts and full-page empty states retain the
surfaces required by their interaction. The shared Alert still defaults to its
boxed appearance; inline feedback is an explicit supported variant.

Why: nested notification frames looked like additional inputs and competed with
the content being edited. The web design system records the same rule.

## Learning review (ADR 0070)

- Learning shows Dreamer changes and skill proposals plus an install-wide list and navigation count of pending skill reviews. A review link opens the proposal; a missing proposal is explained.
- Skill review shows the diff, evidence and unevaluated status. Acknowledging or dismissing records review only and does not apply the skill; a changed base is reported as a conflict.

Why: operators need to inspect proposed changes in context without mistaking review for application.

## Browser dictation (ADR 0072)

- The web chat composer uses the server's dictation service through the authenticated browser session. It retains the draft and inserts transcription at the selection; stopping finalizes the current phrase before the message can be sent.
- While recording, the composer’s bottom toolbar shows a waveform from the active microphone stream; metering never plays audio or opens a second microphone.
- A failed dictation session releases the microphone, retains the draft, and presents the service’s actionable error as a dismissible inline message inside the composer so the operator can retry.
- The development gateway forwards only the dictation WebSocket after the same browser origin and session checks as the API. The service remains available when its macOS, Codex CLI and connected OpenAI requirements are met.

Why: an operator can dictate into the same draft they review and send, without exposing backend credentials to browser code.

## The server hosts the web app (ADR 0031)

- One binary. The server embeds the built web app and serves it on its own
  listener when the web app is enabled. It is off by default; init asks,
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
- Main chat reads a bounded display feed, not the full transcript. Its signed,
  opaque cursor joins a durable invalidation sequence with the live-input
  revision; it is scoped to the operator, conversation, reset generation and
  server instance. It synchronizes current display state, not every intermediate
  transition.
- SSE sends conversation-change notices; HTTP owns chat admission, steering,
  approval answers and durable snapshot/delta reads. A notice carries no transcript
  or recovery cursor. Each connection starts with a notice so reconnect reconciles
  from the client's last applied delta cursor, not its last received SSE event.
  Web and macOS use authenticated HTTP streams, pause transcript polling while
  connected and resume polling on transport or delta failure. Reconnect backs
  off from one to thirty seconds; heartbeats are not transcript updates.
- When health reports chat unavailable, macOS leaves the engine-owned history
  feed stopped and shows the Settings connection guidance. Connecting a provider
  through Settings resumes history and SSE without a conversation switch or app
  restart. Read failures while chat is ready remain visible errors.
- The server checks identifier-only watermarks every 250 ms while a stream is
  subscribed, with no database connection held between checks and no new worker.
  Streams have a shared concurrency limit and release capacity on disconnect.
  This bounds the first implementation without wiring every writer to a separate
  event bus. Web and macOS share this contract; the legacy chat WebSocket,
  its command frames and transport-specific agent plumbing are removed.
  Dictation retains its separate bidirectional audio WebSocket.
- The initial snapshot contains the newest 100 messages. Older pages preserve
  raw stored timestamp, stream and rowid ordering; live upserts and removals win
  over overlapping history responses. Identity, never text, deduplicates bubbles.
  MessageScroller owns prepend anchoring. A failed history request retains the
  transcript and can be retried.
- SQL-derived messages, traces, run state, metrics and approvals share one read
  transaction. Live-input publication and cleanup advance a synchronous revision;
  a concurrent change retries the read. A 65,536-entry identifier-only journal
  bounds retention; more than 500 invalidations in one delta requires resync.
  Expired, foreign, reset or restart cursors return
  `conversation_resync_required`; inaccessible conversations remain not found.
  Resync replaces the accumulated display with a fresh bounded snapshot. History
  pagination never advances the live cursor; prompt/configuration diffs remain
  an explicit, on-demand read.
- Navigation uses browser history paths such as `/chat` and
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

- Home has a collapsible left sidebar with Main chat.
- The chat composer offers a searchable provider/model picker with Auto first, grouped with microphone and Send on the right; skill selection stays on the left. The model trigger is a compact pill with bounded text, and its menu opens end-aligned. Auto uses the harness default; explicit selections are browser-local and apply to the next turn. The picker stays disabled during a run so steering cannot replace its frozen model. Settings owns connection credentials and testing; new OpenAI connections need no CLI model setup.
- System-wide auto compaction controls belong in Settings → General: enabled state, inactivity in minutes and context threshold as a percentage, with validated values and an explicit Save action.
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
- Prompt changes remain pending until automatic idle/Dreaming maintenance,
  compaction or context reset; the composer has no Apply now control. Pending
  state refreshes while idle and after identity or preference saves, without
  replacing the transcript or draft. Responses belong to the conversation
  selection that requested them. The authenticated refresh-prompt endpoint
  remains available to tooling, not product UI.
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
  changed status labels and send icons settle in place. Transitions last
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

## Main sends deliberate progress through `send_user` (ADR 0090)

- Main can use `send_user` throughout its active run for status updates, milestones, blockers, and answers. The prompt does not instruct Main to stop after sending or prescribe a finish sequence. Plain model text produced alongside tool calls stays internal. The ReAct loop ends when the model returns no tool calls, even with empty text; no `final_answer` or `finish` is required. Plain text is a fallback only when no presentation tool succeeded in the turn. Questions still use `request_user_input`; a sent message does not suspend the run or capture the next incoming message.
- Main chat has no Stop control. The operator sends steering messages while work continues in the same run; runtime cancellation remains available to internal lifecycle owners and the run API.
- In the web chat, each sent message is its own bubble, visible while the run continues. Completion changes the working indicator, not the delivered bubbles' identities, timestamps or count. The conversation domain owns this display projection separately from the model's assistant/tool-result sequence; an internal completion copy of an already sent message is not another bubble. Trace details open on demand rather than framing each turn with a completion banner.
- The iteration limit bounds executed tool rounds. After the last allowed round, the model may consume its results and return without tool calls; that completes normally, including after `send_user`. Any further tool request fails the run before dispatch, and persistent repetition still fails without another provider call. No forced-summary prompt or hidden tools turn exhaustion into success. Already delivered messages remain visible; a safety stop is not a successful answer.
- The tool accepts text only. Its active run determines the destination; a model cannot name another conversation. Delegates and background agents do not receive this capability.
- Progress events are stored in `user_notifications` separately from model messages so they cannot split assistant/tool-result groups. The transcript projects these events and hides an identical final duplication; identical progress/final presentation uses a message link committed with the final answer, never lossy trace links. Reset clears the conversation's progress events.

Why: a conversation needs useful updates without turning every internal step into another message.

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
skipped. Optimizing the retired checker or keeping a hidden generation path
would retain the cost and an unsupported contract.

## Retired decisions (ADR 0102)

Retired and removed with no replacement in the core: Inline components (ADR 0038; a reply is Markdown and a stored reply that carried components loads as its text), OpenUI panels (ADR 0034), Studios (ADR 0035), the Workflow CLI and the One Workflow page (ADR 0073, 0074) and Telegram delivery (ADR 0091, 0092). An interface made for one kind of work would belong to a Space.
