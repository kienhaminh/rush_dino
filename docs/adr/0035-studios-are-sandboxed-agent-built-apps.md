# Studios are sandboxed apps that agents build and operators permit

Status: accepted

## Context

Operators want a workspace shaped for one kind of work, such as a music studio
or a video editor, that an agent builds on request, that the operator can keep
changing, and in which the operator and agents work on the same thing at the
same time. A fixed set of components cannot cover every kind of work, so the
workspace must be code. ADR 0034 refuses generated code in message panels,
because a panel shares the operator's surface without a boundary of its own.

## Decision

A **Studio** is a local app that runs inside RushDino: a manifest declaring its
permissions plus an HTML, JavaScript and CSS bundle. Agents write and change it;
the operator approves what it may reach. The sandbox, not code review, is the
security boundary.

- **Isolated runtime.** Web hosts a Studio in an iframe sandboxed without
  `allow-same-origin`; macOS uses a WKWebView with its own URL scheme and no
  shared website data. Each Studio document is served with its own CSP. Its
  opaque origin fails the existing Host and Origin checks, so it can never call
  `/api/*` or reach operator credentials.
- **One bridge.** A Studio reaches RushDino only through the **Studio bridge**,
  a versioned `postMessage` protocol that the host validates against the
  approved permissions. The bridge offers the Studio's own storage, files of the
  Project the session is bound to, messages to the Studio session's agents, and
  publication of app state and Studio actions.
- **Permissions, not code, need approval.** Each change is a new immutable
  **Studio revision**. A revision that keeps the approved permissions takes
  effect at once and the open Studio reloads; any revision that widens them
  waits for operator approval, and earlier revisions stay available for
  rollback. SQLite owns revision state, permission set, approver and content
  hashes; the bundle and manifest live under the RushDino home.
- **Network by allowlist.** A Studio has no network by default. The manifest
  may list domains; approved domains become the document's `connect-src`,
  `img-src` and `media-src`, and may also serve its scripts, styles and fonts.
  Nothing else leaves the machine.
- **Host capability stays with agents.** A Studio cannot run commands or call
  host tools. Work needing them, such as ffmpeg on the host, goes through a Run
  in the Studio session, whose tool scope the approved revision may widen under
  the same approval. Disabled tools, agent allowlists, the kill switch and the
  dangerous-command check (ADR 0017) still apply.
- **Pairing through Studio actions.** While open, a Studio publishes a bounded
  state summary and named, schema-typed **Studio actions** (for example
  `addTrack`, `cutClip`). Agents in the Studio session read the state and call
  actions as tools; the host forwards each call to the app and returns its
  result. Actions exist only while the Studio is open and never reach other
  conversations. Operator input in the app may submit messages that admit
  ordinary Runs. In a session bound to a Project, a message is a Project
  request (ADR 0026): the Project's Main coordinates it and selects teammates,
  with the Studio session as root chat, so they keep `studio_action` and the
  answer returns to the session.
- **Workspace-level, optionally bound to a Project.** A Studio is installed once
  for the workspace. Opening it may bind the session to one Project, which
  scopes files, Library, Knowledge and context exactly as a Project session.
  Each Studio and Project pair has its own conversation.
- **Local sharing.** A Studio exports as a file containing manifest and bundle
  without its data. Importing creates a revision with no approved permissions
  until the operator approves them.

## Considered Options

- **Manifest over the OpenUI registry** (an earlier draft of this ADR):
  rejected. Every new kind of work would wait for RushDino to ship components.
- **Review every code change**: rejected. Pair working would stall on approvals,
  and reading generated code is a weaker boundary than the sandbox.
- **Host tools callable from the app**: rejected. Generated code with host
  execution would bypass the Run, trace and recovery model.
- **Studio as a Plugin**: rejected. A Plugin extends RushDino through Extension
  points; a Studio is an app on top of it and contributes nothing to the
  runtime.
- **A marketplace**: deferred until packages can be signed and reviewed.

## Consequences

- ADR 0034 still governs message panels; its no-code rule does not apply to
  Studios, which have their own origin, CSP and bridge.
- New surfaces: Studio storage and revision tables, a document server with
  per-Studio CSP, the bridge in web and macOS, Studio session conversations, a
  `studio` agent tool for authoring and a permission review card.
- `GLOSSARY.md` gains **Studio**, **Studio revision**, **Studio bridge** and
  **Studio action** (planned). See [the design note](../design/studios.md).
