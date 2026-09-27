---
name: spec-bootstrap
description: Generate first Spec drafts for an existing Project from its linked folders, Library and history. Use when the operator asks to generate Specs, or when a Project with code or documents has no Specs yet.
metadata:
  author: RushDino
  version: "1"
  audience: pm
allowed-tools: library_search read glob grep spec request_user_input conversation_history
---

# Spec bootstrap

Turn what a Project already is into Spec drafts the operator can approve. The drafts describe current, observed behaviour; they bind nothing until approved.

## 1. Survey

Run `library-research` with broad terms, then map the linked folders with `glob` (entry points, routes, modules, README and docs). `conversation_history` search surfaces earlier requests and decisions. The survey is done when you can name every user-visible feature or area and the files that implement each one.

## 2. Propose the split

One Spec per feature or area an operator would ask about by name: "login", "exports", "billing". Show the proposed slugs with one line each and ask the operator with `request_user_input` to confirm, merge, split or drop them. A delegated agent returns the proposal to the PM instead.

## 3. Draft each Spec

For each confirmed slug, follow `spec-authoring`:

- **Goal** and **Scope** from the code and Documents, citing paths in `## Notes`.
- **Acceptance criteria** for behaviour you verified in the source. Behaviour you inferred but could not confirm becomes an unchecked `- [ ]` open question, never a criterion.
- Terms you had to coin go to the Glossary through `project-glossary`.

## 4. Resolve and submit

Batch the open questions from all drafts into rounds with `spec-grilling`, check each one with its answer, and `spec` `submit` every draft that passes. Report the submitted slugs and any draft still waiting on the operator.
