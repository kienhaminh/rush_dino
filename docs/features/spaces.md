---
title: "Spaces"
sidebarTitle: "Overview"
description: "Named spaces for files and bot deliverables, with a team chat for each opened file."
---

A Space is a named place to organize work and keep the files the team produces. The operator can create an empty Space by name or link an existing folder. It holds files of many kinds: canvases, songs, docs, code, text, images, PDFs and audio. Each file the operator opens gets its own team chat with Main and the bots, fenced to the Space folder. Coding and research happen in normal bot chats; what the bots make is saved as files into a Space and listed in its **Results**.

<Info>**Status:** Built on the server: managed Spaces and validated folder links, the file tree with kinds, reading and writing files, the operator's file operations (new folder, named file or template, import, move or rename, trash), canvas pages and frames, one team chat per opened file, Results, presence, bot cursors, the `space` tool, `rushdino space`, and the one-time import of the old Space packages' data. The desktop's Spaces page and file windows are in [Desktop app](desktop-app.md). Not built: the songwriting checker and arrangement rules ([Music](music.md)).</Info>

## Rules

### Creating a Space

- **My Space** is the desktop’s default location. The first creation or upload uses `PUT /api/spaces/personal` to obtain one managed root per server. Concurrent requests reuse its identity. A name change preserves the root, and removing it is refused. Existing Spaces keep their paths and permissions, even if already named My Space. Older servers require an update for this action.
- **Named Spaces** remain available through the API and CLI. Creating one takes a name alone (`POST /api/spaces` with `{"name":"Research"}`, or `rushdino space create Research`). The server allocates an empty directory under `space-files/<space-id>` in its runtime home. Renaming a Space changes its label and preserves its ID, files, Results and chats.
- **Link existing folder** keeps an existing directory in place (`POST /api/spaces`, `rushdino space add <path>`). Adding a folder grants the bots write access to it. The path must be absolute (or `~/…`), name an existing directory, and is stored canonical; one folder is one Space. It may be neither the runtime home, inside it or one of its parents, nor the user's home folder or one of its parents. The Add Space picker (`GET /api/spaces/browse`) lists subfolders, hides the runtime home and marks protected folders not selectable.
- **Clone a repository** (`POST /api/spaces` with `{"gitUrl": …, "path": <folder to clone into>}`, the user's home when `path` is omitted) clones into a new folder named after the repository (renamed on a clash) and links it like any folder. Only `https://`, `ssh://` and `user@host:path` addresses are taken, never a local path, `file://` or a transport helper; git runs with the https and ssh transports alone, no prompts (ssh in batch mode), no hooks, no submodules, for at most 10 minutes, and a failed clone leaves no folder. It cannot clone into the runtime home.
- **The folder is checked again on every use.** A folder moved or swapped since it was added serves no file and runs no turn. When the folder is missing, the desktop keeps its saved Results visible and offers **Retry** and **Remove from RushDino**. Restoring the folder at its saved path makes its files available again on the next read.
- **Removing a Space never touches the folder.** It deletes the Space's rows (opened files, Results, edit marks), retires every file's mission so running turns and their background processes stop, and keeps the files' conversations as chat history.
- **Files stay on disk; rows are only an index.** RushDino keeps its own state inside a Space only in `.rushdino/` (the trash), which is never listed and never named by a request.

Managed and linked Spaces expose the same file tree.

### Files on this computer

- In a Space, **Link a folder** (under **This computer** beside its files) attaches one desktop folder under `@local`. This is separate from adding an existing server folder as a Space. A physical server folder called `@local` prevents linking. Linking shares relative names, item IDs, kinds, sizes and modification times. The absolute path stays on the owner’s desktop. Hidden entries, common dependency folders, private filenames, symlinks and multiply linked regular files are excluded.
- Interactive bots in this Space can use a linked folder immediately. No separate permission or per-job prompt is required. A bot can send a UTF-8 text file up to 32 KiB to the server and model, or export a local `.rdvideo` project to a new `Render-<job-id>.mp4` in the linked folder. The media and output stay local. Keep sensitive files outside the linked folder. The desktop filters likely secrets, but cannot recognize every credential.
- **Disconnect** stops local work immediately. The server cancels pending jobs when it receives the disconnect, including after a connection failure. Previously shared messages and completed outputs remain. Linking a different server requires a new grant.
- In linked Spaces, bots create Song, Video and Canvas projects on the linked computer by default. They can also create a folder or an SVG frame under a local parent. The desktop creates each item from its template without replacing existing files. Offline jobs wait for that computer. A Space without a local catalog keeps its server workflow.
- In My Space, new folders, documents, canvases and video projects use managed server storage. At the root of other Spaces, create Markdown and plain notes on the server. Canvas, Song, Video and other work files there require a linked desktop folder. Creating inside a specific folder uses that folder. Import asks where to copy the selected items. At the root it suggests the server for loose text documents and the desktop for projects, directories, mixed selections and other assets. Uploading sends the selected contents. Linking a project keeps its README alongside its source.
- The desktop reads and edits local files directly, checks the revision on save and moves deleted entries into `.rushdino-local-trash` in that folder. Refresh to pick up external changes. A rename that preserves identity updates the path in chat and Result references. If a different file takes a name with existing history, sync stops to protect that history.
- The server retains the most recent catalog when the owner is unavailable. Other desktops can browse these names and work with server files. Disconnecting revokes the device grant and preserves the catalog and originals. Link again to resume. Local files need their own backup.
- A file chat can discuss a local item using its metadata. The desktop omits the editor selection. Server file operations and published snapshots cannot resolve the local bytes. The owner can explicitly copy an individual file to the other side. The copy has a new path and the original keeps its chat. Bundled canvases and video projects are excluded from this copy action.
- Local video projects use media in the linked folder. Previews and exports use desktop paths. Keep the source paths intact when reorganizing a project.
- `POST /api/spaces/:id/local` supports link, check, sync and unlink. A sync replaces the visible metadata after a successful scan. `POST /api/spaces/:id/local-jobs` lets the owner claim, renew and complete a job. The Space and file chat show a waiting job with a Cancel action that works while the device is offline.

### Files and kinds

- **A file's kind comes from its name.** `*.canvas` folders (and every file inside one) are a **canvas** (a file that is itself named `*.canvas`, like an Obsidian JSON Canvas, is not); `*.song` is a **song**; `*.rdvideo` is a **video project** and MOV, MP4, M4V and WebM files are **footage**; `.md`/`.markdown`/`.mdx` is a **doc**; source and config files are **code**; `.txt`, `.csv`, `.log` and the like are **text**; then **image**, **pdf** and **audio** (MIDI files included); anything else is **other**. The kind decides which viewer or editor the file opens in.
- **A canvas** is a `*.canvas` folder of pages: frames directly inside it form the first page, `Frames`, and each direct subfolder holding a frame is a page, in name order. A frame is one `.svg` or `.html` file. Hidden entries and symlinks are ignored. A canvas is one entry of the tree and one file with one chat. In the editor, **New frame** creates a 960 × 640 SVG in the current page. Bots can create the same frame template with `create_file` and kind `svg_frame`.
- **A song** is `*.song` JSON, RushDino's own format (`"format": "rushdino.song"`, `"version": 1`): title, language, key, meter, tempo, sections, notes (bar, beat, pitch, duration, syllable), chords (bar, beat, symbol), style, and tracks (part, instrument, volume, mute, solo). See [Music](music.md).
- **Video projects** use `.rdvideo` JSON with format `rushdino.video` and version 1. Keep the source files alongside the project in the same Space. [Video editing](#video-editing) covers rendering and edit rules.
- **New files** can be empty with a valid single filename, except the reserved `.rdvideo` extension. The New menu and the `space` tool make a canvas (an empty `*.canvas` folder), a song (format v1 with no notes and one melody track), a video (an empty timeline), or a doc (its title as a heading); the kind's extension is added to the name.
- **The tree** lists folders and files with kind, size, modified time and who last wrote each through RushDino (a bot id or `operator`). Managed Spaces show user-created folders, including build and output folders. Linked folders use `git ls-files` when inside a repository and otherwise skip common build and dependency folders. The tree skips Git internals and the Space’s trash and stops at 20 000 entries.
- **Reading and writing.** A read returns text, or marks the file binary, cut at 1 MiB. A write takes at most 8 MB of text from a bot, and from the app less than the server's 2 MB request limit. Given the `modifiedAt` of the last read, a write is refused with `409` when the file changed since, so the operator and a bot never overwrite each other's edits unseen. A bot must pass that `modifiedAt` to replace an existing file, and never rewrites a file larger than a read returns.
- **The operator's file operations** are new folder, named file, canvas/song/video/doc, import (copy local files or folders in, renaming on a name clash; nothing from the runtime home), move or rename (an opened file keeps its chat, Results and edit marks), and move to trash (`.rushdino/trash/<time>/` in the Space, so a delete can be undone by hand; an opened file keeps its chat). A move or trash never replaces an existing entry. When RushDino makes the Space's `.rushdino/` it adds a `.gitignore` there, so the trash stays out of a git repository's status.

On macOS, open a self-contained HTML file and select **Preview** to try it in a separate window. Inline CSS and JavaScript run from the editor buffer. Linked stylesheets, scripts and images must be embedded in the file. See [Desktop](desktop-app.md).

Prose documents authored in a Space are UTF-8 Markdown (`.md`). Bots use this format for notes and reports. On desktop, the operator can create a Markdown document, edit its formatted text or source, and preview it. Saving updates the same file. Imports preserve their original bytes and filenames. With a macOS or Linux Space server, the operator can create a Markdown copy from a UTF-8 `.txt` of up to 8 MiB. The copy retains its original text and line endings and gets a free sibling filename. Code, tables such as CSV, and media keep their own formats.

### Document review

For a complete Markdown file, `space read_file` returns a digest in `file.revision`. The assignee, creator or Main can use `request_document_review` with the path, `base_revision`, task ID and reviewer. A request pins the bytes only if that version is still current. Ordinary reads do not archive the document. Space restrictions continue to apply.

Use `message_agent` to ask the reviewer to act, including the Space, path, revision and review ID. The reviewer can read the pinned copy with `read_document_revision`. Only the named bot can call `decide_document_review` once, with `approved` or `changes_requested` and optional comments. The requester, reviewer and Main can inspect `list_document_reviews` for the path. `is_current` becomes false if the working file changes or disappears. A decision applies only to the recorded revision. The assignee can [wait for the decision](team.md#waiting-for-work) when they made the request.

### Video editing

1. Use **New → Video** and choose **Import files** on a local connection, or select a video already in **Media**. Import copies files into the project folder. A remote connection uses media already in the Space. Each video adds a clip at the end of the timeline. Selecting the same file again adds a separate clip.
2. Click or drag on the timeline to seek and select a clip. The timeline shows sampled source frames and a normalized audio waveform. Zoom in and out with the plus and minus buttons. Click the zoom level to fit the timeline. Use **Split**, move left or right, trim an edge by three frames or remove the clip to close the gap. With focus on the timeline, Space toggles playback, arrow keys step one frame, ⌘B splits and ⌘Z undoes. The inspector changes speed, gain, fade, noise reduction and a basic color preset. Undo and redo history belongs to the current window.
3. Select SRT or WebVTT in Media to replace the caption track. Use **Text** to edit wording or add a caption or title at the playhead. Select a picture or use **Layer** on a video to overlay it for up to three seconds. For one untrimmed source at original speed, the first subtitle import also records a source transcript at cue granularity. Later caption edits leave that record intact.
4. Choose an output mode. **TikTok / Reels** defaults to 1080 × 1920, **YouTube** uses 1920 × 1080, and **1∶1** uses 1080 × 1080. Changing modes preserves the cuts. **Fit** shows the entire picture by default. **Fill** crops around the center. Preview and export share the same framing and composition.
5. **Export MP4** renders a snapshot locally at 30 fps with H.264, AAC stereo at 48 kHz and burned-in text. **SRT** saves captions separately. Select an unused destination. Closing the window cancels work in progress. Exports stay on the computer until the operator chooses to share them.

The desktop needs FFmpeg with libx264 and libass, ffprobe, and ffplay for preview audio. It checks the shell path and standard Homebrew locations on macOS. The renderer streams each distinct input through the authenticated Space download route into temporary files. Within a window it can reuse the copy while the Space reports the same size and modification time. Short local projects up to one minute build previews automatically. For a longer timeline, use **Build preview** or **Play**. Allow free space for those files, the preview and the final movie. The host's subtitle renderer chooses a fallback when a font is missing.

Timeline ranges are half-open at 30 frames per second. Source offsets are in microseconds. Trims and speed changes move affected caption, title and overlay boundaries together. An operation that would change a locked layer or collapse a layer to zero duration fails as a unit. Resolve ambiguous layers before reordering clips. The project stores references by Space-relative path, so keep those paths stable when moving files.

Projects are limited to 1 MiB. The server validates the whole project and checks the saved revision before an atomic replacement on macOS or Linux. A conflict leaves the local timeline open for draft export and explicit reload. A bot uses a base revision and the same operation list and scope for preview and apply. The preview fingerprint binds the Space, path, revision, scope and edits. A stale edit requires a new preview. The `captions_only` scope permits changes only to the caption track. Tool comparisons report metadata only.

### Paths stay inside the Space

- **A path is relative and checked.** No absolute paths, no `.` or `..` steps, nothing inside a `.git` folder (in any letter case) or `.rushdino`. After symlinks are resolved, a path that lands outside the folder is refused.
- **Reads verify the opened file itself.** A file is opened without following a symlink or blocking on a FIFO, its descriptor's own path is checked against the folder again, and a file with more than one hard link is refused. Writes never follow a symlink at the target.
- **The server's own git runs are hardened.** Listing a repository runs `git` with hooks, fsmonitor, submodule recursion and lazy fetches off, without the caller's `GIT_DIR`/config overrides, with a time and output limit, and only when git's work tree is the Space folder or a folder above it.

Why: the bots can write anything in the folder, including its `.git`, so every server read and list treats the folder's contents as untrusted.

### One team chat per file

- **Each opened file has its own conversation and mission.** Opening a file (`POST /api/spaces/:id/files/open`) makes them the first time, once per Space and path; a file inside a canvas shares the canvas's chat. There is no Space-wide chat and there are no sessions.
- **Messages go to Main.** `POST /api/spaces/:id/files/messages` starts Main's turn on the file's conversation, or steers the running one. Every turn starts with a header naming the Space, its folder, the file, its kind, what the operator has selected in the editor (a frame, a bar range, a paragraph), the mission, and the board label `space-file:<fileId>` that the file's tasks carry. Main brings in teammates with `message_agent` and `team_tasks` as in any chat.
- **The mission is pinned to the Space folder** before the first turn, so the [write fence](safety.md#runtime-guardrails) applies: every turn on that mission (Main's and each teammate's) works in the Space folder, and its shell and file tools may write there and in temporary directories. In direct chat the operator can approve local Codex to inspect the linked desktop folder through a temporary read-only MCP connection. This requires an active link on that computer. The server bot handles server files directly. Such a turn may take up to 150 tool rounds (or `agent.max_iterations` when higher). Removing the Space retires the mission and stops its work.
- **Memory follows the Space.** A turn on a file's mission recalls General Memory and its Space's ([Memory](memory.md#shared-by-the-team)).
- **A file window reads its state** from `GET /api/spaces/:id/files/detail`: the file, its board tasks, the team's posts and any running turn. **Presence** (`GET /api/spaces/:id/presence`) lists who is working on which file now: Main's running turn and every teammate holding a team post on a file's mission.
- **Cursors** (`GET /api/spaces/:id/cursors?path=`) say where each bot works in an opened file, from the tool calls it really made on the file's mission: its latest call (what it does now) and its latest call on this file (where its cursor rests), each with an action (view, edit, create, search, run, message, plan, research, reply, ask, save, other), the Space-relative path it works on and whether it is still running. The engine keeps, in memory only, each bot's last 12 calls per mission in turns fenced to a Space folder, with only the arguments that name what a call works on (`path`, `action`, `space_id`, `parent`, `name`, `kind`, `to`), never contents or commands; a mission quiet for 15 minutes is forgotten. Bots still working there are listed, and bots that stopped stay listed for 30 seconds. Calls made inside a local CLI's own tools (Codex, Claude Code) are not seen.
- **Each file opens in its own window on the desktop.** The server contract is the routes above; the window itself is the desktop app's. A bot links a file in a message as `rushdino://space/<spaceId>/<url-encoded path>` so the operator can open its window.

Why: a chat about a file needs the file in view and "this" to mean what the operator selected; one chat per file keeps each piece of work's history beside it instead of in a session list.

### Results

- **What the bots make is saved as files into a Space.** There is no Build or Research Space: coding and research happen in normal bot chats, and the deliverable is written into the requested Space. A file chat and its delegated turns use their own Space automatically. Generated images from those turns are saved directly in its root. From a general chat, a bot can copy an existing generated file into a chosen Space with `import_artifact`.
- **Long replies.** Bots publish detailed reports as Markdown Results in the current or requested Space. With no destination, the `space` tool’s `default_space` action returns the pinned Space or ensures the personal Space by ID, even after a rename.
- **A Result records a delivery.** The `space` tool records its title, summary, publishing bot and conversation. For a file or project it pins the delivered bytes and the evidence the turn actually read. For a web link it records the supplied URL. The operator can list deliveries newest first with `GET /api/spaces/:id/results`.

### Context Hub

- Library shows working files and delivered Results. A delivery has a retry key, actor, run, conversation, source reads and a manifest of output revisions. A project can contain several files. The receipt is the delivery record. The bot's normal reply carries links to the pinned bytes. Older path-only Results open the working file.
- If the server stops after publishing a Result and before committing the final reply, startup uses the receipt to post the saved links once in the original chat. It skips links already delivered by a progress message. Recovery uses the saved bytes and leaves the interrupted run marked failed.
- Knowledge indexes OKF Markdown in the Space. Formatted edits preserve YAML bytes and use a revision precondition. The reader can open the current document or the cited revision. An explicit operator review records the revision and review time. Imported verification metadata remains part of the original document.
- On a Knowledge page with `type: policy`, **Manage rule** selects a topic, a bot or team, and an environment. The default is all bots in this Space. Publishing outside the Space explicitly distributes the selected revision to the chosen environment. A group can include its topics. The operator can lock a shared rule, replace its revision or revoke it. Earlier turns retain the instructions they received.
- An operator can share a specific page revision with the team, stop sharing it from the same page menu, or publish an offline OKF ZIP. A release records page revisions and the SHA-256 of the packaged files. Export includes authorized immutable attachments and local references with a matching declared digest. Unavailable references point to an omission notice. Import checks paths, size limits, checksums and the index before exposing a new managed Space. Releases shows file changes and lets the operator select a release or return to working pages for future turns. Each Space turn freezes its selection before calling the model. Historical Markdown links use the release manifest or a declared file digest. If neither identifies the target bytes, the reader reports that the cited version is unavailable.
- Handoffs carry an author, recipient, scope and revision. An edit requires the last revision. A source grant is specific to the receiving bot, conversation and source. Grant changes affect subsequent reads. Handoff updates use durable storage and do not enqueue the recipient.
- The signed status API `GET /api/context-hub/status` reports stored bytes, pending uploads, checksum resets, successful and failed source-tool calls, releases and handoff snapshots. Turn latency diagnostics label context preparation as `context_hub/prepare`. `POST /api/spaces/:id/knowledge/reindex` checkpoints batches of up to 64 Markdown paths. Repeat until `complete` is true. A further scan captures external edits. Old path-only Results retain their historical evidence level.
- Backup import verifies stored source bytes, delivered manifests, Knowledge revisions and release archives. Restoring on a server keeps its recorded grant revocations, policy revocations and share withdrawals. A fresh server starts with the access decisions present in the imported backup.

### The `space` tool

Every bot holds one in-process `space` tool. Its actions:

| Action | Does |
| --- | --- |
| `list_spaces` | Spaces visible to the current turn, with their ID, name and folder |
| `list_files` | The Space's tree with kinds |
| `read_file` | One file's text and `modifiedAt` |
| `read_timeline`, `read_transcript` | Read pages of output frames or original source cues and the current revision |
| `compare_takes` | Compare the metadata for two clips |
| `preview_edit`, `apply_edit` | Preview a batch of typed video edits and apply it against the reviewed revision |
| `read_canvas` | A canvas's pages and frames |
| `write_file` | Write a text file (created if missing); pass `expected_modified_at` from the last read |
| `create_folder` | Make a folder |
| `create_file` | Make an empty file with its exact filename, a canvas, an SVG frame, a song, a video or a doc |
| `import_artifact` | Copy a bot-produced file, including images or PDFs, from the bot's work area or generated documents to a Space folder. Existing filenames are protected. |
| `save_result` | Publish an immutable file or project manifest, or register a URL, using a stable operation ID |
| `list_results` | Deliveries from the turn's own chat in that Space, newest first |

- **A fenced turn sees its own Space catalogue.** The tool defaults to the pinned Space when a file chat or its delegated work omits `space_id`. Listing, reading, writing, importing and publishing Results through the Space tool are scoped to that Space. An external-channel turn opens a granted revision through the scoped source tool. Writes record the bot as the file's last editor.

### HTTP routes and CLI

All routes are Operator-only.

| Route | Does |
| --- | --- |
| `GET`, `POST /api/spaces` | List Spaces, create one by name, or link an existing folder by path |
| `GET /api/spaces/browse` | Browse folders on the machine for Add Space |
| `GET`, `PATCH`, `DELETE /api/spaces/:id` | Read, rename, or remove a Space (folder kept) |
| `GET /api/spaces/:id/tree` | Folders and files with kinds |
| `GET`, `PUT /api/spaces/:id/file?path=` | Read one file; write one text file |
| `POST /api/spaces/:id/folders` | Make a folder |
| `POST /api/spaces/:id/files` | Create an empty named file or initialize a canvas, SVG frame, song, video or doc |
| `POST /api/spaces/:id/import` | Copy local files or folders in |
| `GET /api/spaces/:id/download?path=` | One file as it is, for a desktop on another machine to open in its own viewer |
| `POST /api/uploads`, `PUT /api/uploads/:id/files/:index/:offset`, `POST /api/uploads/:id/finish`, `DELETE /api/uploads/:id` | A desktop on another machine sends files in signed pieces (at most 1 MB each, 10,000 files and 4 GB per upload, 8 uploads at once, dropped after an hour idle), staged in the runtime home's `upload-staging/` and put in a Space folder (import rules) or the bots' `work/uploads` when every piece arrived |
| `POST /api/spaces/:id/move` | Move or rename |
| `DELETE /api/spaces/:id/entries?path=` | Move to the Space's trash |
| `GET /api/spaces/:id/canvas?path=` | A canvas's pages and frames |
| `POST /api/spaces/:id/files/open` | Open a file's team chat |
| `GET /api/spaces/:id/files/detail?path=` | An opened file's chat, tasks, team posts and running turn |
| `POST /api/spaces/:id/files/messages` | Send or steer a message to Main on one file |
| `GET /api/spaces/:id/results` | The Space's Results |
| `GET /api/spaces/:id/presence` | Bots working on the Space's files now |
| `GET /api/spaces/:id/cursors?path=` | Each bot's cursor in an opened file: where its latest calls work |

CLI: `rushdino space list | create <name> | add <path> [--name] | rename <id> <name> | remove <id> | files <id> | read <id> <path> | results <id>`, each with `--json`.

### Older data

- **The old Space packages' data is imported once at startup.** Before anything changes, a copy of the database is saved as `data-before-folder-spaces-<time>.db` in the runtime home, once (written under a temporary name and renamed when complete; a start that fails reuses it). Build and Research projects become Spaces (one per resolved folder). Build Sessions, Research experiments and papers become Results whose summary keeps their branch, worktree path, threads, runs with test output, metrics and series, and the experiment they followed (their conversations, branches and worktrees stay as they were); a session whose project the operator removed gets no Space back. A Design file whose folder is named `*.canvas` inside a Space becomes that Space's canvas, keeping its chat; any other Design file is listed with its chat in the Results of the Space around it, or, outside every Space, its own folder becomes a Space. Nothing on disk is renamed and no folder above a design folder becomes a Space. Memory scoped to an old project is rescoped to its Space. The old tables keep all their rows, read by nothing, for a later version to drop. Bots no longer belong to a Space, and the retired package skills are removed from their skill lists. Office pages are not exported: `office_pages` stays in the database untouched, with no screen or tool.

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261216000000_initial.sql` | Named and linked Spaces, storage ownership, files, Results, edits and Space-scoped Memory |
| `crates/server/src/spaces/mod.rs` | The Spaces module and active runs by conversation |
| `crates/server/src/spaces/store.rs` | `SpaceStore`: Spaces, file operations, each file's team chat, Results, presence, the turn header |
| `crates/server/src/spaces/files.rs` | The tree, reads and writes, and path checks inside the Space folder |
| `crates/server/src/spaces/kinds.rs` | File kinds, new-file templates (`.song` v1), canvas pages and frames |
| `crates/server/src/spaces/folders.rs` | Which folders may become a Space, and the folder picker |
| `crates/server/src/spaces/cursors.rs` | Bot cursors in a file from the engine's tool activity log |
| `crates/agent/src/tool_activity.rs` | Recent tool calls of turns fenced to a Space folder, by mission and bot |
| `crates/server/src/spaces/turns.rs` | Starting or steering a file's turn with its mission pinned to the Space folder |
| `crates/server/src/spaces/safe_fs.rs` | Descriptor-verified file opening |
| `crates/server/src/spaces/git.rs` | Hardened `git` runs for listing a repository, and cloning one into a new Space |
| `crates/server/src/uploads.rs` | Files a desktop sends in pieces: staging, checks, and where they land |
| `crates/server/src/spaces/legacy.rs` | One-time import of the old Space packages' data |
| `crates/server/src/routes/spaces.rs` | Operator-only Space routes |
| `crates/server/src/agent_tools/spaces.rs` | The `space` tool |
| `crates/agent/src/mission_folders.rs` | Missions pinned to a folder, retirement, and the write check |
| `crates/cli/src/commands/spaces.rs` | `rushdino space` |
