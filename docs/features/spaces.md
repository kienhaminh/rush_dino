---
title: "Spaces"
sidebarTitle: "Overview"
description: "Local folders the operator adds, holding files of many kinds; each opened file has its own team chat, and a Space lists what the bots made."
---

A Space is a real folder on the operator's machine that the operator adds to RushDino. It holds files of many kinds: canvases, songs, docs, code, text, images, PDFs and audio. Each file the operator opens gets its own team chat with Main and the bots, fenced to the Space folder. Coding and research happen in normal bot chats; what the bots make is saved as files into a Space and listed in its **Results**.

<Info>**Status:** Built on the server: Spaces and their folder validation, the file tree with kinds, reading and writing files, the operator's file operations (new folder, new canvas/song/doc, import, move or rename, trash), canvas pages and frames, one team chat per opened file, Results, presence, bot cursors, the `space` tool, `rushdino space`, and the one-time import of the old Space packages' data. The desktop's Spaces page and file windows are in [Desktop app](desktop-app.md). Not built: the songwriting checker and arrangement rules ([Music](music.md)).</Info>

## Rules

### A Space is a folder

- **Only the operator adds a Space** (`POST /api/spaces`, `rushdino space add <path>`). Adding a folder grants the bots write access to it. The path must be absolute (or `~/…`), name an existing directory, and is stored canonical; one folder is one Space. It may be neither the runtime home, inside it or one of its parents, nor the user's home folder or one of its parents. The Add Space picker (`GET /api/spaces/browse`) lists subfolders, hides the runtime home and marks protected folders not selectable.
- **The folder is checked again on every use.** A folder moved or swapped since it was added serves no file and runs no turn.
- **Removing a Space never touches the folder.** It deletes the Space's rows (opened files, Results, edit marks), retires every file's mission so running turns and their background processes stop, and keeps the files' conversations as chat history.
- **Files stay on disk; rows are only an index.** RushDino keeps its own state inside a Space only in `.rushdino/` (the trash), which is never listed and never named by a request.

Why: a Space is where the work already lives, so the operator opens and edits the same files with any other app, and nothing is lost when a Space is removed from RushDino.

### Files and kinds

- **A file's kind comes from its name.** `*.canvas` folders (and every file inside one) are a **canvas** (a file that is itself named `*.canvas`, like an Obsidian JSON Canvas, is not); `*.song` is a **song**; `.md`/`.markdown`/`.mdx` is a **doc**; source and config files are **code**; `.txt`, `.csv`, `.log` and the like are **text**; then **image**, **pdf** and **audio** (MIDI files included); anything else is **other**. The kind decides which viewer or editor the file opens in.
- **A canvas** is a `*.canvas` folder of pages: frames directly inside it form the first page, `Frames`, and each direct subfolder holding a frame is a page, in name order. A frame is one `.svg` or `.html` file. Hidden entries and symlinks are ignored. A canvas is one entry of the tree and one file with one chat.
- **A song** is `*.song` JSON, RushDino's own format (`"format": "rushdino.song"`, `"version": 1`): title, language, key, meter, tempo, sections, notes (bar, beat, pitch, duration, syllable), chords (bar, beat, symbol), style, and tracks (part, instrument, volume, mute, solo). See [Music](music.md).
- **New files start from a template.** The New menu and the `space` tool make a canvas (an empty `*.canvas` folder), a song (format v1 with no notes and one melody track), or a doc (its title as a heading); the kind's extension is added to the name.
- **The tree** lists folders and files with kind, size, modified time and who last wrote each through RushDino (a bot id or `operator`). In a git repository it comes from `git ls-files` (so `.gitignore` is honoured); otherwise it walks the folder, skipping `.git`, `node_modules`, `target` and similar. It stops at 20 000 entries.
- **Reading and writing.** A read returns text, or marks the file binary, cut at 1 MiB. A write takes at most 8 MB of text from a bot, and from the app less than the server's 2 MB request limit. Given the `modifiedAt` of the last read, a write is refused with `409` when the file changed since, so the operator and a bot never overwrite each other's edits unseen. A bot must pass that `modifiedAt` to replace an existing file, and never rewrites a file larger than a read returns.
- **The operator's file operations** are new folder, new canvas/song/doc, import (copy local files or folders in, renaming on a name clash; nothing from the runtime home), move or rename (an opened file keeps its chat, Results and edit marks), and move to trash (`.rushdino/trash/<time>/` in the Space, so a delete can be undone by hand; an opened file keeps its chat). A move or trash never replaces an existing entry. When RushDino makes the Space's `.rushdino/` it adds a `.gitignore` there, so the trash stays out of a git repository's status.

