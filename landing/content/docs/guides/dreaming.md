---
title: "Dreaming"
description: "Local maintenance for saved memories and how to review changes."
---

Dreaming tidies existing [Memory](memory.md) on the server. Bots can save a preference during a conversation without waiting for a scheduled run.

## What happens during maintenance

- Duplicate notes are checked within their permitted scope. Two clients can have identical preferences without sharing a memory.
- A long note containing a repeated copy can be shortened. Different wording alone is insufficient evidence to discard a note.
- Conflicting records can be flagged for review. Explicit instructions remain under operator control.
- The server also maintains links in the Context Map.

Maintenance runs locally without calling a model. It does not mine transcripts for new rules, rewrite a bot's role, or update installed skills. Historical proposals and usage may still appear for earlier versions.

## Review changes

Open **Brain → Memory → History** to inspect changes. Undo is available when the record can still be safely restored. A newer edit can prevent undo so that the newer text is preserved.

Only one maintenance run can run at a time. Scheduled checks use the configured time window and idle catch-up settings. A run with nothing to clean can appear as skipped.
