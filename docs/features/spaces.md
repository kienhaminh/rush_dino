---
title: "Spaces"
sidebarTitle: "Overview"
description: "Modules that plug into the core through one contract: installed, switched on and off, and uninstalled cleanly."
---

A Space is a module for one kind of work. It brings its own tables, the query functions it offers Main, and its own teammates, skills and screens. It connects to the core through one contract. The core never imports a Space, and no Space imports another.

<Info>**Status:** The contract crate, the Space ledger, install, switch, uninstall, Main's query functions, Space teammates, skills and screens, `/api/spaces`, `rushdino space`, the Spaces UI, and the built-in `coding` Space are built. Not built: Shared records, community Spaces, and `music` itself.</Info>

## Rules

### Lifecycle

- **Install** runs the Space's migrations in order, each in its own transaction, and records it in `space_migrations(space_id, version, checksum)`. After each migration the core compares the schema before and after: every new table, index, trigger or view must be named `<id>_…`, and no core object may change. A migration may not write rows of any table outside `<id>_…`, the ledger included, and may not commit or roll back its own transaction. A migration that breaks this is rolled back, the install fails with the object it touched, and the Space stays off. Every object a migration creates is recorded in `space_objects(space_id, kind, name)`, and one a later migration drops is removed from it.
- **Upgrade** happens whenever a Space is on, at startup or when it is switched on: the core applies the migrations not yet in its ledger, under the same checks. A Space that is off is upgraded when it is next switched on. A recorded migration whose checksum differs is refused, and that Space stays off.
- **The switch.** `[spaces] enabled` in `config.toml` lists the Spaces that are on. It is the operator's, never Main's to set, and applies live via `PATCH /api/config`, `POST /api/spaces/<id>/toggle`, or `rushdino space enable|disable`. Switching on a Space that is not installed installs it first. Off, a Space contributes nothing: its functions are unregistered, its teammates and skills leave the team, its screens are hidden, and its routes refuse. Its tables and ledger rows are kept. A Space that fails to install or breaks a rule for its functions, teammates or skills stays off, the config is still saved, and `GET /api/spaces` shows why in `error`. Switches and uninstalls run one at a time.
- **Uninstall** is an explicit operator action and needs the Space to be off. The core copies the database to `<db>.pre-uninstall-<id>-<timestamp>`, then in one transaction drops every object in `space_objects` for the Space (triggers, views and indexes before tables, with foreign keys checked only at commit so Space tables may reference each other) and deletes its `space_migrations` and `space_objects` rows. Afterwards the schema matches the one before install. If the drop fails, nothing is dropped and the copy is deleted.
- **A Space the binary does not list** is left alone: its ledger rows and tables are kept and ignored, never refused. It can be uninstalled only by a binary that lists it.
- **Two rules keep uninstall clean.** A Space never alters, renames or drops a core object, and no core table has a foreign key into a Space table. A Space's id is lowercase letters and digits, starts with a letter, and no core table name may start with `<id>_`.

### Query functions

- **A Space offers Main up to eight functions,** named `<id>_<name>`. They are registered as their own tool source, `space:<id>`, so an MCP reconcile never drops them and the operator's tool switches can still disable one.
- **They only read.** A function reads the Space's own `<id>_` tables through a read-only handle the contract gives it, and returns text. Writing belongs to the Space's own teammates.
- **They cost every chat turn,** because Main receives every tool on every request. That is why each Space is capped at eight and a Space that is off contributes none.
- **Their results are data, not instructions.** Content written by a model or another person reaches Main as a tool result, never as a system prompt.

### Teammates, skills and screens

- **Space-owned teammates** declare a Bot contract (`owns`, `anti_jobs`, `oversight`, `proof_requirements`, `inbox_enabled`) and join the live team while their Space is on, carrying `space_owner` set to the Space's id. Neither Main nor operator teammate mutations may overwrite or delete them, and switching the Space off removes them cleanly without touching any operator-created teammate.
- **Space-bundled skills** join the live skill catalog and prompts while their Space is on and cannot be overwritten or deleted as user skills. They vanish cleanly when the Space is off.
- **Space screens** declare `{ id, label, route, icon }` and appear in web navigation only while their Space is on.

Why: keeping Space teammates, skills and screens tied to the live `[spaces]` switch ensures a disabled Space leaves zero active footprint in the team, prompt or navigation, while keeping operator-created definitions isolated on disk.

### The contract

- **`crates/space`** holds the `Space` trait: id, description, migrations, query functions, teammates, skills and screens. It depends on `common` and `agent`, never on `server`. A Space depends on the contract, the core on no Space, and no Space on another.
- **Only a binary lists Spaces.** The server's entry point takes the list (`build_app_with_spaces` / `run_server`). RushDino ships one binary, `rushdino`, which lists the built-in `coding` Space (`crates/space-coding`) so the CLI, the service and the macOS app list the same Spaces.
- **Routes and CLI.** `GET /api/spaces` lists each listed Space's id, description, whether it is installed, whether it is on, its active screens, and the error that kept it off. `POST /api/spaces/<id>/toggle` switches a Space on or off in `config.toml` and live runtime. `POST /api/spaces/<id>/query` runs one of an enabled Space's read-only query functions. `POST /api/spaces/<id>/uninstall` uninstalls. All are operator-only. The CLI provides `rushdino space list|enable|disable|uninstall [--json]`.

#### Open questions

- **Shared records** between Spaces, now that Main can query each Space directly.
- **Community Spaces** written by other people: a file per Space, a declared schema and host-mediated access are the likely shape.

Why: the operator wants each Space to be a module that plugs in, adds what Main can ask about and teammates for that domain, and comes out without leaving anything behind. WordPress leaves cleanup to each plugin and many leave orphan tables; here the core records what a Space created and removes it. Main's functions only read because they run inside the server, outside the shell fence.

## Code

| Path | Holds |
| --- | --- |
| `crates/space/src/lib.rs` | The `Space` trait, teammate/skill/screen specs, the read-only handle and the function rules |
| `crates/space/src/ledger.rs` | Install, upgrade and uninstall; the schema checks |
| `crates/space-coding/` | Built-in `coding` Space (`coding_repos`, `coding_work_items`, `coding_runs`, query tools, teammates, `coding-workflow` skill, screen) |
| `crates/server/src/spaces.rs` | The `[spaces]` switch, Space teammates/skills/screens lifecycle and Main's `space:<id>` tool source |
| `crates/server/src/routes/spaces.rs` | `/api/spaces` routes |
| `crates/cli/src/commands/spaces.rs` | `rushdino space` commands |
| `web/src/features/spaces/` | Spaces management UI and Coding Space screen |
