---
title: "Spaces"
sidebarTitle: "Overview"
description: "Modules that plug into the core through one contract: installed, switched on and off, and uninstalled cleanly."
---

A Space is a module for one kind of work. It brings its own tables, the query functions it offers Main, and its own teammates, skills and screens. It connects to the core through one contract. The core never imports a Space, and no Space imports another.

<Info>**Status:** Built (contract crate, folder-package loader/installer with declarative `[[screens]]`, bundled `build` catalog, Space ledger, lifecycle routes/CLI, `/api/spaces/build/*`, `rushdino build`, and `/spaces` + `/spaces/build` UIs). Not built: Shared records, remote registry discovery, and `music` itself.</Info>

## Rules

### Lifecycle

- **Install** runs the Space's migrations in order, each in its own transaction, and records it in `space_migrations(space_id, version, checksum)`. After each migration the core compares the schema before and after: every new table, index, trigger or view must be named `<id>_…`, and no core object may change. A migration may not write rows of any table outside `<id>_…`, the ledger included, and may not commit or roll back its own transaction. A migration that breaks this is rolled back, the install fails with the object it touched, and the Space stays off. Every object a migration creates is recorded in `space_objects(space_id, kind, name)`, and one a later migration drops is removed from it.
- **Upgrade** happens whenever a Space is on, at startup or when it is switched on: the core applies the migrations not yet in its ledger, under the same checks. On startup, RushDino also syncs newly bundled Space files (such as `space.toml`, bundled skills, and new migrations) into any already-installed bundled Space folder under `~/.rushdino/spaces/<id>/` without modifying existing migrations so `space_migrations` SHA-256 checksums stay intact. A Space that is off is upgraded when it is next switched on. A recorded migration whose checksum differs is refused, and that Space stays off.
- **The switch.** `[spaces] enabled` in `config.toml` lists the Spaces that are on. It is the operator's, never Main's to set, and applies live via `PATCH /api/config`, `POST /api/spaces/<id>/toggle`, or `rushdino space enable|disable`. Switching on a Space that is not installed installs it first. Off, a Space contributes nothing: its functions are unregistered, its teammates and skills leave the team, its screens are hidden, and its routes refuse. Its tables and ledger rows are kept. A Space that fails to install or breaks a rule for its functions, teammates or skills stays off, the config is still saved, and `GET /api/spaces` shows why in `error`. Switches and uninstalls run one at a time.
- **Uninstall** is an explicit operator action and needs the Space to be off. The core copies the database to `<db>.pre-uninstall-<id>-<timestamp>`, then in one transaction drops every object in `space_objects` for the Space (triggers, views and indexes before tables, with foreign keys checked only at commit so Space tables may reference each other) and deletes its `space_migrations` and `space_objects` rows. Afterwards the schema matches the one before install. If the drop fails, nothing is dropped and the copy is deleted.
- **A Space the binary does not list** is left alone: its ledger rows and tables are kept and ignored, never refused. It can be uninstalled only by a binary that lists it.
- **Two rules keep uninstall clean.** A Space never alters, renames or drops a core object, and no core table has a foreign key into a Space table. A Space's id is lowercase letters and digits, starts with a letter, and no core table name may start with `<id>_`.

### Query functions

- **A Space offers Main up to eight functions,** named `<id>_<name>`. They are registered as their own tool source, `space:<id>`, so an MCP reconcile never drops them and the operator's tool switches can still disable one.
- **They only read.** A function reads the Space's own `<id>_` tables through a read-only handle the contract gives it, and returns text. Writing belongs to the Space's own teammates.
- **They cost every chat turn,** because Main receives every tool on every request. That is why each Space is capped at eight and a Space that is off contributes none.
- **Their results are data, not instructions.** Content written by a model or another person reaches Main as a tool result, never as a system prompt.

### Skills and screens

- **No pre-built bots.** A Space does not bundle pre-installed bots; users and existing bots define whatever bots they want in SQLite `bots` cleanly.
- **Space-bundled skills** join the live skill catalog and prompts while their Space is on and cannot be overwritten or deleted as user skills. They vanish cleanly when the Space is off.
- **Space toggle UI.** The web app's `/spaces` screen manages installing, enabling, disabling, and uninstalling Space extensions, and enabled installed Spaces appear below the divider in the desktop outer rail (vanishing cleanly from the rail when disabled or uninstalled).

