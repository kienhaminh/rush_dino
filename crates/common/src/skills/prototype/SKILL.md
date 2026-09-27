---
name: prototype
description: Build throwaway code that answers one design question. Use when asked to sanity-check a state model or logic, or to explore what a UI should look like, before committing to an implementation or a Spec.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills prototype
allowed-tools: read write edit glob bash
---

# Prototype

A prototype is **throwaway code that answers a question**. Name the question first; it decides the shape.

- **"Does this logic or state model hold up?"**: one self-contained HTML file with buttons that drive the state machine through the hard cases, showing the full state after every action, runnable by double-clicking.
- **"What should this look like?"**: several radically different variations of one screen, switchable in place (a URL parameter or a toggle), in the project's existing UI stack.

When the question is ambiguous and nobody is reachable, pick the branch that matches the surrounding code and state the assumption at the top of the prototype.

## Rules

1. **Marked throwaway**: name it so a reader sees it is a prototype, next to the code it informs.
2. **One command to run**, or a file to open.
3. **In-memory state**, unless persistence is the question.
4. **No polish**: no tests, no abstractions, only what makes it runnable.
5. **Show the state** after every action or variant switch.
6. **Capture the answer**: record the verdict and the question it settled in the Spec's `## Notes` or a Decision, fold the validated decision into real code, and keep the prototype itself out of the main branch.
