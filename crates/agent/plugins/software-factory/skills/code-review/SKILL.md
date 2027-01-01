---
name: code-review
description: Review a code diff or pull request for correctness, regressions and missing coverage.
metadata:
  category: coding
---

# Code Review

Identify the requested base and scope. Read changed behavior in context, including callers, error handling, compatibility and tests. Trace each suspected regression with a concrete input. Check existing guards and tests for evidence that disproves it.

Lead with findings in severity order. Give file and line, trigger, user impact and a focused correction. If no issue survives review, say so and identify remaining coverage gaps. Respect read-only review requests.
