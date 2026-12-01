---
title: "Research"
description: "The Research Space: experiment projects, one git branch per experiment, and runs, metrics and papers that the research team records."
---

`research` is a bundled Space (`builtin:research`) for running experiments with the bot team. A project is a folder; each experiment in it is a git branch that grows from another experiment, with a hypothesis and the command that tests it. Main runs each turn of an experiment in the project folder; the bots run the command themselves and record what came back: runs, metrics and the papers that support the hypothesis.

<Info>**Status:** Built (`spaces/research/` package, `/api/spaces/research/*`, `rushdino research`, `research-workflow` skill and the `/spaces/research` screen). Not built: remote compute backends, literature search, and suggested next actions in the feed.</Info>

## Rules

### Projects and experiments

- **A project is a folder.** A project is a name and one existing local folder, under the same folder rules as a [Build project](spaces.md): an absolute path (or `~/…`) to an existing directory, stored canonical, never the runtime home, inside it or one of its parents, nor the user's home folder or one of its parents. Only the operator adds, renames or removes a project; removing one never touches the folder. The Research Space keeps its own `research_projects` table and never reads Build's.
- **An experiment is a branch.** An experiment has a title, an optional parent experiment, a hypothesis, the command that tests it, a status and a summary. When the project folder is a repository's top level, creating an experiment creates its branch `orx/<slug>` from the parent's branch (the commit the folder has checked out for a root experiment) with `git branch`, never `git checkout`. The start point is the parent's `orx/` branch or `HEAD`, never a name read from the repository, so a branch a turn creates cannot reach git as an option: creating an experiment changes no file in the folder. In any other folder the experiment has no branch. Only the operator creates or deletes an experiment.
- **Statuses.** `planned` (just created), `running`, `done`, `failed` and `frozen` (kept as a fixed reference, such as a baseline). Bots and the operator set the status; an operator message to a `planned` experiment moves it to `running`.
- **One experiment at a time per project.** A project has one working tree, so the server refuses a new operator message with `409 experiment_busy` while another experiment in the same project is working: a run on its conversation is active, a teammate is working a task on its mission, or such a task waits for Main or an inbox-enabled teammate. A task left for a teammate who cannot take it never blocks. Creating an experiment with a first message checks this before anything is created. Steering the active run is allowed.

Why: a project is where the code and data live, and a branch is the cheapest record of what an experiment changed. Creating a branch without checking it out keeps the operator's working tree untouched until a turn starts; one active experiment per folder stops two teams from switching branches under each other.

### Turns

- **Main takes every request.** An operator message to an experiment starts Main on the experiment's conversation with `missionId = research-<id>` and the `research-workflow` skill. The prompt header names the experiment, project folder, branch, parent branch, hypothesis and command, so Main checks out the branch, runs or delegates the command and reports.
- **Bots in an experiment write only in its project folder.** Every turn on an experiment's mission runs with the project folder as its workspace and the [write fence](safety.md#write-fence) allowing writes only there, in the temp directories and in known package caches, exactly as for a Build Session. The mission is pinned when the turn starts and retired when the experiment or its project is removed, so a queued turn stops instead of running unfenced.
- **The server never runs the experiment's command.** The command is text for the team. The screen's Run button only sends Main a message asking it to run that command.

Why: the experiment's command is code from the project folder; it runs only inside a fenced bot turn, never in the server, which runs outside the fence.

### Runs, metrics and papers

- **Bots record runs.** A run belongs to one experiment and has a label (such as `r-0412`), a backend label (`local`, `ssh`, `modal` or any short name the bot reports), a status (`queued`, `running`, `done`, `failed`, `oom`, `cancelled`), sessions done and total, a map of named numeric metrics, and a series of the primary metric per session. The server stores what the bot reports; it starts, watches and stops no compute itself.
- **The primary metric.** Each project names one metric as primary (default `success`, a percentage). An experiment's metrics are those of its latest run that has any. Each metric tile shows its delta against the parent experiment's metrics. The chart plots the primary-metric series of the experiment's latest run, and the comparison shows every experiment in the project with a value for the primary metric, highest first.
- **Bots record papers.** A paper belongs to a project and optionally to one experiment, with a title, a source line (such as `arXiv 2026`), an optional `https://` or `http://` link and an optional supporting quote. The Literature tab lists the project's papers; the inspector's Evidence lists the experiment's. Finding papers is the bots' work with their own tools.
- **Compute** lists the project's runs that are `queued` or `running`; the tab shows their count live.
- **Writes go through `research_space`, not query functions.** Bots record runs and papers, update experiments, and clean up experiments or papers (`delete_experiment`, `delete_paper`) in-process via `research_space` (registered while `research` is enabled). `/api/spaces/research/*` and `rushdino research …` are Operator-only; Main's query functions only read.

Why: runs execute in the bots' own fenced shells or on machines the bots reach with their own tools, so the Space records results instead of owning compute; connecting Modal or SSH from the server would put credentials and remote execution outside the fence.

### Screen

- **`/spaces/research`** shows, left to right: the Projects list (each with its experiment count), the selected project's experiment tree (each with its branch, a lock on `frozen` ones) and the project tabs Compare runs, Literature and Compute; the selected experiment's team feed, with the operator's messages, Main's replies, team messages on its mission, a live comparison card while a run is active, and a composer that sends to Main and steers its active run; and the Experiment inspector with status, branch and parent branch, hypothesis, command, metric tiles with deltas, the latest run's primary metric over sessions, the Runs table (run, backend, status, primary metric) and Evidence. The New child button creates an experiment whose parent is the selected one.
- **Desktop page.** The desktop app has the same screen, calling the same routes; see [Desktop app Spaces](web-app.md).
- **Fresh while open.** Bots record runs and papers outside the conversation, so the open screen re-reads the project and the selected experiment every 10 seconds, besides refreshing on every conversation event.
- **Default Research team.** Installing `research` seeds its Space Lead `research-lead` (`Research Lead`) along with `research-experimenter` (`Experimenter`), `research-scout` (`Literature Scout`), and `research-writer` (`Academic Writer`) into SQLite `bots` (skipping existing IDs), alongside any custom teammates the operator creates or attaches to `research`. Main can hand experiment execution, literature checks, paper writing, or multi-step coordination to `research-lead` and the Research team.

## Code

| Path | Holds |
| --- | --- |
| `spaces/research/` | The bundled package: `space.toml` (screen and query functions), migrations and the `research-workflow` skill |
| `crates/server/src/spaces/research/` | Research Space domain queries, experiments, runs, and papers |
| `crates/server/src/agent_tools/` | The in-process `research_space` tool adapter (`space:research:ops`) |
| `crates/server/src/routes/research_space.rs` | `/api/spaces/research/*` HTTP handlers |
| `crates/cli/src/commands/research.rs` | `rushdino research` Operator CLI commands |
| `web/src/features/research/` | The `/spaces/research` screen |
| `crates/desktop/src/views/spaces/research/`, `crates/desktop/src/models/space_research.rs` | The desktop app's Research page and its rules |
