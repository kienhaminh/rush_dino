---
name: implement
description: Implement a piece of work in a repository against its brief. Use when asked to build, change or fix code, and when a delegation hands you implementation work.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills implement
allowed-tools: read write edit glob grep bash
---

# Implement

1. **Pin the contract.** Read the brief: the request and the Done-when criteria you were given. Each criterion you deliver is your definition of done. Without criteria, restate the request as checkable criteria and confirm them with whoever assigned the work before writing code.
2. **Orient.** Read the Glossary terms and the Decisions in the area, then find the code with `glob` and `grep` before reading it: `read` only the files and line ranges they point at (`offset` and `limit`). Check `git status` for what is already changed (not yours to undo) and the uses of a function or type before changing its signature. Match the surrounding code's naming, idiom and comment density.
3. **Find the checks.** Take the format, type-check, lint and test commands from the repository's own instructions (AGENTS.md, CONTRIBUTING, CI files); if none name them, derive them from its manifests or ask whoever assigned the work. Run each from the folder it belongs to.
4. **Build in vertical slices.** One criterion at a time through every layer it needs, each slice proven by a test at an agreed seam (`testing`). After each slice run the fast checks (format, type check, lint, focused tests); run the full ones once at the end.
5. **Fix failures from the output.** Read the first error and its `file:line`, fix the cause, and re-run the same check before moving on; a long output keeps its error lines, so look there before re-running with a filter. Do not silence a check (skipping tests, `#[allow]`, `--no-verify`, loosening a lint) unless the brief says so. Give a check a `timeoutSeconds` that fits a full build.
   **Run it when a check cannot show it.** A dev server, watcher or long test run goes in the background, never `&` or `nohup` in `bash` (its process group is killed when the call ends):
   - `rushdino process start --name dev --dir <folder> -- npm run dev` starts it under the same fence and risk check as `bash`; a quoted single argument is run as one shell line.
   - `rushdino process wait dev --for-output "ready|listening on" --timeout 120` blocks until a line matches; it exits 1 and prints the last lines when the process dies or the time runs out.
   - Probe it from `bash` (`curl -fsS http://127.0.0.1:<port>/health`), then read output with `rushdino process logs dev --tail 50`, `--grep "error|panic"`, or `--since <next>` for what came after an earlier read.
   - `rushdino process stop dev` before you report, and for every process you started; `rushdino process list` shows what is still running. A process stops by itself after 4 hours (`--max-lifetime <secs>`), when its conversation is reset or when the server stops.
6. **Review.** Run `code-review` against the starting point, fix what it finds, and re-run the checks.
7. **Report.** Code work is done only when its checks ran and passed, or a failure is explained (pre-existing, or the environment cannot run it, with the command and the error line). For each criterion: delivered, with the evidence (test name, command and its result), or not delivered and why. Name the checks you ran. List anything you changed outside the brief.

Work that changes a criterion's meaning is a change to the brief, not an implementation detail: stop and return it to whoever assigned the work. Commit only to the branch you were told to use, and push or open a PR only when the operator asked.
