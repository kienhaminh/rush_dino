# Project context is snapshotted at Epoch boundaries

Status: accepted

## Context

Project Epochs previously included manually pinned Library Documents, the
Glossary, and approved Spec context through pin state. That made ordinary
Library files a separate prompt control with their own token budget and UI.

## Decision

- When a Project Epoch is created, compose its Project context from the Project
  instructions and approved Spec criteria plus changed sections as rendered by
  `SpecStore::context`. Capture that context at initial creation and refresh it
  after successful compaction or a context reset. The running turn keeps the
  context from its bound Epoch.
- Do not inject Library Documents through manual or automatic pin state. The
  Glossary remains a normal searchable Library Document. Ordinary Library
  read and search behavior is unchanged.
- Keep Workflow revisions and their provider/model bindings fixed for each run;
  they are independent of the Project context snapshot.
- Preserve the blob and digest of an already-bound historical Epoch, including
  any pin text it captured. A later Epoch boundary creates a snapshot without
  that text.

This supersedes the Project Document pinning clauses of ADRs 0005 and 0008 and
the Project pin references in ADRs 0010 and 0011. It does not change Spec
revision approval or binding to Workflows.

## Consequences

- The Project has no Library pin list, pin controls, or pinned-document token
  budget.
- Editing Project instructions or an approved Spec does not change an active
  turn's snapshot; updated context enters at the next refresh boundary.
- Agents can find the Glossary through ordinary Library search and read it as
  needed; it is not injected into the Project context by special treatment.
- Existing trace and review evidence continues to resolve against the exact
  historical Epoch snapshot that was bound to the work.

## Root instruction loading (2026-10-09)

Project instructions now include root `AGENTS.md` (fallback `agents.md`) from
its workspace and linked folders, with canonical deduplication and explicit
per-root scope. These operator-selected instruction files are separate from
ordinary Library Documents. Source loading is confined, UTF-8 only and bounded
(32 KiB per file, 64 KiB combined), without partial injection. Nested instructions
remain task-scoped reads. New Project Workflow runs capture the same context at
Start; their agent and agent-session nodes receive it from the frozen epoch.
Historical Workflow bindings remain immutable. Pre-feature Project conversation
bindings upgrade at a safe new-turn boundary, preserving historical blobs;
recovered durable jobs keep their original snapshot. Subsequent file edits still
require a normal reset/compaction boundary.
