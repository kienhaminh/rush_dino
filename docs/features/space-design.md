---
title: "Design"
description: "A Space where bots draw frames as SVG or HTML files in a folder, shown as a design file with pages, layers and an inspector."
---

`design` is an installable [Space](spaces.md) (`builtin:design`). The operator registers a folder as a **design file**; bots draw **frames** in it as SVG or HTML files; the Design screen shows the file like a design tool: pages and layers on the left, the frames on a canvas in the middle, an inspector and the chat with Main on the right.

<Info>**Status:** Built (`spaces/design/` package, `/api/spaces/design/*`, `/spaces/design` screen, the desktop Design page). Not built: drawing or editing on the canvas, the Prototype tab, Assets, Share and Present, comments and live collaborator cursors; the screen shows these controls inert.</Info>

## Rules

### Design files, pages and frames

- **A design file is a folder.** It is a name and one existing local folder the operator registers, under the same folder rules as a [Build project](spaces.md#build-space-builtinbuild-v040): an absolute path (or `~/…`) to an existing directory, stored canonical, never the runtime home, inside it or one of its parents, nor the user's home folder or one of its parents. Only the operator registers, renames or removes one; registering a folder again keeps its name unless a new one is given, and removing one leaves the folder untouched.
- **Pages are subfolders.** Every direct subfolder that holds at least one frame is a page, in name order. Frames directly in the design file's folder form a first page named `Frames`. Hidden entries (a name starting with `.`) and symbolic links are ignored.
- **A frame is one `.svg` or `.html` file** in a page folder, listed in name order; its name is the file name without the extension. Its size comes from the SVG root's `width` and `height` (or its `viewBox`), or from an HTML frame's `<meta name="frame-size" content="<W>x<H>">`; without either it is 1440 × 900.
- **Frames never run code in the app.** The screen draws an SVG frame as an image and an HTML frame in a sandboxed frame without scripts, so a frame must be self-contained: inline styles, inline SVG and `data:` images. A file over 2 MB is listed but not drawn, and only the listed file itself is read: a frame or page swapped for a symbolic link is refused.
- **The desktop app draws frames as pictures.** The desktop Design page reads a frame's text from the frame route, then a hidden WebKit view draws it and is dropped: no base URL, JavaScript off, a throwaway data store, no script message handlers, every load other than `data:` and `about:` blocked, and every navigation after the frame's own text cancelled; an SVG frame is drawn as a `data:` image, as on the web. Frames draw in the light appearance whatever the theme, at twice their size for Retina screens (less for a frame that would pass about 16 million pixels); a frame that cannot be drawn, or takes over 15 s, shows why in its place. The page shows the picture, so nothing of the frame runs in the window; if the blocking rules cannot be set up, no frame is drawn. Elsewhere than macOS frames are not drawn. Frames are drawn one at a time and again only when their file changes.
- **The screen only reads.** Layers come from parsing the frame's markup, without running it: its elements, named by `data-name`, then `id`, then `aria-label`, then a text element's own text, then the tag. The inspector shows the selected frame's place on the canvas and its size, and for a selected SVG layer the position, size, opacity, corner radius, fill and stroke its attributes declare. Every change to a frame goes through the chat, so bots are the one write path.
- **The `DESIGN.md` convention.** A `DESIGN.md` in the folder holds the file's design rules and tokens; the `design-workflow` skill has Main read it before drawing.

Why: a design file the operator can open in any editor, diff and commit is worth more than a private format, and SVG and HTML are what models already write well. Running bot-written markup inside the app's origin would hand it the operator's session, so frames are drawn without scripts.

### Chat with Main

- **One conversation per design file.** The panel on the right is Main's chat for that file. Each message starts Main on the file's conversation and mission (`design-<id>`) with the `design-workflow` skill, prefixed with the design file, its folder, the page and the selected frame's path, so "this frame" means what the operator sees.
- **Turns write only in the design file's folder.** The mission is pinned to the folder exactly like a Build Session's: every turn on it (Main's and each teammate turn it reaches) uses the folder as its workspace and the [write fence](safety.md#write-fence) allows writes only there, in the temp directories and in package caches, Full Access included. Removing a design file retires its mission's folder, so a queued turn fails instead of running unfenced.
- **The panel shows the work.** Your messages, Main's replies and, under each reply, the tools it called as steps. While a run is working the composer steers it.
- **Default Design team.** Installing `design` seeds its Space Lead `design-lead` (`Design Lead`), `design-ux` (`UX Researcher`), `design-trends` (`Market & UI Scout`), and `design-maker` (`Designer`) into SQLite `bots` (skipping existing IDs), alongside any custom teammates the operator creates or attaches to `design`. Main takes the operator's request and can hand user-behavior analysis, market/UI benchmarking, visual direction, and multi-frame execution to the Design team.

Why: the same fence as Build keeps a design request from writing outside the design file, and passing the selection in the prompt replaces a selection protocol between the screen and the bots.

### Routes and tools

- All `/api/spaces/design/*` HTTP routes are Operator-only; bots read design files, pages, and frames in-process via `design_space` (registered under `space:design:ops` while `design` is enabled).
- `GET /api/spaces/design/files` lists design files. `POST /api/spaces/design/files` registers one from `path` with an optional `name`; `PATCH /api/spaces/design/files/:id` renames it and `DELETE` removes it.
- `GET /api/spaces/design/files/:id` returns the file with its pages and frames (path relative to the folder, page, name, kind, bytes, modified time). `GET /api/spaces/design/files/:id/frame?path=<relative path>` returns one listed frame's text; any path that is not a listed frame is refused.
- `POST /api/spaces/design/files/:id/messages` sends or steers a message, with optional `page` and `frame` naming the selection.
- Every route and `design_space` call refuses with `409 space_disabled` while the Space is off.
- Main's read-only query function: `design_list_files`. The Space adds no CLI command.

## Code

| Path | Holds |
| --- | --- |
| `spaces/design/` | The package: `space.toml`, the `design_files` migration, the `design-workflow` skill |
| `crates/server/src/spaces/design.rs` | Design Space domain file, page, and frame queries |
| `crates/server/src/agent_tools/` | The in-process `design_space` tool adapter (`space:design:ops`) |
| `crates/server/src/routes/design_space.rs` | `/api/spaces/design/*` HTTP handlers and fenced chat |
| `web/src/features/design/` | The `/spaces/design` screen: file list, pages, layers, canvas, inspector, chat panel |
| `crates/desktop/src/views/spaces/design/`, `crates/desktop/src/models/space_design.rs`, `crates/desktop/src/frame_render.rs` | The desktop Design page, its frame model (a bounded markup reader), and the sandboxed frame drawing; `examples/frame_sandbox_check.rs` checks the sandbox |