Why: keeping Space skills and screens tied to the live `[spaces]` switch ensures a disabled Space leaves zero active footprint in prompts or navigation while keeping the bot roster completely operator- and peer-bot-defined.

### The contract

- **`crates/space`** holds the `Space` trait (id, optional version, description, migrations, query functions, teammates, skills, screens) and the declarative folder-package loader/installer (`package.rs`). It depends on `common` and `agent`, never on `server`. A Space depends on the contract, the core on no Space, and no Space on another.
- **Zero pre-installed Spaces, with one-click built-in options.** RushDino starts with an empty Space list. Users install optional standalone Space packages (`~/.rushdino/spaces/<id>/`) on demand from a local directory, git URL (`https://`, `ssh://`, `git@`), or built-in catalog source (`builtin:build`) containing `space.toml`, `migrations/*.sql`, and optional `skills/<name>/SKILL.md` and `[[screens]]`. The bundled `build` Space lives in `spaces/build/` (formerly `coding`), exposes the `/spaces/build` screen, and is offered for one-click install on `/spaces`.
- **Routes and CLI.** `GET /api/spaces` lists each installed Space's id, optional version, description, whether it is installed in SQLite, whether it is on, its active screens, and the error that kept it off; it is an `Agent` route so bots (`rushdino space list`) can inspect enabled Spaces. `GET /api/spaces/catalog` lists bundled installable Space packages (such as `build` via `builtin:build`). `POST /api/spaces/install` installs a standalone package from `source` (local path, git URL, or `builtin:<id>`) into `~/.rushdino/spaces/<id>/` and enables it. `POST /api/spaces/<id>/toggle` switches a Space on or off in `config.toml` and live runtime, `POST /api/spaces/<id>/query` runs an enabled Space's read-only query function, and `POST /api/spaces/<id>/uninstall` drops its tables after a `VACUUM INTO` backup and removes its package folder (or reverts built-in Spaces to uninstalled); mutations remain operator-only. When enabled, `/api/spaces/build/*` powers project-first Build Space management (`build_repos`, `build_sessions`, `build_runs`), per-session git branches, starter Build team bootstrap, and `rushdino build` CLI (refusing with `409 space_disabled` when off).

### Build Space (`builtin:build`, v0.4.0)

- **A project is a folder.** A project is a name and one local folder: either an existing folder on this machine, or a GitHub repository (`https://github.com/<owner>/<repo>` or `git@github.com:<owner>/<repo>.git`) that RushDino clones with the operator's own `git` credentials into a folder the operator picks (by default `~/RushDino/<repo>`). A project has no instructions, bot roster, dispatch mode or execution mode; the repository's own files (`AGENTS.md`, `README`) carry its conventions.
  - `GET /api/spaces/build/repos` (`Agent`) lists projects. `POST /api/spaces/build/repos` (`Operator`) adds one from `path` or `url` (with optional `name` and, for a URL, `cloneInto`). `PATCH /api/spaces/build/repos/:id` (`Operator`) renames it and `DELETE` removes it without touching the folder.
  - **Only the operator adds a project.** A project folder becomes writable to the bots in its sessions, so registering one is a grant of write access. The folder must be an absolute path (or `~/…`) to an existing directory, is stored canonical, and may be neither the runtime home nor inside it nor one of its parents, nor the user's home folder or one of its parents. Only the operator creates a Build Session (`POST /api/spaces/build/sessions`), since its prompt starts Main with the operator's authority; bots read and update sessions.
