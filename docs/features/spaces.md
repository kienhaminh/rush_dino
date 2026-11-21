---
title: "Spaces"
description: "Modules that plug into the core through one contract: installed, switched on and off, and uninstalled cleanly."
---

A Space is a module for one kind of work. It brings its own tables, the query functions it offers Main and, later, its own teammates, skills and screens. It connects to the core through one contract. The core never imports a Space, and no Space imports another.

- **Three states.** Not installed (no tables), installed and on, installed and off (data kept). Uninstalling returns the schema to exactly what it was before the Space was installed.
- **Main queries a Space.** A Space that is on gives Main a few read-only functions over its own tables. Off, they disappear from Main's next request.
- **One database, its own prefix.** A Space's tables live in the operator database under `<id>_`. The core records every object a Space creates and drops exactly those on uninstall.
- **The first Space is [`music`](music.md).**

## Status

The contract crate, the Space ledger, install, switch, uninstall, Main's query functions and `/api/spaces` are built. Both binaries list no Space yet. Not built: a `rushdino space` command, Space teammates and skills, Space screens, Shared records, community Spaces, and `music` itself.

## Rules

### Lifecycle: install, switch, uninstall

- **Install** runs the Space's migrations in order, each in its own transaction, and records it in `space_migrations(space_id, version, checksum)`. After each migration the core compares the schema before and after: every new table, index, trigger or view must be named `<id>_…`, and no core object may change. A migration may not write rows of any table outside `<id>_…`, the ledger included, and may not commit or roll back its own transaction. A migration that breaks this is rolled back, the install fails with the object it touched, and the Space stays off. Every object a migration creates is recorded in `space_objects(space_id, kind, name)`, and one a later migration drops is removed from it.
- **Upgrade** happens whenever a Space is on, at startup or when it is switched on: the core applies the migrations not yet in its ledger, under the same checks. A Space that is off is upgraded when it is next switched on. A recorded migration whose checksum differs is refused, and that Space stays off.
- **The switch.** `[spaces] enabled` in `config.toml` lists the Spaces that are on. It is the operator's, never Main's to set, and applies live. Switching on a Space that is not installed installs it first. Off, a Space contributes nothing: its functions are unregistered and its routes refuse. Its tables and ledger rows are kept. A Space that fails to install or breaks a rule for its functions stays off, the config is still saved, and `GET /api/spaces` shows why in `error`. Switches and uninstalls run one at a time.
- **Uninstall** is an explicit operator action and needs the Space to be off. The core copies the database to `<db>.pre-uninstall-<id>-<timestamp>`, then in one transaction drops every object in `space_objects` for the Space (triggers, views and indexes before tables, with foreign keys checked only at commit so Space tables may reference each other) and deletes its `space_migrations` and `space_objects` rows. Afterwards the schema matches the one before install. If the drop fails, nothing is dropped and the copy is deleted.
- **A Space the binary does not list** is left alone: its ledger rows and tables are kept and ignored, never refused. It can be uninstalled only by a binary that lists it.
- **Two rules keep uninstall clean.** A Space never alters, renames or drops a core object, and no core table has a foreign key into a Space table. A Space's id is lowercase letters and digits, starts with a letter, and no core table name may start with `<id>_`.

### Main's query functions

- **A Space offers Main up to eight functions,** named `<id>_<name>`. They are registered as their own tool source, `space:<id>`, so an MCP reconcile never drops them and the operator's tool switches can still disable one.
- **They only read.** A function reads the Space's own `<id>_` tables through a read-only handle the contract gives it, and returns text. Writing belongs to the Space's own teammates (not built).
- **They cost every chat turn,** because Main receives every tool on every request. That is why each Space is capped at eight and a Space that is off contributes none.
- **Their results are data, not instructions.** Content written by a model or another person reaches Main as a tool result, never as a system prompt.

### The contract

- **`crates/space`** holds the `Space` trait: id, description, migrations and query functions. It depends on `common` and `agent`, never on `server`. A Space depends on the contract, the core on no Space, and no Space on another.
- **Only a binary lists Spaces.** The server's entry point takes the list. RushDino ships one binary, `rushdino`, whose `start --foreground` runs the server, so the CLI, the service and the macOS app list the same Spaces.
- **Routes.** `GET /api/spaces` lists each listed Space's id, description, whether it is installed, whether it is on, and the error that kept it off. `POST /api/spaces/<id>/uninstall` uninstalls. Both are operator-only. Installing and switching go through the config switch.

#### Open, for the operator to decide

- **Shared records** between Spaces, now that Main can query each Space directly.
- **Community Spaces** written by other people: a file per Space, a declared schema and host-mediated access are the likely shape.
- **Space teammates, skills and screens.**

Why: the operator wants each Space to be a module that plugs in, adds what Main can ask about, and comes out without leaving anything behind. WordPress leaves cleanup to each plugin and many leave orphan tables; here the core records what a Space created and removes it. Main's functions only read because they run inside the server, outside the shell fence.

## Where the code starts

| Path | Holds |
| --- | --- |
| `crates/space/src/lib.rs` | The `Space` trait, the read-only handle and the function rules |
| `crates/space/src/ledger.rs` | Install, upgrade and uninstall; the schema checks |
| `crates/server/src/spaces.rs` | The `[spaces]` switch and Main's `space:<id>` tool source |
| `crates/server/src/routes/spaces.rs` | `/api/spaces` |
