---
name: spec-authoring
description: Write or revise a Spec draft and submit it for the operator's approval with `rushdino project spec`. Use after spec-grilling settles a request, when a significant change alters an approved Spec's goal, scope or acceptance criteria, or when the operator requests changes to a submitted revision.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  audience: main
  source: mattpocock/skills to-spec
allowed-tools: read edit bash
---

# Spec authoring

A Spec says **what** a feature or area must do; a Playbook or Workflow says how. Only its approved revision binds work, and the operator approves every revision.

## When a revision is needed

A request needs a new revision when it changes the Spec's goal, its scope, or any acceptance criterion. Wording fixes that change none of them do not. When unsure, treat it as a revision and say why.

## When the area is gone

A request that removes a feature or area entirely is not a revision. Ask the operator to retire the Spec from the Project's Specs; a retired Spec stays readable under `specs/retired/` and no longer binds work. `rushdino project spec draft` refuses drafts on a retired Spec until the operator reinstates it.

## Write the draft

1. `rushdino project spec get --project <id> <slug> --json`. If a revision is open, continue it; a Spec has one open revision at a time. If the last decision was "request changes", its note is your brief.
2. Write the full Markdown to a file and run `rushdino project spec draft --project <id> <slug> --file <md> --json` (`--title` only for a new Spec); to change it, edit your file and run `draft` again.
3. Use this shape. The four `##` sections are required.

```markdown
# <Title>

## Goal
The outcome, from the operator's point of view, in one or two sentences.

## Scope
What is in, and what is explicitly out.

## Acceptance criteria
- AC-1: <one observable, checkable condition>
- AC-2: ...

## Open questions
- [x] <question>: <answer and who gave it>

## Notes
Constraints, linked Decisions and research notes by path.
```

Criteria rules:

- Each criterion is observable by a Verifier reading the output: a behaviour, a value, a file, a message. Replace "fast" or "user-friendly" with the measurable condition the operator gave.
- Criterion ids are stable. Keep every existing `AC-n` that still holds, give a new criterion the next unused number, and never reuse a removed number: Workflows and Spec drift refer to these ids.
- Use Glossary terms exactly.

## Submit

`rushdino project spec submit --project <id> <slug>` refuses a draft with a missing section, a duplicate id, or an unchecked open question. Resolve each refusal (unchecked questions go back to `spec-grilling`) and submit again. Then tell the operator the revision awaits their approval in the Project's Specs, and summarise what changed against the approved revision.

Work that the revision changes waits for approval; work that only reads the approved revision may continue.
