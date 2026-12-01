---
title: "Office"
description: "A Space of pages: a page tree, a block editor with to-dos and inline tables, and Dino beside every page."
---

`office` is a Space for writing with the team: release notes, roadmaps, meeting notes, reports. The operator keeps pages in a tree, edits them as blocks, and asks Dino about the open page in a panel beside it. Bots write pages too, and link them in their messages; inside a Space, the link opens the page beside the conversation.

<Info>**Status:** Built (`builtin:office` v0.2.0: `spaces::office`, `/api/spaces/office/*`, two read-only query functions, the `office-writer` skill, `rushdino office`, the `/spaces/office` screen, the desktop Office page, and the page panel in Space conversations). Not built: an inbox, templates, sharing, comments, page icons and covers of your own, rich inline text, page moves, bots editing pages they did not write, suggested edits to accept, and a layout for windows narrower than about 1000 px.</Info>

It follows every rule of [Spaces](spaces.md): it installs from `/spaces` like Build, its tables are `office_…`, and switching it off hides its screen, its functions and its skill while keeping its pages.

## Rules

### Pages

- **A page** has a title, a section, an optional parent page, properties and blocks. A page with no parent sits at the top of its section; the sections are **Team** and **Private**. Private is a grouping in the tree, not an access boundary: bots read Private pages like Team ones. A child page is in its parent's section. Pages are listed in the order they were created.
- **Properties** are optional: **Status** (`not_started`, `in_progress`, `in_review`, `done`), **Owner** and **Reviewer** (a bot id from the team; the picker lists Main first, then the roster), **Tags** (up to 10, each at most 40 characters) and **Ship date** (`YYYY-MM-DD`).
- **Blocks** are plain text, one of: `paragraph`, `heading`, `todo` (with a done tick), `callout`, and `table`. A table block is an inline database: a name, up to 12 text columns, up to 200 rows, and a view, `table` or `board`. The board groups rows into columns by the value of one column (`groupBy`, by default the second one); a row with no value goes to **No value**. A page holds at most 2,000 blocks and its blocks at most 1 MB of JSON; text is shown as text, never as HTML.
- **Trash.** Deleting a page moves it to **Trash**; its child pages go with it and leave the tree. Restoring a page brings it back with its children, at the top of its section when its parent is still in Trash. Only a page in Trash (itself or through a parent) can be deleted for good, which also deletes its children. Nothing is emptied on a timer.
- **A page records who wrote it.** `createdBy` is the bot id of the bot that created it, or empty for the operator. A bot's page shows "Written by" and the bot's name under its title.
- **Bots write their own pages.** A bot (Main or a peer bot, in-process via `office_space` using `ToolExecutionContext`) creates pages in **Team**, at the top or under a Team page not in Trash, never in Private. It changes the title, properties and blocks of a page it created, while that page is not in Trash, and nothing else: not another bot's page, not the operator's, not Trash, not delete (and `trashed` is omitted from the bot `office_space` schema). The operator edits, trashes and deletes every page, a bot's included. There is no cap on how many pages a bot writes.
- **Bots write Markdown.** A bot sends its page body as `markdown`, which the server turns into blocks: `#` lines into headings, `- [ ]` and `- [x]` lines (or `* [ ]`) into to-dos, `>` lines into callouts, a pipe table (header row and `---` row) into a table block, widened to its longest row so no cell is dropped, a fenced code block into one text block, kept whole, and every other paragraph (lines up to a blank line) into a text block, as written. Writing `markdown` replaces the page's blocks; the block limits apply to the result, and conversion stops one block past the page limit.
- **A link to a page** is `/spaces/office/<id>`; `rushdino office` prints it, and a bot links a page in a message as `[Title](/spaces/office/<id>)`.

Why: bots produce documents (plans, reports, release notes) that outlive the conversation, and a page is where they belong. A bot changes only what it wrote, so the operator's pages and other bots' pages never change under them without a review step (suggested edits) that is not built yet; Private stays the operator's grouping.

### The editor

- **Blocks are edited in place.** Enter splits the block at the caret and starts a new one below: a to-do after a to-do, text after anything else. Enter or Backspace in an empty to-do, heading or callout turns it back into text; Backspace in empty text removes it and moves to the block above. Typing `/` at the start of a block opens the block menu (Text, Heading, To-do list, Callout, Table view), filtered by what follows the slash; Enter or a click turns the block into that kind, and a table gets an empty text block after it. Hovering a block shows buttons to add a block below and delete it.
- **Tables** take a name, editable column names, a column button (up to 12), a **New** row button (up to 200) and a delete button per row. Board shows one column per value, each with its rows as cards and a **New** button that adds a row with that value.
- **Saving.** Edits save on their own about a second after typing stops, and before another page opens. While a page is open, what the operator typed wins over a refetch. Saves go one at a time, and an edit whose save failed stays with its page and is sent again on the next edit or page switch. The title is stored as typed, spaces included.
- **The header** shows the page's section and ancestors as a breadcrumb, "Edited 2m ago" from the page's last save ("Saving…" while an edit is pending), and a menu with **Move to Trash**. A page in Trash opens with a **Restore** banner and no Dino panel.
- **The page tree** shows Search (a filter on page titles), Home (recently edited pages), the Team and Private sections with their pages and children (folded or open), a new-page button per section and per page, and Trash with its count. Trash lists the pages in it with **Restore** and **Delete** (for good, after a confirmation).

