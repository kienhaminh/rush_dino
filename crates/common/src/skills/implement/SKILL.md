---
name: implement
description: Implement a piece of work in a repository against its brief. Use when asked to build, change or fix code, and when a delegation hands you implementation work.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills implement
allowed-tools: read write edit glob grep bash background_process
---

# Implement

1. **Pin the contract.** Read the brief: the request and the Done-when criteria you were given. Each criterion you deliver is your definition of done. Without criteria, restate the request as checkable criteria and confirm them with whoever assigned the work before writing code.
2. **Orient.** Read the Glossary terms and the Decisions in the area, then find the code with `glob` and `grep` before reading it: `read` only the files and line ranges they point at (`offset` and `limit`). Check `git status` for what is already changed (not yours to undo) and the uses of a function or type before changing its signature. Match the surrounding code's naming, idiom and comment density.
3. **Find the checks.** Take the format, type-check, lint and test commands from the repository's own instructions (AGENTS.md, CONTRIBUTING, CI files); if none name them, derive them from its manifests or ask whoever assigned the work. Run each from the folder it belongs to.
4. **Build in vertical slices.** One criterion at a time through every layer it needs, each slice proven by a test at an agreed seam (`testing`). After each slice run the fast checks (format, type check, lint, focused tests); run the full ones once at the end.
5. **Fix failures from the output.** Read the first error and its `file:line`, fix the cause, and re-run the same check before moving on; a long output keeps its error lines, so look there before re-running with a filter. Do not silence a check (skipping tests, `#[allow]`, `--no-verify`, loosening a lint) unless the brief says so. Give a check a `timeoutSeconds` that fits a full build.
   **Run it when a check cannot show it.** A dev server, watcher or long test run goes through `background_process`, never `&` or `nohup` in `bash` (its process group is killed when the call ends):
   - `background_process` (`action: "start"`, `name: "dev"`, `dir: "<folder>"`, `command: "npm run dev"`) starts it under the same fence and risk check as `bash`.
   - `background_process` (`action: "wait"`, `id: "dev"`, `for_output: "ready|listening on"`, `timeout_secs: 120`) blocks until a line matches or returns output/exit state if it stops.
   - Probe it from `bash` (`curl -fsS http://127.0.0.1:<port>/health`), then read output with `background_process` (`action: "logs"`, `id: "dev"`, `tail: 50`, optional `grep` or `since`).
   - `background_process` (`action: "stop"`, `id: "dev"`) before you report, and for every process you started; `action: "list"` shows what is still running. A process stops by itself after 4 hours (`max_lifetime_secs`), when its conversation is reset or when the server stops.
6. **Review.** Run `code-review` against the starting point, fix what it finds, and re-run the checks.
7. **Report.** Code work is done only when its checks ran and passed, or a failure is explained (pre-existing, or the environment cannot run it, with the command and the error line). For each criterion: delivered, with the evidence (test name, command and its result), or not delivered and why. Name the checks you ran. List anything you changed outside the brief.

Work that changes a criterion's meaning is a change to the brief, not an implementation detail: stop and return it to whoever assigned the work. Commit only to the branch you were told to use, and push or open a PR only when the operator asked.
