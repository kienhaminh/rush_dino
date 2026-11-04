---
name: retro
description: Run a retrospective on finished or failed work and propose Improvements to skills, prompts, memory and Project Documents. Use when asked for a retro, after a Run fails or drifts, or when the same mistake recurs.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills retro
allowed-tools: read bash
---

# Retro

Suggest changes to the agents' **environment** so the next run goes better; the work itself is not the subject.

1. **Read the primary sources**: the conversation (`rushdino session history <id> --json`, or `rushdino session search "<terms>" --json`), the Workflow run and its node outputs (`rushdino workflow run get <run-id> --json`; find runs with `rushdino workflow run list --json`), Spec drift and Issues. Default to the current work when none is named. Read `writing` first if you will propose wording.
2. **Find candidates** in these categories:
   - **Navigation**: the agent spent long finding something; a pointer in a skill or the Glossary would shorten it.
   - **Automated checks**: a mistake a test, linter or Workflow criterion could have caught.
   - **Specs**: a criterion that was ambiguous, missing or wrong, or drift that points at an outdated revision.
   - **Skills and prompts**: an instruction that was missed, misread or never needed.
   - **Tool economy**: expensive or repeated tool calls a better query or tool would avoid.
   - **Information access**: a fact the agent needed and could not reach.
3. **Present them** most severe first, each with its evidence (conversation, Workflow or run ids) and the concrete change: the file, the old text and the new text. The operator decides; a Spec change still goes through `spec-authoring`.
