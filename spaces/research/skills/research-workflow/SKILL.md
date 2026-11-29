---
name: research-workflow
description: "Handle a Research experiment as Main: work on its branch, run or delegate its command, and record runs, metrics and papers."
allowed-tools: message_agent research_space read glob grep bash send_user
---

# Research Experiment Workflow

Read the operator's request and the Research Experiment header: experiment id, project folder, branch, parent branch, hypothesis, command and the project's primary metric. Every turn in the experiment, including teammate turns, can write only inside the project folder, temp directories and known package caches. Follow the project's own conventions in files such as `AGENTS.md` and `README`.

Default Research team (auto-registered while `research` is enabled): `research-lead` (**Research Lead**, Space Lead), `research-experimenter` (**Experimenter**), `research-scout` (**Literature Scout**), and `research-writer` (**Academic Writer**). Delegate experiment coordination to `research-lead`, command runs to `research-experimenter`, paper lookups to `research-scout`, and manuscript/report drafting to `research-writer` when helpful.

1. If the header names a branch, check it out in the project folder before changing anything (`git checkout <branch>`). Commit the experiment's changes on that branch only.
2. Set the status in-process with `research_space` (`action: "update_experiment"`, `id: "<id>"`, `status: "running"`). Refine `hypothesis` or `command` when the operator asks.
3. Run the command yourself or brief a teammate with `message_agent` (ownership, what to run, the proof to return). When a run starts, record it with `research_space` (`action: "create_run"`, `experiment_id: "<id>"`, `label: "r-<n>"`, `backend: "local"`, `status: "running"`, `total: <n>`). As results arrive, update it with `research_space` (`action: "update_run"`, `id: "<run_id>"`, `done`, `metrics`, `series`, `status`). Record the primary metric as a percentage under its name, plus any other metric that matters.
4. Record each paper that supports or refutes the hypothesis with `research_space` (`action: "create_paper"`, `project_id: "<project_id>"`, `experiment_id: "<id>"`, `title`, `source`, `url`, `quote`).
5. Finish with `research_space` (`action: "update_experiment"`, `id: "<id>"`, `status: "done"`, `summary: "..."`), or `status: "failed"` with what went wrong. Report once to the operator: the result against the hypothesis, the comparison with the parent experiment, and a suggested next experiment.
