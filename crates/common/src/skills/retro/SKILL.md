---
name: retro
description: Run a retrospective on finished or failed work and propose Improvements to skills, prompts, memory and documents. Use when asked for a retro, after a Run fails or drifts, or when the same mistake recurs.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills retro
allowed-tools: read memory bash
---

# Retro

Suggest changes to the agents' **environment** so the next run goes better; the work itself is not the subject.

1. **Read the primary sources**: past conversations with `memory` (`action: "search_history"`, `action: "get_history"`, `action: "read_history"`) and Issues. Default to the current work when none is named. Read `writing` first if you will propose wording.
2. **Find candidates** in these categories:
   - **Navigation**: the agent spent long finding something; a pointer in a skill or the Glossary would shorten it.
   - **Automated checks**: a mistake a test, or linter could have caught.
   - **Briefs**: a criterion that was ambiguous, missing or wrong.
   - **Skills and prompts**: an instruction that was missed, misread or never needed.
   - **Tool economy**: expensive or repeated tool calls a better query or tool would avoid.
   - **Information access**: a fact the agent needed and could not reach.
3. **Present them** most severe first, each with its evidence (conversation or run ids) and the concrete change: the file, the old text and the new text. The operator decides.
