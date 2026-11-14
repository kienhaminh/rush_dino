# Tasks, Workflows and Environments (retired)

Retired by ADR 0102: Tasks, Task Preparation, Workflows (saved definitions, script and adaptive Workflows, runs, graph, validators, dispatcher), cron Workflow/Task targets and runnable Environments are deleted, not moved into a Space. Migrations `20261114090000_drop_work_orchestration.sql` and `20261114110000_drop_environments.sql` drop their tables. The list keeps their ADR numbers findable; none describes shipped behavior.

| ADR | Former decision |
| --- | --- |
| 0002, 0028 | Tasks and Workflow execution |
| 0024 | Typed graph contracts and execution identities |
| 0029 | Workflows are fixed or adaptive script processes |
| 0036 | Script graphs are the only executable Workflow graphs |
| 0039 | Runnable Environments: worktree, services, local URL, handoff |
| 0065 | A Task can start from an idea and is prepared before execution |
| 0076 | Scheduled Workflows run as Tasks |
| 0079 | One Workflow performs a Task |
| 0084 | Saved Workflows are fixed plans |
| 0085 | Deleting Tasks and Workflows |
| 0086 | A Task is a brief: what to deliver, never how |

Command tasks (`exec.*`, `execution.*`, `files.*`, `artifact.*`, verification checks) and the Supervisor that ran them were deleted with Projects (`20261114120000_drop_projects.sql`).
