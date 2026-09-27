---
name: spec-grilling
description: Interview the operator until a request is clear enough to become a Spec revision. Use when a request is vague, conflicts with an approved Spec or Decision, changes a Spec's goal, scope or criteria, or when a Spec draft still has open questions.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  audience: pm
  source: mattpocock/skills grilling, domain-modeling
allowed-tools: request_user_input library_search read spec write edit
---

# Spec grilling

Reach a shared understanding with the operator before a Spec binds any work. Run `library-research` first; every question builds on what the Library already says.

## Map the design tree

Every decision branches into the decisions that hang off it. The **frontier** is every decision whose prerequisites are settled. Facts you can look up (the Library, the code, the workspace) are yours to find; decisions belong to the operator.

## Ask in rounds

Ask the whole frontier in one `request_user_input` call: one numbered question per decision, each with your recommended answer and the alternatives. Then wait. A question that depends on another open question waits for a later round.

Ask when the request:

- uses a term the Glossary defines differently, or an overloaded word (ask which concept is meant, proposing the canonical term);
- contradicts an approved Spec revision or a Decision (quote both);
- leaves an acceptance criterion unobservable ("fast", "easy", "secure");
- would be expensive to reverse.

Stress-test each answer with a concrete scenario at the edge of the concept: "a session idle for exactly 30 minutes: expired or not?"

A delegated agent cannot reach the operator. It returns its numbered questions to the PM as its result, and the PM asks them.

## Capture as you go

- A resolved term goes into the Glossary right away (`project-glossary`).
- A hard-to-reverse choice with real alternatives becomes a Decision.
- Everything else goes into the Spec draft, and an answer the operator deferred stays an unchecked `- [ ]` item under `## Open questions`.

## Done

The session is done when the frontier is empty: every branch visited, every open question checked `[x]` with its answer, nothing silently assumed. Then continue with `spec-authoring`.
