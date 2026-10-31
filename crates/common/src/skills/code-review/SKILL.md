---
name: code-review
description: Review changes since a fixed point on two separate axes, Standards and Spec. Use when asked to review a branch, a diff, a PR or work in progress, and at the end of implementation work.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills code-review
allowed-tools: bash read glob grep delegate
---

# Code review

Two axes, reported separately: **Standards** (does the code follow this repository's documented standards?) and **Spec** (does it do what the approved Spec revision or brief asked?). Code can pass one and fail the other; merging them lets one mask the other.

## 1. Pin the fixed point

Use the commit, branch or tag you were given; ask if none was. Check it resolves (`git rev-parse`) and that `git diff <fixed-point>...HEAD` is non-empty, and note `git log <fixed-point>..HEAD --oneline`. For work in progress, `rushdino repo status --dir <folder>` lists the staged, unstaged and untracked files with a diff stat, and `rushdino repo diff [<path>] [--staged]` shows a bounded diff. When a hunk changes a function or type, `rushdino repo symbol <name> --refs` lists its callers to check they still fit.

## 2. Gather both sources

- **Spec**: the approved Spec revision and criteria the work covers (`rushdino project spec get --project <id> <slug> --json`), or the brief. If there is none, the Spec axis reports "no spec available".
- **Standards**: the repository's own documents (AGENTS.md, CONTRIBUTING, coding standards), plus the smell baseline below. A documented standard always overrides the baseline.
- **Checks**: run the commands `rushdino project checks --dir <folder> --json` lists, fast ones first, each in its `cwd`. A failing check is a Standards finding with its first error line; a check that cannot run is reported as unverified, not passed.

## 3. Review each axis

When another agent is available, `delegate` one axis to it so the two stay independent; otherwise do Standards first and write its report before reading the Spec.

- **Standards**: per hunk, every breach of a documented standard (cite the file and rule) and every baseline smell (name it, quote the hunk). Smells are judgement calls, never hard violations. Skip what tooling enforces.
- **Spec**: criteria missing or partial; behaviour nobody asked for; criteria that look implemented but wrong. Quote the criterion id for each.

Smell baseline: mysterious name; duplicated code; feature envy; data clumps; primitive obsession; repeated switches; shotgun surgery; divergent change; speculative generality; message chains; middle man; refused bequest.

## 4. Report

Two sections, `## Standards` and `## Spec`, each under 400 words, not merged or re-ranked. End with one line: findings per axis and the worst finding within each.
