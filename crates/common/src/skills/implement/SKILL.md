---
name: implement
description: Implement a piece of work in a repository against its approved Spec revision or brief. Use when asked to build, change or fix code, and when a Workflow node or delegation hands you implementation work.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills implement
allowed-tools: read write edit glob grep bash
---

# Implement

1. **Pin the contract.** Read the approved Spec revision and the criteria you were given (`rushdino project spec get --project <id> <slug> --json` in `bash`, or the brief). Each criterion you deliver is your definition of done. Without a Spec or brief, restate the request as checkable criteria and confirm them with whoever assigned the work before writing code.
2. **Orient.** Read the Glossary terms and the Decisions in the area (`rushdino knowledge search` in `bash`), then the code around the change. Match the surrounding code's naming, idiom and comment density.
3. **Build in vertical slices.** One criterion at a time through every layer it needs, each slice proven by a test at an agreed seam (`testing`). Run the type check and the tests you touched after each slice; run the full check suite once at the end.
4. **Review.** Run `code-review` against the starting point, fix what it finds, and re-run the checks.
5. **Report.** For each criterion: delivered, with the evidence (test name, command output), or not delivered and why. List anything you changed outside the brief.

Work that changes a criterion's meaning is a Spec change, not an implementation detail: stop and return it to the PM, who revises the Spec. Commit only to the branch you were told to use, and push or open a PR only when the operator asked.

For a large change, `rushdino session code --claude-code|--opencode|--pi --task "..." --dir <repository> --json` runs a local coding agent in the repository and waits for it (give the `bash` call a long `timeoutSeconds`; `--resume <sessionId>` continues it); hand it the Spec path, the criteria and the checks to run, then review its diff as your own.