- **Main takes every request.** A Build Session's prompt always starts Main on `session.conversationId` with `missionId = session.missionId` and the `build-workflow` skill. Main plans, splits the work across teammates with `message_agent` and `rushdino task` (`build:<sessionId>` labels), reviews their proof and reports. Whether to confirm a plan with the operator first is Main's judgment under the workflow skill, not a session setting.
- **Bots in a session write only in its project folder.** Every turn that belongs to a Build Session's mission (Main's turn and each teammate turn the mission reaches) runs with the project folder as its workspace: shell commands start there and the [write fence](safety.md#write-fence) allows writes only there, in the temp directories and in known package caches; the file tools refuse paths outside it. This holds under Full Access too. Reading elsewhere and the network stay open, as everywhere else; MCP servers run outside the fence, so an operator who connects a filesystem MCP server gives Build turns its reach. A turn a fenced turn starts stays on the same mission, and a mission whose session or project was removed stops instead of running unfenced. The server runs its own `git` commands in the folder (branch detection, the session branch) with the repository's hooks, fsmonitor and lazy fetches (`GIT_NO_LAZY_FETCH`, so a planted partial-clone remote cannot run a command) turned off, since the folder's turns can write `.git`.
- **The inspector reads the session branch from git; it never acts on it.** `GET /api/spaces/build/sessions/:id/git` (`Operator`) returns the session branch's **Changes**, from `git diff --numstat <base>...<branch>` in the project folder (commits on the branch since it left the base, not uncommitted edits), and, when the folder's `origin` is a GitHub repository and the [GitHub CLI](https://cli.github.com) `gh` is installed and signed in, the open or latest **Pull request** for the branch with its **Checks** and the latest **Review** from each reviewer, from `gh pr view <branch> --repo <owner>/<repo>`. Without a session branch, a GitHub `origin`, `gh` or a pull request, the reply says which and the inspector says so in the Pull request (or Changes) box; Checks and Reviews appear only with a pull request. The inspector rereads this every 30 seconds while it is open. The server runs `gh` outside the project folder with `--repo` taken from the parsed `origin` URL, so `gh` reads none of the folder's git config; it runs `git` as everywhere else in the folder (hooks, fsmonitor and lazy fetches off, and `--no-lazy-fetch` so a git older than 2.44 refuses instead), also without external diff drivers or textconv. Branch names are checked before either command (no leading `-`, no `..`, spaces or control characters) and passed after `--end-of-options`. Each command is stopped after 15 seconds. The inspector links to GitHub and to each check's logs; merging, re-running checks and reviewing stay on GitHub or with the bots.
- **CLI**: `rushdino space list|install|enable|disable|uninstall [--json]` and `rushdino build list [--repo <id>] | get <id> | update <id> [--status <status>] [--summary <text>] | repos [--json]`.

Why: a project is where the code lives, not a second place to configure a team. The inspector reads git and GitHub instead of a copy the bots keep, so what it shows is what the repository holds; it stays read-only because a merge or a re-run is an outward action the operator takes where GitHub asks them to confirm it. Settings that duplicate what Main decides per request (who takes the work, whether to show a plan first) only add switches the operator must keep in sync, and a file boundary written into a prompt is a request, not a limit; the OS fence is.

#### Open questions

- **Shared records** between Spaces, now that Main can query each Space directly.
- **Community Spaces** written by other people: a file per Space, a declared schema and host-mediated access are the likely shape.

Why: the operator wants each Space to be a module that plugs in, adds what Main can ask about and teammates for that domain, and comes out without leaving anything behind. WordPress leaves cleanup to each plugin and many leave orphan tables; here the core records what a Space created and removes it. Main's functions only read because they run inside the server, outside the shell fence.

## Code

| Path | Holds |
| --- | --- |
| `crates/space/src/lib.rs` | The `Space` trait, teammate/skill/screen specs, the read-only handle and the function rules |
| `crates/space/src/package.rs` | Folder-based Space package parser (`space.toml`, `migrations/*.sql`, `skills/`), `FolderSpace`, git/path installer |
| `crates/space/src/ledger.rs` | Install, upgrade, dynamic register/unregister, and uninstall; the schema checks |
| `spaces/build/` | Bundled installable `build` Space package (`space.toml`, SQL migrations, `build-workflow` skill, `/spaces/build` screen) |
| `crates/server/src/routes/build_space.rs` | `/api/spaces/build/*` session, repo, and team bootstrap handlers |
| `crates/server/src/build_project_source.rs` | Which folders may be a project, and cloning a GitHub repository into one |
| `crates/server/src/build_git_status.rs` | The session branch's changes (`git diff --numstat`) and its pull request, checks and reviews (`gh pr view`) for the inspector |
| `crates/server/src/spaces.rs` | The `[spaces]` switch, Space package install/remove lifecycle, teammates/skills and Main's `space:<id>` tool source |
| `crates/server/src/routes/spaces.rs` | `/api/spaces` routes |
| `crates/cli/src/commands/spaces.rs` | `rushdino space` commands |
| `web/src/features/spaces/` | Spaces install/enable/disable/uninstall UI |
