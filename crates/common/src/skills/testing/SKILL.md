---
name: testing
description: Write tests that prove behaviour through public seams, test first. Use when building a feature or fixing a bug with tests, when deciding where tests belong, or when asked for red-green-refactor or integration and end-to-end tests.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills tdd
allowed-tools: read write edit glob grep bash
---

# Testing

Tests verify behaviour through public interfaces. A good test reads like a Spec criterion ("an idle session expires after 30 minutes") and survives any refactor that keeps the behaviour.

## Seams

A **seam** is the public boundary you observe behaviour at. Before writing a test, name the seams under test and confirm them with whoever owns the work; prefer the highest seam that reaches the behaviour, and the fewest seams overall. The project's own conventions (an E2E-first rule, a test layout) override these defaults. Use `codebase-design` for the vocabulary when the seam itself is in question.

## The loop

- **Red before green.** Write one failing test, watch it fail for the right reason, then write only enough code to pass it.
- **Vertical slices.** One seam, one test, one minimal implementation per cycle. Each test is a tracer bullet that responds to what the last cycle taught you.
- **Refactor after green**, in review, never mid-cycle.

## Anti-patterns

- **Implementation-coupled**: mocks internal collaborators, tests private functions, or checks a side channel (querying the database instead of the interface). It breaks on refactors that keep behaviour.
- **Tautological**: the expected value is recomputed the way the code computes it, so the test passes by construction. Expected values come from an independent source: a literal, a worked example, the Spec.
- **Horizontal slicing**: all tests first, then all code. It tests the imagined shape instead of the behaviour.

Mock only at system boundaries you do not own (network, clock, third-party services), and prefer a recorded fake at that boundary to a mock of your own code.

## Evidence

When the work needs proof, have the test leave a repeatable artifact: the inputs, the observed outputs, and the command that replays it.
