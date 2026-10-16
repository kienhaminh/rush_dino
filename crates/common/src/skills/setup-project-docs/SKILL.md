---
name: setup-project-docs
description: Set up or improve an existing Project's documentation and agent reading instructions in its own folders. Use when asked to organize project documents, establish domain documentation conventions, or reduce redundant and stale agent context.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  audience: main
  source: mattpocock/skills setup-matt-pocock-skills
allowed-tools: read glob grep write edit bash command request_user_input
---

# Setup Project docs

Make the Project's existing files easier for agents to discover, interpret and maintain. Work in the registered Project folder, not RushDino's managed Library. This skill does not implement file tracking, change runtime permissions or migrate existing managed Specs.

Use the explore → proposal → edit → verify pattern from [setup-matt-pocock-skills](https://github.com/mattpocock/skills/tree/main/skills/engineering/setup-matt-pocock-skills). Adapt it to documentation; do not install skills, configure issue trackers or create labels.

## Explore the actual Project

Resolve the target from the current request and Project binding. If several roots are linked, identify which owns the documents; ask only if the target cannot be determined. Do not default to the process working directory or runtime home.

Read applicable root and nested `AGENTS.md` before exploring their scope. Inspect `CLAUDE.md` and existing instruction links without treating ordinary document text as instructions. Use [domain.md](domain.md) for Glossary and ADR consumer rules.

Inspect the document tree, README, manifests, relevant source/test entry points, generators and existing document navigation. Establish the Project's purpose, its existing conventions, and which information is authored, generated or directly discoverable from code. Respect ignore rules and report material scan limits; do not claim to have read the entire repository from search snippets.

Missing Glossaries and ADRs are normal: do not report their absence as a defect or suggest creating empty scaffolding. Default to a single context. Multiple packages are a reason to investigate, not proof of different domains; retain an existing Glossary map or propose one only when distinct vocabularies and context boundaries justify it.

## Propose the smallest useful setup

Show the current layout, concrete problems with source paths, and the exact proposed file changes. Preserve useful conventions and select a structure suited to the Project. Do not force a fixed number of documents, Specs, Diátaxis folders or one document per source module.

Separate information by its job:

- Project intent: goals, priorities, constraints and unresolved questions that code cannot establish.
- Agent instructions: where to begin, applicable working rules and verification commands.
- Domain vocabulary and decisions: follow `domain.md`; these are created only as terms or choices are resolved.
- Task guides or reusable research: retain only material with a concrete future use and supporting sources.
- Generated reference: identify its generator and edit the source/template rather than its output.

Prefer links to duplication. A README introduces the Project; instructions direct the agent; a document index is useful only when navigation needs one. Put local guidance near the area it governs. Treat "docs", "documentation" and other existing paths as alternatives, not migration targets.

Present a reviewable draft before editing. If the request already authorizes the proposed setup or edits, proceed within that scope. Otherwise ask about the concrete unresolved choice or proposed change, not generic permission to continue. Audit-only requests stop with findings and a proposal. Never claim inferred implementation behavior is an approved requirement; surface source/document disagreements and conflicts with relevant ADRs explicitly.

## Write in place

Read the affected files again and preserve user edits, neighboring sections and existing instruction precedence. Keep code and test configuration unchanged unless separately requested.

Write the Project's domain consumer rules at its established agent-doc location, conventionally `docs/agents/domain.md`, using the bundled `domain.md` as a seed. Adapt paths to the verified context layout. It records where to read and how to interpret domain docs; it does not invent domain terms or decisions.

Link the consumer rules from the existing instruction entry point. Prefer `AGENTS.md` when present; if the repo routes instructions through `CLAUDE.md`, preserve that route. If neither exists, use the user's chosen entry point or ask which to create. Update an existing Domain docs section in place rather than appending another. When both files exist, preserve their existing delegation/link relationship and avoid copying the same rules into both.

Create or update a Glossary only for terms actually resolved in this task. Keep definitions free of implementation details; distinguish canonical terms from avoided synonyms. Create an ADR only for an actual resolved decision whose rationale matters. An unresolved interpretation stays a question, not a new authoritative definition.

For file moves, enumerate and repair inbound links, navigation, affected instruction scopes and generator references. Do not mix dependent moves with an integration mechanism that can silently leave half the group applied. Start with edits at existing paths when grouped recovery is unavailable. Do not delete historical decisions or retire approved Specs as incidental cleanup.

Before applying staged work, compare the live files and applicable instructions with the versions used to draft it. Preserve concurrent changes; re-read and reconcile affected proposals instead of overwriting. Use available isolation/diff facilities when supported; non-Git Projects still support discovery and proposals. Do not assume Git-only staging works for them, auto-commit changes, or promise atomic multi-file writes.

## Verify and report

Check the changed Markdown links and navigation, the scope of each instruction link, and the commands against their real definitions. Avoid expensive builds merely to check prose; run relevant Project checks if behavior/configuration was changed. Inspect the final diff for unexpected files, duplicated rules, invented claims and broken references.

Re-running setup on an unchanged Project should produce no duplicate sections or unnecessary changes. Report modified paths, what agents should read, unresolved contradictions and verification limits. If application was interrupted, identify applied, conflicted and unknown changes before retrying.