- **Desktop page.** The desktop app has the same screen and editor rules, calling the same routes; see [Desktop app Spaces](web-app.md).

### A page beside a Space conversation

- **Inside a Space**, a link to an Office page in a message (Build's session feed, the Office Dino panel) opens the page without leaving the screen. In Build the page opens as a [tab](spaces.md#workspace-tabs) in the session panel beside the thread, one tab per page; in Office the page opens in the editor. A click with a modifier key keeps its browser meaning.
- **The page panel edits the page** with the same editor and saving rules as the Office screen, in one column: the title, properties and blocks, with **Open in Office** and **Close** (in Build, the tab's close button). A page in Trash, a missing page or Office switched off shows why instead.
- **Outside Spaces** (Home, chat, Board), a page link is a plain link to `/spaces/office/<id>`.

Why: a report is read where it was announced, next to the work it reports on, without losing the session.

### Dino beside the page

- **The panel asks Main.** The panel on the right is a conversation with Main about the open page. The first question creates the page's own conversation (`conversation_id`, kept with the page); later ones reuse it, and when two first questions race, the conversation recorded first is kept. A question about a page in Trash is refused. Each message starts Main on that conversation with the `office-writer` skill and one line naming the page id and title (for a bot's page, the id and the bot instead of the title, and a title loses `[`, `]` and `|`, so text a bot wrote never reads as the operator's); Main reads the page itself with `office_get_page`, so page content reaches it as tool-result data, never as instructions.
- **While Main runs**, the panel shows its steps (one line per tool Main called) and its reply as the conversation updates, and a message sent then steers the running turn (not yet exercised by a test). A question Main asks the operator is answered in the panel.
- **The panel is named for Main** (its name in the team, Dino by default), since Main answers directly beside the page. Installing `office` seeds `office-lead` (`Office Lead`, Space Lead) and `office-writer` (`Writer`) ([Spaces](spaces.md#default-bots-space-lead-skills-and-screens)) as normal SQLite bots for drafting and organizing Team pages.

Why: one conversation per page keeps what was said about a page with the page, and the operator's prompt starts Main with the operator's authority, as in Home chat.

### The CLI

`rushdino office list [--json]`, `rushdino office get <id> [--json]`, `rushdino office create --title <title> [--parent <id>] [--markdown <text> | --file <path>] [--json]` and `rushdino office update <id> [--title <title>] [--markdown <text> | --file <path>] [--json]`. `--file -` reads standard input. `create` and `update` print the page's link; `list` and `get` show who wrote each page.

### Query functions

- `office_list_pages`: id, title, section, parent, writer (`created_by`) and last edit of every page not in Trash.
- `office_get_page`: one page with its properties and blocks.

Two, because each costs every chat turn ([query functions](spaces.md#query-functions)).

### Routes

All routes are Operator-only and refuse with `409 space_disabled` while Office is off; bots read and write pages in-process via `office_space` under the bot rules above.

| Route | Auth | Does |
| --- | --- | --- |
| `GET /api/spaces/office/pages` | Operator | Every page (without blocks), Trash included, flagged `trashed` |
| `POST /api/spaces/office/pages` | Operator | Create a page from `title`, `section` or `parentId`, and optional `markdown` |
| `GET /api/spaces/office/pages/:id` | Operator | One page with properties and blocks |
| `PATCH /api/spaces/office/pages/:id` | Operator | Change `title`, `properties`, `blocks` or `markdown` (not both), or `trashed` (trash or restore); only the fields sent change |
| `DELETE /api/spaces/office/pages/:id` | Operator | Delete a page in Trash for good |
| `POST /api/spaces/office/pages/:id/messages` | Operator | Ask Main about the page, or steer its running turn |

## Code

| Path | Holds |
| --- | --- |
| `spaces/office/` | The package: `space.toml` (screen, query functions), `migrations/`, the `office-writer` skill |
| `crates/space/src/package/` | The bundled `builtin:office` catalog entry and installer |
| `crates/server/src/spaces/office.rs` | The page rules: validation, trash and restore, bot writes, storage |
| `crates/server/src/spaces/office_markdown.rs` | A bot's Markdown body turned into blocks |
| `crates/server/src/agent_tools/` | The in-process `office_space` tool adapter (`space:office:ops`) |
| `crates/cli/src/commands/office.rs` | `rushdino office` (Operator CLI) |
| `crates/server/src/routes/office_space.rs` | `/api/spaces/office/*` routes and asking Main |
| `crates/desktop/src/views/spaces/office/`, `crates/desktop/src/models/space_office.rs` | The desktop Office page: tree, editor, Dino panel, and the editing and saving rules it shares with the web |
| `web/src/features/office/` | The `/spaces/office` screen: page tree, editor, Dino panel; the page panel and the page-link handler Spaces share |
