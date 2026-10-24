# Shared OpenUI panels with server-owned data and controls

Status: accepted

## Decision

Local Main can attach one OpenUI panel to a completed message. The existing
`message` tool accepts layout source and named Project/Task/Workflow references.
It resolves bounded SQLite snapshots inside the conversation's Project scope;
the model cannot supply authoritative rows, identifiers, hashes or actions.
Dispatch captures the tool's admitted result, not its original arguments.

Web and macOS load the same offline React/OpenUI bundle. The web host uses a
sandboxed iframe; SwiftUI embeds a WKWebView. Both render the panel inline in the
message, below the agent's explanation, rather than in a separate sheet. On web
the panel has no chrome of its own: no border, header or footer, and its frame
grows to its content, so it reads as part of the reply rather than a box in it. A panel
mounts only while its message is near the viewport and unmounts when scrolled
away, keeping its height; until mounted, the message shows the server text
snapshot. A long transcript therefore holds a bounded number of renderers. Before rendering, a
Worker admits only a bounded static component-call AST and canonicalizes it.
The registry has no arbitrary network, HTML, JavaScript or mutation capability.

The registry offers four templates that agents should choose first:
`TaskOverview`, `ProjectOverview` and `WorkflowStatus` (counts, chart where
useful, table) and `ReviewList` (table and review checkbox). Each is a fixed
composition of the base components over one binding; the agent supplies only a
title and the binding name, so layouts stay consistent across models. The Worker
also checks that the first three are bound to their own entity kind. Free
composition of the base components remains the fallback when no template fits.
Templates are additive, so the library version stays `1`.

The message stores an immutable source/snapshot document. SQLite's JSON storage
uses legacy-readable text blocks with a separate `openuiPanels` extension, so an
older binary can still read the transcript. HTTP and WebSocket clients receive
the typed panel block. Each panel has a complete server-generated text snapshot
in addition to the agent's explanation.

Interaction state is a separate versioned `panel_states` row. This extends the
prototype's in-memory state: reopening after restart restores controls. Web and
native share the operator's saved controls, with optimistic concurrency; clients
reload and disclose conflicts. State is not Task/Workflow business state.

Actions pass through authenticated host APIs. Backend admission requires the
stored message/panel, matching source hash, an admitted action and a current
entity in scope. The initial catalog supports only opening existing entities.
It does not create Runs, execute commands or bypass the input-request broker.
Existing forms and their pending/submitted/cancelled lifecycle remain unchanged.

## Limits

This is final-message presentation, not token streaming. Snapshots contain at
most 200 rows, and counts describe those rows; reopening does not refresh data.
No arbitrary OpenUI expressions, Query/Mutation or generated mini-app code is
admitted. Telegram/internal agent sessions retain their existing text behavior.
New clients see another client's saved state on reopening; live synchronization
is not part of this contract. See [wire contract](../implementation/openui-contract.md).
