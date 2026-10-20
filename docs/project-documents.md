# Project Markdown discovery

Project folders remain the source of truth for their documents. Adding a Project
with a workspace path or linking a folder discovers `.md` and `.markdown` files
case-insensitively, including `AGENTS.md`, `GLOSSARY.md` and nested ADRs. Files are
not copied into RushDino's managed Library or converted into Specs. Ordinary documents
remain on-demand sources. Root `AGENTS.md` is the explicit instruction exception below.

The web Library shows each linked root and its real folder hierarchy, alongside
the existing managed Specs and uploads. Managed groups appear directly in the tree when relevant; no synthetic `library` folder is shown. The Project files filter and search find
Markdown filenames and relative paths. The selected tree row identifies the file; the linked-file reader starts directly with document content and has no repeated filename/path, read-only label or Back button. Selecting a file reads and renders its
original Markdown through an authenticated Project-scoped endpoint. The reader supports CommonMark/GFM tables, nested lists, task lists, blockquotes, links and fenced code with Copy. Frontmatter is available in a collapsed Metadata disclosure. Raw HTML is not executed; images display alt text without fetching external resources. Refresh
rescans the folders and updates the selected reader; removed files disappear.
Relative Markdown links open indexed documents within the same registered root through the scoped reader. Unsupported local destinations stay in place with an explanation. Searches with no matches name the query and identify any retained reader as outside those results.

New or changed nonempty workspace paths and linked folders must be absolute, existing, readable directories on the server before they are saved. Empty workspace paths are allowed. Unchanged legacy paths can still be retained when editing other Project fields; scan warnings report later unavailability.

Existing Projects use this path without recreation. Updating the workspace path links the new folder and retains previously linked folders. No filesystem watcher runs.

The backend owns discovery and read confinement. Root IDs must belong to the
requested Project, and relative paths must remain eligible Markdown files inside
that root. Absolute paths, traversal and symlink escapes are refused. Repository
ignore rules and dependency/build directories are excluded. Bounded scanning and
file reads keep large repositories from returning unbounded content: at most 2,000 Markdown files and 32 MiB of listed content per Project, 1 MiB per file, and 100,000 visited entries per root. Unavailable
roots and scan limits are reported in the list response, rather than presented
as a successful empty scan.

`GET /api/projects/:id/library/documents` returns `items`, `warnings` and
`truncated`. Each item has `root`, `rootName`, `path` (relative to the root),
`name`, `bytes` and `modifiedAt`. The read endpoint is
`GET /api/projects/:id/library/documents/text?root=…&path=…` and returns
`root`, `path` and `text`. The existing Library search index serves agents;
the Markdown view does not remove source-code search support.

`GET /api/projects/:id/library/marks` returns `marks`: the outdated marks and
link repairs Project dreams keep on the Project's documents (ADR 0035), each
with `id`, `root` (`managed` or a linked folder's id), `path`, `kind`
(`outdated` or `link`), `link` and `target` for a repair, `reason`, `changeId`
(the journal change that undo reverts) and `createdAt`. A mark lapses once its
document's content changes. Marks are metadata: no dream changes a document's
file. A `library_search` hit carries its document's
`outdated` reason and `repairedLinks` (`link`, `target`).

Verification uses disposable folders and a real backend. Run
`python3 web/scripts/smoke.py --project-files` after building server and web.
It checks discovery on creation, folder hierarchy, original-file reading,
filter/search, edited/added/deleted files and desktop/mobile layouts. Server
integration coverage checks ignored files and Project/path confinement.

## Automatic Project instructions

When a Project context snapshot is created, the runtime loads root `AGENTS.md`
from the Project workspace path and each linked folder. It falls back to
`agents.md` when the uppercase name is absent. Canonical duplicate roots load
once. Each source is labelled with its folder scope; it does not change the
agent's role, runtime permissions or higher-priority rules. Nested instruction
files are not injected indiscriminately: agents are directed to read them before
working in their subtree.

The same frozen context reaches the Project coordinator, inbox specialists and
synchronous delegates. New Project-bound Workflow runs capture it at Start and
include it in provider-only and agent-session node prompts. Existing Workflow
run epochs and historical snapshots remain unchanged. Project conversations
without the instruction-loader version upgrade once at a safe new-turn boundary;
resumed durable Project jobs keep their original epoch. Later file edits become
active after reset or successful compaction, not midway through a turn.

Missing files are silent. Non-regular files (including symlinks), invalid UTF-8
and sources over 32 KiB are not injected. The combined source budget is 64 KiB;
files are never partially injected. Read issues appear explicitly in the Project
context and server log. Ordinary Markdown, Glossaries and ADRs continue to be
read on demand rather than automatically added to every prompt. Existing node
context limits still apply to Workflows.
