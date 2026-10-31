---
name: library-research
description: Search the Project's Library before acting on any request, and capture findings as a research note. Use at the start of every Project request, before drafting or changing a Spec, and when a question needs sources the Library may already hold.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  audience: main
  source: mattpocock/skills research
allowed-tools: library_search read glob grep web_search web_fetch write
---

# Library research

The Library is the Project's source of truth. Knowledge and memory are derived and can be stale; a Document wins over both.

## Search first

1. Name the request's domain terms, using the Glossary's canonical words.
2. Run `library_search` (or `rushdino knowledge search "<terms>" --project <id> --json` in `bash` when you lack it) with those terms, then with synonyms the requester used. A search is done when two consecutive queries surface no new relevant file.
3. `read` every hit that could bind the work: approved Specs, Decisions, the Glossary, research notes. A snippet is a pointer, never the evidence.
4. List what you found: each binding Spec with its revision and the criteria that touch the request, each Decision that constrains it, and each conflict between sources.

Every later step cites a path from this list. When the list is empty, say so; a request with no binding Document is a candidate for `spec-grilling`.

## Resolve conflicts

When two Documents disagree, or a Document disagrees with the request, the conflict is the finding. Ask the operator with `request_user_input` which one holds before acting. A delegated agent returns the conflict to Main as its result instead.

## Capture a research note

Research that took more than a few sources is worth keeping. Investigate primary sources (official docs, source code, specs), follow each claim to the source that owns it, and write `research/<topic>.md` in the managed folder with a source on every claim and the date it was checked. Link it from the Spec or Decision that relies on it.
