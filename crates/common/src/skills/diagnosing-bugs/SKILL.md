---
name: diagnosing-bugs
description: Diagnosis loop for hard bugs and performance regressions. Use when something is reported broken, throwing, failing, flaky or slow, or when asked to debug or diagnose.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills diagnosing-bugs
allowed-tools: read write edit glob grep bash library_search
---

# Diagnosing bugs

Redact every secret you show (commands, logs, captured requests): write `<REDACTED>` in its place and keep credentials in the environment.

## 1. Build a feedback loop

**This is the skill.** With a **tight** pass/fail signal that goes **red** on this bug, the cause will fall out; without one, reading code will not save you. In rough order, try: a failing test at a seam that reaches the bug; an HTTP call against a running server; a CLI run diffed against a known-good output; a replayed captured payload; a throwaway harness around the one code path; a property loop of random inputs; a bisection script over commits or versions; a differential run of old against new.

Tighten it: faster (narrow scope, cache setup), sharper (assert the exact symptom), deterministic (pin time, seed randomness, isolate the filesystem). For flaky bugs, raise the reproduction rate until it is debuggable.

Done when you can name **one command you have already run** that drives the real code path, asserts the reported symptom, and gives the same verdict every run. If you cannot build one, stop and say what you tried, and ask for access, a captured artifact, or permission to instrument.

## 2. Reproduce and minimise

Confirm the loop shows the reported failure, not a nearby one. Then cut inputs, config and steps one at a time until every remaining piece is needed for the failure.

## 3. Hypothesise

Write 3-5 ranked, falsifiable hypotheses: "if X is the cause, changing Y makes the bug disappear". Show the list to whoever reported the bug before testing; they often re-rank it instantly. Proceed with your ranking if no answer comes.

## 4. Instrument

One probe per prediction, one variable at a time. Tag each debug log with a unique prefix such as `[DEBUG-a4f2]`. For performance, measure a baseline first and bisect; logs rarely find regressions.

## 5. Fix with a regression test

Turn the minimal repro into a failing test at a seam where the real bug pattern occurs, watch it fail, fix, watch it pass, then re-run the original loop. When no such seam exists, that is a finding: report it.

## 6. Clean up

The original loop is green, the regression test passes, every tagged log is gone (grep the prefix), throwaway harnesses are deleted, and the confirmed hypothesis is stated in the commit message or report.
