---
name: code-review
description: Review changes since a fixed point on two separate axes, Standards and Brief. Use when asked to review a branch, a diff, a PR or work in progress, and at the end of implementation work.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills code-review
allowed-tools: bash read glob grep message_agent
---

# Code review

Two axes, reported separately: **Standards** (does the code follow this repository's documented standards?) and **Brief** (does it do what the brief and its criteria asked?). Code can pass one and fail the other; merging them lets one mask the other.

## 1. Pin the fixed point

Use the commit, branch or tag you were given; ask if none was. Check it resolves (`git rev-parse`) and that `git diff <fixed-point>...HEAD` is non-empty, and note `git log <fixed-point>..HEAD --oneline`. For work in progress, `git status` and `git diff [--staged]` list and show the changes. When a hunk changes a function or type, `grep` for its callers to check they still fit.

## 2. Gather both sources

- **Brief**: the request and its Done-when criteria (the Task's criteria). If there is none, the Brief axis reports "no brief available".
- **Standards**: the repository's own documents (AGENTS.md, CONTRIBUTING, coding standards), plus the smell baseline below. A documented standard always overrides the baseline.
- **Checks**: run the commands the repository's own instructions name for format, type check, lint and tests, fast ones first, each in the folder it belongs to. A failing check is a Standards finding with its first error line; a check that cannot run is reported as unverified, not passed.

## 3. Review each axis

When another agent is available, message (`message_agent`) one axis to it so the two stay independent; otherwise do Standards first and write its report before reading the brief.

- **Standards**: per hunk, every breach of a documented standard (cite the file and rule) and every baseline smell (name it, quote the hunk). Smells are judgement calls, never hard violations. Skip what tooling enforces.
- **Brief**: criteria missing or partial; behaviour nobody asked for; criteria that look implemented but wrong. Quote the criterion for each.

Smell baseline: mysterious name; duplicated code; feature envy; data clumps; primitive obsession; repeated switches; shotgun surgery; divergent change; speculative generality; message chains; middle man; refused bequest.

## 4. Report

Two sections, `## Standards` and `## Brief`, each under 400 words, not merged or re-ranked. End with one line: findings per axis and the worst finding within each.
