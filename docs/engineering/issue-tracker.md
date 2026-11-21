---
title: "Issue tracker: GitHub"
---

Engineering issues and specs live in [kienhaminh/rush_dino](https://github.com/kienhaminh/rush_dino/issues). Run `gh` from this checkout; elsewhere, pass `--repo kienhaminh/rush_dino`. Supporting drafts live in `.scratch/<feature>/` and link to their published issues.

Read-only audits and implementation requests do not authorize tracker writes. Create, edit, assign, label, comment on or close issues only when the user requests that operation or invokes a workflow that explicitly includes it; otherwise prepare the proposed change locally and ask before publishing.

## Conventions

Write multiline Markdown to a file and use `--body-file`, preserving newlines.

| Operation | Command |
| --- | --- |
| Create | `gh issue create --title "..." --body-file <body.md>` |
| Read | `gh issue view <number> --comments`; include labels when filtering JSON |
| List | `gh issue list --state open --json number,title,body,labels,comments`, narrowed by label/state |
| Comment | `gh issue comment <number> --body-file <comment.md>` |
| Label | `gh issue edit <number> --add-label "..." --remove-label "..."` |
| Close | `gh issue close <number> --comment "..."` |

Use [triage labels](triage-labels.md). Issues and PRs share a number space: resolve a bare `#42` with `gh pr view 42`, falling back to `gh issue view 42`.

## Pull requests as a triage surface

**PRs as a request surface: no.** `/triage` reads this flag.

## When a skill says "publish to the issue tracker"

Create a GitHub issue using the conventions above.

## When a skill says "fetch the relevant ticket"

Read the issue and its comments.

## Wayfinding operations

`/wayfinder` uses a **map** issue with **child** tickets.

- **Map:** label `wayfinder:map`; body contains Notes, Decisions-so-far, and Fog.
- **Child:** link through GitHub sub-issues. If unavailable, put the child in the map's task list and `Part of #<map>` in the child. Label `wayfinder:<type>`: `research`, `prototype`, `grilling`, or `task`.
- **Dependencies:** use GitHub's native issue dependencies:

  ```sh
  gh api --method POST repos/<owner>/<repo>/issues/<child>/dependencies/blocked_by -F issue_id=<blocker-db-id>
  ```

  Obtain the numeric database ID with `gh api repos/<owner>/<repo>/issues/<n> --jq .id`, not the issue number or `node_id`. `issue_dependencies_summary.blocked_by` counts open blockers. If dependencies are unavailable, use `Blocked by: #<n>, #<n>` in the child; all blockers must be closed before work starts.
- **Frontier:** select the first open, unassigned child in map order with no open blocker. Scope the query to the map's sub-issues or task list.
- **Claim:** assign the ticket to the driving developer with `gh issue edit <n> --add-assignee @me`; this is the session's first write.
- **Resolve:** comment with the answer, close the child, and add a concise result and link to the map's Decisions-so-far.
