---
title: "Space"
sidebarTitle: "Overview"
description: "One folder on this computer for files and bot deliverables."
---

**My Space** opens directly at `~/.rushdino/space/`. With a custom desktop runtime home it uses `$RUSHDINO_HOME/space/`. A document created in Research lives at `~/.rushdino/space/Research/Note.md`. Organize work in folders. No extra directory for an account, Space ID or device is added.

## Rules

### Opening My Space

The desktop creates the root on first use and remembers its filesystem identity. It refuses a symlink or a replaced folder. Use Finder to back up the folder. The backend has one stable personal ID for file chats, tasks and Result references. It allocates no Space directory, including when both processes run on the same Mac.

Earlier server folders, managed files and named Space records are left untouched. This release does not migrate or merge them. A previous grant for a different folder or device is not automatically replaced. Update both applications together.

### Creating and editing artifacts

When you ask a bot to create a document, it saves the artifact here by default. For example, a request for a meeting summary can create `~/.rushdino/space/Meeting notes.md`. Ask for a folder to organize related work. Bots can read and edit text, initialize documents, canvases and songs, and request local video renders. Space provides no terminal, repository controls or software builds.

For a file elsewhere on the desktop, include its absolute path or a path starting with `~/` in the request. For example, “Update the heading in `~/Downloads/Report.md`” edits that file in place. A file chat accepts the supplied client path from the operator's message. To copy a file into Space, ask for a copy or import it.

### Files on this computer

- Create folders and files, import, rename, edit and move items to local trash on the desktop. **Open in Finder** opens the local directory. Imports copy existing files. Refresh to see external changes.
- With a configured desktop connection, local browsing and edits can continue during a backend outage. File chats, job delivery and catalog updates require connectivity.
- The desktop syncs relative paths, identities, kinds, sizes and modification times. The internal `@local/` prefix identifies the root on the wire. It is hidden in the browser.
- The backend retains chat and coordination data, including the last catalog, grants, file conversations, job states and Result references. A catalog entry does not back up a file. Chat messages and explicit chat attachments follow their own retention rules.
- The desktop verifies a grant and job lease before work. An interactive bot can send a requested text file to the backend and model. Keep secrets out of Space. Device text transfers are bounded in memory for ten minutes. A restart or timeout can require a new request. The job database stores an opaque receipt for text reads. File content is omitted from Space tool records and saved tool transcripts. Text quoted in ordinary messages can remain in chat history.

### Files and kinds

