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
2. **Orient.** Read the Glossary terms and the Decisions in the area (`rushdino knowledge search` in `bash`), then find the code before reading it:
   - `rushdino repo status --dir <folder>` shows the branch, what is already changed (not yours to undo) and recent commits.
   - `rushdino repo map --dir <folder> --query "<words from the task>"` outlines the folder within a token budget: folders with file counts, then the most relevant files with their functions, types and methods and line numbers. Raise `--budget` or point `--dir` at a subfolder when the map says files were left out.
   - `rushdino repo symbol <name> --refs --dir <folder>` lists where a function or type is defined and every use, as `path:line` with the line; `Type::method` narrows to one type. Check the uses before changing a signature.
   - Then `read` only the files and line ranges these point at (`offset` and `limit`). Match the surrounding code's naming, idiom and comment density.
3. **Find the checks.** Run `rushdino project checks --dir <folder> --json` in `bash` before the first change. Commands from the repository's own instructions (`origin: instructions`) are the ones to use; otherwise use the detected ones. Each runs in its `cwd`. If nothing is found, look for a CI file or ask whoever assigned the work.
4. **Build in vertical slices.** One criterion at a time through every layer it needs, each slice proven by a test at an agreed seam (`testing`). After each slice run the `fast` checks (format, type check, lint, focused tests); run the `full` ones once at the end. After a change the runtime names the folder's fast checks once: run them.
5. **Fix failures from the output.** Read the first error and its `file:line`, fix the cause, and re-run the same check before moving on; a long output keeps its error lines, so look there before re-running with a filter. Do not silence a check (skipping tests, `#[allow]`, `--no-verify`, loosening a lint) unless the brief says so. Give a check a `timeoutSeconds` that fits a full build.
   **Run it when a check cannot show it.** A dev server, watcher or long test run goes in the background, never `&` or `nohup` in `bash` (its process group is killed when the call ends):
   - `rushdino process start --name dev --dir <folder> -- npm run dev` starts it under the same fence and risk check as `bash`; a quoted single argument is run as one shell line.
   - `rushdino process wait dev --for-output "ready|listening on" --timeout 120` blocks until a line matches; it exits 1 and prints the last lines when the process dies or the time runs out.
   - Probe it from `bash` (`curl -fsS http://127.0.0.1:<port>/health`), then read output with `rushdino process logs dev --tail 50`, `--grep "error|panic"`, or `--since <next>` for what came after an earlier read.
   - `rushdino process stop dev` before you report, and for every process you started; `rushdino process list` shows what is still running. A process stops by itself after 4 hours (`--max-lifetime <secs>`), when its conversation is reset, on the kill switch and when the server stops.
6. **Review.** Run `code-review` against the starting point, fix what it finds, and re-run the checks.
7. **Report.** Code work is done only when its checks ran and passed, or a failure is explained (pre-existing, or the environment cannot run it, with the command and the error line). For each criterion: delivered, with the evidence (test name, command and its result), or not delivered and why. Name the checks you ran. List anything you changed outside the brief.

Work that changes a criterion's meaning is a Spec change, not an implementation detail: stop and return it to the PM, who revises the Spec. Commit only to the branch you were told to use, and push or open a PR only when the operator asked.

