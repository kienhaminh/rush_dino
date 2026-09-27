---
name: writing
description: Write documents agents consume, such as skills, Specs, briefs, agent prompts and AGENTS.md files, so every run takes the same path. Use when creating or editing any of them.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills writing-for-agents
allowed-tools: read write edit
---

# Writing for agents

## Pointers

A skill description, a Glossary line or an index entry is a **pointer**: always loaded, it names material and the condition for reaching it. Its wording decides when the material is reached. Front-load the leading word, give one trigger per distinct case, and cut identity the body already carries. Every word of an always-loaded pointer is paid on every turn.

## Hierarchy

A document mixes **steps** (what to do, in order) and **reference** (rules and facts consulted on demand). Keep the steps at the top. Move reference that only some cases need into a separate file behind a pointer, and keep a concept's definition, rules and caveats together under one heading.

## Completion criteria

End every step on a condition the agent can check: "every criterion has a covering node" rather than "the plan looks complete". Demanding, checkable criteria drive the legwork; vague ones invite stopping early.

## Leading words

A single well-known word (_tight_, _red_, _frontier_) anchors a behaviour in fewer tokens than a sentence. Repeat the word, never the explanation. State the behaviour you want; a prohibition makes the forbidden behaviour more likely, so use one only as a hard guardrail paired with the positive target.

## Pruning

- One meaning, one place. Point to the source instead of copying it.
- Leave out what the environment already says (config files, `--help`, the directory tree); write the unwritten convention and the reason behind it.
- Delete each sentence that changes nothing against the model's default behaviour, and each line that went stale.

## For Skills

Follow the Agent Skills format: `name` matching the folder, a `description` that says what the skill does and when to use it, optional `license`, `compatibility`, `metadata` and space-separated `allowed-tools`. Keep `SKILL.md` under 500 lines and name other skills by their `name`.
