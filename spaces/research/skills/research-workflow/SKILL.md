---
name: research-workflow
description: "Handle a Research experiment as Main: work on its branch, run or delegate its command, and record runs, metrics and papers."
allowed-tools: message_agent read glob grep bash send_user
---

# Research Experiment Workflow

Read the operator's request and the Research Experiment header: experiment id, project folder, branch, parent branch, hypothesis, command and the project's primary metric. Every turn in the experiment, including teammate turns, can write only inside the project folder, temp directories and known package caches. Follow the project's own conventions in files such as `AGENTS.md` and `README`.

1. If the header names a branch, check it out in the project folder before changing anything (`git checkout <branch>`). Commit the experiment's changes on that branch only.
2. Set the status with `rushdino research update <id> --status running`. Refine the hypothesis or command when the operator asks, with `--hypothesis` and `--command`.
3. Run the command yourself or brief a teammate with `message_agent` (ownership, what to run, the proof to return). When a run starts, record it with `rushdino research run add <id> --label r-<n> --backend <local|ssh|modal|...> --status running --total <sessions>`. As results arrive, update it with `rushdino research run update <run_id> --done <n> --metric <name>=<value> --series <v1,v2,...> --status <status>`. Record the primary metric as a percentage under its name, plus any other metric that matters.
4. Record each paper that supports or refutes the hypothesis with `rushdino research paper add <project_id> --experiment <id> --title "..." --source "arXiv 2026" --url <https link> --quote "..."`.
5. Finish with `rushdino research update <id> --status done --summary "..."`, or `failed` with what went wrong. Report once to the operator: the result against the hypothesis, the comparison with the parent experiment, and a suggested next experiment.
