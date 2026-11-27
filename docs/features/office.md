---
title: "Office"
description: "A Space of pages: a page tree, a block editor with to-dos and inline tables, and Dino beside every page."
---

`office` is a Space for writing with the team: release notes, roadmaps, meeting notes. The operator keeps pages in a tree, edits them as blocks, and asks Dino about the open page in a panel beside it.

<Info>**Status:** Built (`builtin:office` v0.1.0: `office_pages`, `/api/spaces/office/*`, two read-only query functions, the `office-writer` skill and the `/spaces/office` screen). Not built: an inbox, templates, sharing, comments, page icons and covers of your own, rich inline text, page moves, bots writing to pages, suggested edits to accept, and a layout for windows narrower than about 1000 px.</Info>

It follows every rule of [Spaces](spaces.md): it installs from `/spaces` like Build, its tables are `office_…`, and switching it off hides its screen, its functions and its skill while keeping its pages.

## Rules

### Pages

- **A page** has a title, a section, an optional parent page, properties and blocks. A page with no parent sits at the top of its section; the sections are **Team** and **Private**. Private is a grouping in the tree, not an access boundary: bots read Private pages like Team ones. A child page is in its parent's section. Pages are listed in the order they were created.
- **Properties** are optional: **Status** (`not_started`, `in_progress`, `in_review`, `done`), **Owner** and **Reviewer** (a bot id from the team; the picker lists Main first, then the roster), **Tags** (up to 10, each at most 40 characters) and **Ship date** (`YYYY-MM-DD`).
- **Blocks** are plain text, one of: `paragraph`, `heading`, `todo` (with a done tick), `callout`, and `table`. A table block is an inline database: a name, up to 12 text columns, up to 200 rows, and a view, `table` or `board`. The board groups rows into columns by the value of one column (`groupBy`, by default the second one); a row with no value goes to **No value**. A page holds at most 2,000 blocks and its blocks at most 1 MB of JSON; text is shown as text, never as HTML.
- **Trash.** Deleting a page moves it to **Trash**; its child pages go with it and leave the tree. Restoring a page brings it back with its children, at the top of its section when its parent is still in Trash. Only a page in Trash (itself or through a parent) can be deleted for good, which also deletes its children. Nothing is emptied on a timer.
- **Only the operator writes pages.** Every write route is operator-only. Bots read pages through the query functions and the `Agent` read routes, and answer in the panel; they do not change a page.

Why: a page is the operator's document. A bot that rewrote it without asking would need a review step (suggested edits) that is not built yet, so for now Dino suggests in words and the operator edits.

### The editor

- **Blocks are edited in place.** Enter splits the block at the caret and starts a new one below: a to-do after a to-do, text after anything else. Enter or Backspace in an empty to-do, heading or callout turns it back into text; Backspace in empty text removes it and moves to the block above. Typing `/` at the start of a block opens the block menu (Text, Heading, To-do list, Callout, Table view), filtered by what follows the slash; Enter or a click turns the block into that kind, and a table gets an empty text block after it. Hovering a block shows buttons to add a block below and delete it.
- **Tables** take a name, editable column names, a column button (up to 12), a **New** row button (up to 200) and a delete button per row. Board shows one column per value, each with its rows as cards and a **New** button that adds a row with that value.
- **Saving.** Edits save on their own about a second after typing stops, and before another page opens. While a page is open, what the operator typed wins over a refetch. Saves go one at a time, and an edit whose save failed stays with its page and is sent again on the next edit or page switch. The title is stored as typed, spaces included.
- **The header** shows the page's section and ancestors as a breadcrumb, "Edited 2m ago" from the page's last save ("Saving…" while an edit is pending), and a menu with **Move to Trash**. A page in Trash opens with a **Restore** banner and no Dino panel.
- **The page tree** shows Search (a filter on page titles), Home (recently edited pages), the Team and Private sections with their pages and children (folded or open), a new-page button per section and per page, and Trash with its count. Trash lists the pages in it with **Restore** and **Delete** (for good, after a confirmation).

### Dino beside the page

- **The panel asks Main.** The panel on the right is a conversation with Main about the open page. The first question creates the page's own conversation (`conversation_id`, kept with the page); later ones reuse it, and when two first questions race, the conversation recorded first is kept. A question about a page in Trash is refused. Each message starts Main on that conversation with the `office-writer` skill and one line naming the page id and title; Main reads the page itself with `office_get_page`, so page content reaches it as tool-result data, never as instructions.
- **While Main runs**, the panel shows its steps (one line per tool Main called) and its reply as the conversation updates, and a message sent then steers the running turn (not yet exercised by a test). A question Main asks the operator is answered in the panel.
- **The panel is named for Main** (its name in the team, Dino by default), since Main is who answers. The Space bundles no bots ([Spaces](spaces.md#skills-and-screens)).

Why: one conversation per page keeps what was said about a page with the page, and the operator's prompt starts Main with the operator's authority, as in Home chat.

### Query functions

- `office_list_pages`: id, title, section, parent and last edit of every page not in Trash.
- `office_get_page`: one page with its properties and blocks.

Two, because each costs every chat turn ([query functions](spaces.md#query-functions)).

### Routes

All refuse with `409 space_disabled` while Office is off.

| Route | Auth | Does |
| --- | --- | --- |
| `GET /api/spaces/office/pages` | `Agent` | Every page (without blocks), Trash included, flagged `trashed` |
| `POST /api/spaces/office/pages` | Operator | Create a page from `title`, `section` or `parentId` |
| `GET /api/spaces/office/pages/:id` | `Agent` | One page with properties and blocks |
| `PATCH /api/spaces/office/pages/:id` | Operator | Change `title`, `properties`, `blocks`, or `trashed` (trash or restore); only the fields sent change |
| `DELETE /api/spaces/office/pages/:id` | Operator | Delete a page in Trash for good |
| `POST /api/spaces/office/pages/:id/messages` | Operator | Ask Main about the page, or steer its running turn |

## Code

| Path | Holds |
| --- | --- |
| `spaces/office/` | The package: `space.toml` (screen, query functions), `migrations/`, the `office-writer` skill |
| `crates/space/src/package.rs` | The bundled `builtin:office` catalog entry and installer |
| `crates/server/src/office_pages.rs` | The page rules: validation, trash and restore, storage |
| `crates/server/src/routes/office_space.rs` | `/api/spaces/office/*` routes and asking Main |
| `web/src/features/office/` | The `/spaces/office` screen: page tree, editor, Dino panel |