### Paths stay inside the Space

- **A path is relative and checked.** No absolute paths, no `.` or `..` steps, nothing inside a `.git` folder (in any letter case) or `.rushdino`. After symlinks are resolved, a path that lands outside the folder is refused.
- **Reads verify the opened file itself.** A file is opened without following a symlink or blocking on a FIFO, its descriptor's own path is checked against the folder again, and a file with more than one hard link is refused. Writes never follow a symlink at the target.
- **The server's own git runs are hardened.** Listing a repository runs `git` with hooks, fsmonitor, submodule recursion and lazy fetches off, without the caller's `GIT_DIR`/config overrides, with a time and output limit, and only when git's work tree is the Space folder or a folder above it.

Why: the bots can write anything in the folder, including its `.git`, so every server read and list treats the folder's contents as untrusted.

### One team chat per file

- **Each opened file has its own conversation and mission.** Opening a file (`POST /api/spaces/:id/files/open`) makes them the first time, once per Space and path; a file inside a canvas shares the canvas's chat. There is no Space-wide chat and there are no sessions.
- **Messages go to Main.** `POST /api/spaces/:id/files/messages` starts Main's turn on the file's conversation, or steers the running one. Every turn starts with a header naming the Space, its folder, the file, its kind, what the operator has selected in the editor (a frame, a bar range, a paragraph), the mission, and the board label `space-file:<fileId>` that the file's tasks carry. Main brings in teammates with `message_agent` and `team_tasks` as in any chat.
- **The mission is pinned to the Space folder** before the first turn, so the [write fence](safety.md#runtime-guardrails) applies: every turn on that mission (Main's and each teammate's) works in the Space folder, and its shell and file tools write only there. Such a turn may take up to 150 tool rounds (or `agent.max_iterations` when higher). Removing the Space retires the mission and stops its work.
- **Memory follows the Space.** A turn on a file's mission recalls General Memory and its Space's ([Memory](memory.md#shared-by-the-team)).
- **A file window reads its state** from `GET /api/spaces/:id/files/detail`: the file, its board tasks, the team's posts and any running turn. **Presence** (`GET /api/spaces/:id/presence`) lists who is working on which file now: Main's running turn and every teammate holding a team post on a file's mission.
- **Cursors** (`GET /api/spaces/:id/cursors?path=`) say where each bot works in an opened file, from the tool calls it really made on the file's mission: its latest call (what it does now) and its latest call on this file (where its cursor rests), each with an action (view, edit, create, search, run, message, plan, research, reply, ask, save, other), the Space-relative path it works on and whether it is still running. The engine keeps, in memory only, each bot's last 12 calls per mission in turns fenced to a Space folder, with only the arguments that name what a call works on (`path`, `action`, `space_id`, `parent`, `name`, `kind`, `to`), never contents or commands; a mission quiet for 15 minutes is forgotten. Bots still working there are listed, and bots that stopped stay listed for 30 seconds. Calls made inside a local CLI's own tools (Codex, Claude Code) are not seen.
- **Each file opens in its own window on the desktop.** The server contract is the routes above; the window itself is the desktop app's. A bot links a file in a message as `rushdino://space/<spaceId>/<url-encoded path>` so the operator can open its window.

Why: a chat about a file needs the file in view and "this" to mean what the operator selected; one chat per file keeps each piece of work's history beside it instead of in a session list.

### Results

- **What the bots make is saved as files into a Space.** There is no Build or Research Space: coding and research happen in normal bot chats, and the deliverable (a report, a doc, a canvas, a song) is written into the right Space.
- **A Result lists it.** The `space` tool's `save_result` records a title, a one-or-two-sentence summary, the bot and the chat it came from, and either a path that must exist in the Space or an `http(s)` link. `GET /api/spaces/:id/results` lists them newest first, each with its kind (the file's kind, `link`, or `chat` for imported work that is only its conversation).

### The `space` tool

Every bot holds one in-process `space` tool. Its actions:

| Action | Does |
| --- | --- |
| `list_spaces` | Every Space: id, name, folder |
| `list_files` | The Space's tree with kinds |
| `read_file` | One file's text and `modifiedAt` |
| `read_canvas` | A canvas's pages and frames |
| `write_file` | Write a text file (created if missing); pass `expected_modified_at` from the last read |
| `create_folder` | Make a folder |
| `create_file` | Make a new canvas, song or doc from its template |
| `save_result` | List a file of the Space, or a link, in its Results |
| `list_results` | The Space's Results, newest first |

- **A fenced turn changes only its own Space.** In a turn pinned to a Space folder (a file's team chat), `write_file`, `create_folder` and `create_file` on another Space are refused. Writes record the bot as the file's last editor.

### HTTP routes and CLI

All routes are Operator-only.

| Route | Does |
| --- | --- |
| `GET`, `POST /api/spaces` | List Spaces; add a local folder as a Space |
| `GET /api/spaces/browse` | Browse folders on the machine for Add Space |
| `GET`, `PATCH`, `DELETE /api/spaces/:id` | Read, rename, or remove a Space (folder kept) |
| `GET /api/spaces/:id/tree` | Folders and files with kinds |
| `GET`, `PUT /api/spaces/:id/file?path=` | Read one file; write one text file |
| `POST /api/spaces/:id/folders` | Make a folder |
| `POST /api/spaces/:id/files` | Make a new canvas, song or doc |
| `POST /api/spaces/:id/import` | Copy local files or folders in |
| `POST /api/spaces/:id/move` | Move or rename |
| `DELETE /api/spaces/:id/entries?path=` | Move to the Space's trash |
| `GET /api/spaces/:id/canvas?path=` | A canvas's pages and frames |
| `POST /api/spaces/:id/files/open` | Open a file's team chat |
| `GET /api/spaces/:id/files/detail?path=` | An opened file's chat, tasks, team posts and running turn |
| `POST /api/spaces/:id/files/messages` | Send or steer a message to Main on one file |
| `GET /api/spaces/:id/results` | The Space's Results |
| `GET /api/spaces/:id/presence` | Bots working on the Space's files now |
| `GET /api/spaces/:id/cursors?path=` | Each bot's cursor in an opened file: where its latest calls work |

CLI: `rushdino space list | add <path> [--name] | rename <id> <name> | remove <id> | files <id> | read <id> <path> | results <id>`, each with `--json`.

### Older data

- **The old Space packages' data is imported once at startup.** Before anything changes, a copy of the database is saved as `data-before-folder-spaces-<time>.db` in the runtime home, once (written under a temporary name and renamed when complete; a start that fails reuses it). Build and Research projects become Spaces (one per resolved folder). Build Sessions, Research experiments and papers become Results whose summary keeps their branch, worktree path, threads, runs with test output, metrics and series, and the experiment they followed (their conversations, branches and worktrees stay as they were); a session whose project the operator removed gets no Space back. A Design file whose folder is named `*.canvas` inside a Space becomes that Space's canvas, keeping its chat; any other Design file is listed with its chat in the Results of the Space around it, or, outside every Space, its own folder becomes a Space. Nothing on disk is renamed and no folder above a design folder becomes a Space. Memory scoped to an old project is rescoped to its Space. The old tables keep all their rows, read by nothing, for a later version to drop. Bots no longer belong to a Space, and the retired package skills are removed from their skill lists. Office pages are not exported: `office_pages` stays in the database untouched, with no screen or tool.

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261206150000_folder_spaces.sql` | `spaces`, `space_files`, `space_results`, `space_edits`, `space_legacy_imports`; Memory scope by Space; the package ledger and bot Space columns dropped |
| `crates/server/src/spaces/mod.rs` | The Spaces module and active runs by conversation |
| `crates/server/src/spaces/store.rs` | `SpaceStore`: Spaces, file operations, each file's team chat, Results, presence, the turn header |
| `crates/server/src/spaces/files.rs` | The tree, reads and writes, and path checks inside the Space folder |
| `crates/server/src/spaces/kinds.rs` | File kinds, new-file templates (`.song` v1), canvas pages and frames |
| `crates/server/src/spaces/folders.rs` | Which folders may become a Space, and the folder picker |
| `crates/server/src/spaces/cursors.rs` | Bot cursors in a file from the engine's tool activity log |
| `crates/agent/src/tool_activity.rs` | Recent tool calls of turns fenced to a Space folder, by mission and bot |
| `crates/server/src/spaces/turns.rs` | Starting or steering a file's turn with its mission pinned to the Space folder |
| `crates/server/src/spaces/safe_fs.rs` | Descriptor-verified file opening |
| `crates/server/src/spaces/git.rs` | Hardened `git` runs for listing a repository |
| `crates/server/src/spaces/legacy.rs` | One-time import of the old Space packages' data |
| `crates/server/src/routes/spaces.rs` | Operator-only Space routes |
| `crates/server/src/agent_tools/spaces.rs` | The `space` tool |
| `crates/agent/src/mission_folders.rs` | Missions pinned to a folder, retirement, and the write check |
| `crates/cli/src/commands/spaces.rs` | `rushdino space` |
