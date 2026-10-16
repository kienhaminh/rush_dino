---
name: handoff
description: Compact the current work into a handoff document another agent or a later session can pick up. Use when asked for a handoff, when context is running out mid-task, or before passing unfinished work to another agent.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills handoff
allowed-tools: write read conversation_history
---

# Handoff

Write `handoffs/<yyyy-mm-dd>-<topic>.md` in the Project's managed folder (outside a Project, the operating system's temp directory) so a fresh agent can continue without this conversation.

Include:

- **Goal and state**: what the work is for, what is done, what is next, and the blocker if any.
- **Contract**: the Spec slugs, revisions and criteria in play, and which are delivered.
- **Evidence**: commands run and their results, failing checks with their output.
- **Open questions** still waiting on the operator.
- **Suggested skills** the next agent should read first.

Reference Specs, Decisions, research notes, Workflows, commits and diffs by path or id instead of copying them. Redact secrets, credentials and personal data. If told what the next session will focus on, shape the document around that.
