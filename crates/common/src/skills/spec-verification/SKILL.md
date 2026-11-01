---
name: spec-verification
description: Bind a Workflow to the approved Spec revisions it implements and check the result against their acceptance criteria. Use when building a Workflow in a Project with approved Specs, and when a Run fails a Spec criterion or raises Spec drift.
metadata:
  author: RushDino
  version: "1"
  audience: main
allowed-tools: read bash
---

# Spec verification

A Workflow that implements a Spec declares it, covers its criteria, and is verified against them. Admission enforces the shape; this skill is how to pass it on the first try.

## Bind the Workflow

1. `rushdino project spec get --project <id> <slug> --json` each Spec the request touches and note its approved revision number and criteria ids.
2. In the Workflow graph, list each one under `specs`: `{"slug": "login", "revision": 2, "outOfScope": ["AC-3"]}`. `outOfScope` names the criteria this Workflow deliberately leaves alone.
3. Give each node the criteria it delivers in `covers`: `["login#AC-1"]`. Every criterion of a bound revision is covered by a node or listed out of scope.

The Verifier then scores each covered criterion, word for word, next to the Workflow's own `criteria`.

## When admission refuses

- **Stale revision**: the Spec was revised; re-read it and bind the approved number.
- **Uncovered criterion**: add it to a node's `covers`, or to `outOfScope` when the request truly excludes it and say so in your reply.
- **Unknown criterion**: the id is not in that revision; re-read it.

## When a criterion fails

A failed Spec criterion raises Spec drift on the Spec, counted per criterion. Decide which side is wrong:

- **The output is wrong**: fix the work and run again against the same revision.
- **The Spec is wrong or outdated**: the operator's intent moved. Draft a new revision with `spec-authoring` and run again once it is approved.

Report which one you chose and why. Repeated drift on one criterion without a new revision is a signal to raise with the operator.