- **A file's kind comes from its name.** `*.canvas` folders (and every file inside one) are a **canvas** (a file that is itself named `*.canvas`, like an Obsidian JSON Canvas, is not); `*.song` is a **song**; `*.rdvideo` is a **video project** and MOV, MP4, M4V and WebM files are **footage**; `.md`/`.markdown`/`.mdx` is a **doc**; source, configuration, `.txt`, `.csv`, `.log` and similar files are **text**; then **image**, **pdf** and **audio** (MIDI files included); anything else is **other**. The kind decides which viewer or editor the file opens in.
- **A canvas** is a `*.canvas` folder of pages: frames directly inside it form the first page, `Frames`, and each direct subfolder holding a frame is a page, in name order. A frame is one `.svg` or `.html` file. Hidden entries and symlinks are ignored. A canvas is one entry of the tree and one file with one chat. In the editor, **New frame** creates a 960 × 640 SVG in the current page. Bots can create the same frame template with `create_file` and kind `svg_frame`.
- **A song** is `*.song` JSON, RushDino's own format (`"format": "rushdino.song"`, `"version": 1`): title, language, key, meter, tempo, sections, notes (bar, beat, pitch, duration, syllable), chords (bar, beat, symbol), style, and tracks (part, instrument, volume, mute, solo). See [Music](music.md).
- **Video projects** use `.rdvideo` JSON with format `rushdino.video` and version 1. Keep the source files alongside the project in the same Space. [Video editing](#video-editing) covers rendering and edit rules.

Local Markdown and text editors check the current revision before saving. A conflict keeps the unsaved draft. A retry must use the new revision. Create operations refuse an existing destination.

On macOS, open a self-contained HTML file and select **Preview** to try it in a separate window. Inline CSS and JavaScript run from the editor buffer. Linked stylesheets, scripts and images must be embedded in the file. See [Desktop](desktop-app.md).

### Video editing

Import footage from this computer, or choose existing Space media. The timeline, source media and render output stay local. Save relative source paths with the project.

1. Click or drag on the timeline to seek and select a clip. The timeline shows sampled source frames and a normalized audio waveform. Zoom in and out with the plus and minus buttons. Click the zoom level to fit the timeline. Use **Split**, move left or right, trim an edge by three frames or remove the clip to close the gap. With focus on the timeline, Space toggles playback, arrow keys step one frame, ⌘B splits and ⌘Z undoes. The inspector changes speed, gain, fade, noise reduction and a basic color preset. Undo and redo history belongs to the current window.
2. Select SRT or WebVTT in Media to replace the caption track. Use **Text** to edit wording or add a caption or title at the playhead. Select a picture or use **Layer** on a video to overlay it for up to three seconds. For one untrimmed source at original speed, the first subtitle import also records a source transcript at cue granularity. Later caption edits leave that record intact.
3. Choose an output mode. **TikTok / Reels** defaults to 1080 × 1920, **YouTube** uses 1920 × 1080, and **1∶1** uses 1080 × 1080. Changing modes preserves the cuts. **Fit** shows the entire picture by default. **Fill** crops around the center. Preview and export share the same framing and composition.
4. **Export MP4** renders a snapshot locally at 30 fps with H.264, AAC stereo at 48 kHz and burned-in text. **SRT** saves captions separately. Select an unused destination. Closing the window cancels work in progress. Exports stay on the computer until the operator chooses to share them.

Preview and export use local media paths and FFmpeg. The desktop needs FFmpeg with libx264 and libass, ffprobe and ffplay.

### Paths stay inside the Space

The desktop validates components and opens entries relative to directory descriptors. Hidden entries, symlinks, multiply linked files, dependency folders and likely private names are excluded. Trash stays under `.rushdino-local-trash`. The server never resolves the absolute path of an operator file.

### One team chat per file

The catalog identifies each opened file for a team chat. Main can delegate to teammates. File missions carry a memory scope and no server folder pin. They use the Space tool for artifacts. The backend refuses legacy pinned file missions and disables its shell and ordinary workspace file tools in file chats. Editor selections stay local.

### Results

Each Result points to one catalog file or URL. A file link opens the working copy. Changes to the file are visible when reopening the link. A Result is not an immutable backup.

### Context Hub

Earlier retained records are separate from the desktop folder. Creating new server-side Knowledge snapshots, portable bundle publication and import, server document reviews and immutable file deliveries are unavailable for local Space files.

### The `space` tool

Use `list_files`, `create_folder`, `create_file`, `read_file`, `write_file`, `enqueue_local_check` and `enqueue_local_render`. The bot follows a submitted job with `local_job_status` or `cancel_local_job` in the original chat. A successful enqueue does not mean the desktop has completed the operation. Text reads support UTF-8 up to 32 KiB. Text saves accept up to 1 MiB and require `expected_modified_at` for replacement. See [device operations](tools-and-commands.md#local-space-files).

### HTTP routes and CLI

- `GET /api/spaces`, `PUT /api/spaces/personal` and `GET /api/spaces/:id` identify My Space.
- `POST /api/spaces/:id/local` synchronizes metadata. `POST /api/spaces/:id/local-jobs` handles claim, renew, complete and cancel.
- The tree, file chat, presence, cursors and Results routes use the catalog. The server rejects Space uploads before staging. It exposes no Space file download or filesystem mutation routes.
- `rushdino space list`, `rushdino space files` and `rushdino space results` inspect backend metadata.

## Code

Desktop binding and sync live in `crates/desktop/src/client/local_spaces.rs`, filesystem operations in `local_disk.rs` and the worker in `local_jobs.rs`. Server catalog and job coordination live under `crates/server/src/spaces/`. The tool adapter is `crates/server/src/agent_tools/spaces.rs`.
